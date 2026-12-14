use wide::f32x8;

use super::biquad::{BiquadCoeffs, SimdParametricEq8};
use super::compressor::SoftKneeCompressor;
use super::exciter::SubWarmthExciter;
use super::gate::HysteresisGate;
use super::limiter::LookaheadLimiter;
pub use super::presets::{DspParams, PresetId, SmartVolumeMode};
use super::sonar_eq::{EqCurvePoint, SonarMacroEq, compute_eq_curve};

#[derive(Debug, Clone, Copy, Default)]
pub struct BlockMetrics {
    pub peak_dbfs: f32,
    pub rms_dbfs: f32,
    pub gain_reduction_db: f32,
    pub gate_open: bool,
}

/// Complete Sonar-ordered serial Deep Voice vocal processing chain.
pub struct DeepVoiceChain {
    sample_rate: f32,
    current_params: DspParams,
    wire_clean: super::wire_clean::WireClean,
    cleanup: super::cleanup::Cleanup,
    dereverb: super::dereverb::DeReverb,
    smooth_voice: super::smooth_voice::SmoothVoice,
    gate: HysteresisGate,
    eq: SimdParametricEq8,
    macro_eq: SonarMacroEq,
    dynamic_eq: super::dynamic_eq::DynamicEq2Band,
    leveler: super::leveler::AutoLeveler,
    compressor: SoftKneeCompressor,
    parallel_comp: SoftKneeCompressor,
    exciter: SubWarmthExciter,
    limiter: LookaheadLimiter,
}

impl DeepVoiceChain {
    pub fn new(sample_rate: f32, params: DspParams) -> Self {
        let params = params.sanitized();
        let bands = Self::build_eq_bands(sample_rate, &params);
        let mut leveler = super::leveler::AutoLeveler::new(sample_rate);
        leveler.set_target_db(params.smart_volume.target_rms_db());
        Self {
            sample_rate,
            current_params: params,
            wire_clean: super::wire_clean::WireClean::new(sample_rate),
            cleanup: super::cleanup::Cleanup::new(sample_rate),
            dereverb: super::dereverb::DeReverb::new(sample_rate),
            smooth_voice: super::smooth_voice::SmoothVoice::new(sample_rate),
            gate: HysteresisGate::new(sample_rate, params.gate_open_db, 5.0, 80.0, -24.0),
            eq: SimdParametricEq8::new(bands),
            macro_eq: SonarMacroEq::new(
                sample_rate,
                params.macro_bass_db,
                params.macro_voice_db,
                params.macro_treble_db,
            ),
            dynamic_eq: super::dynamic_eq::DynamicEq2Band::new(sample_rate),
            leveler,
            compressor: SoftKneeCompressor::new(
                sample_rate,
                params.comp_threshold_db,
                params.comp_ratio,
                6.0,
                params.comp_attack_ms,
                params.comp_release_ms,
                params.comp_makeup_db,
            ),
            parallel_comp: SoftKneeCompressor::new(sample_rate, -24.0, 4.0, 6.0, 2.0, 65.0, 3.0),
            exciter: SubWarmthExciter::new(sample_rate, 185.0),
            limiter: LookaheadLimiter::new(sample_rate, 4.0, -1.0, 50.0),
        }
    }

    pub fn preview_eq_curve(sample_rate: f32, params: &DspParams) -> Vec<EqCurvePoint> {
        let p = (*params).sanitized();
        let mut bands = Vec::with_capacity(11);
        bands.extend_from_slice(&Self::build_eq_bands(sample_rate, &p));
        bands.extend_from_slice(&SonarMacroEq::build_coeffs(
            sample_rate,
            p.macro_bass_db,
            p.macro_voice_db,
            p.macro_treble_db,
        ));
        compute_eq_curve(sample_rate, &bands, 48)
    }

    fn build_eq_bands(fs: f32, p: &DspParams) -> [BiquadCoeffs; 8] {
        // Keep the user/profile high-pass independent from breath suppression.
        // A separate adaptive detector attenuates aperiodic wind bursts, so
        // deep voiced fundamentals do not receive a permanent 180 Hz cut.
        let cutoff = p.hpf_hz;
        let hp = if cutoff == 0. {
            BiquadCoeffs::bypass()
        } else {
            BiquadCoeffs::high_pass(fs, cutoff, 0.707)
        };
        let radio = BiquadCoeffs::low_pass(fs, 3400., 0.707);
        [
            hp,
            hp, // Cascaded = crisp 24 dB/oct rumble cut
            BiquadCoeffs::peaking(fs, 115.0, 0.9, p.warmth_115hz_db),
            BiquadCoeffs::peaking(fs, 320.0, 1.4, p.mud_cut_320hz_db),
            BiquadCoeffs::peaking(fs, 950.0, 1.6, p.nasal_cut_950hz_db),
            BiquadCoeffs::peaking(fs, 3_500.0, 1.2, p.presence_3500hz_db),
            if p.radio_band {
                radio
            } else {
                BiquadCoeffs::peaking(fs, 7_000.0, 2.5, p.de_ess_7000hz_db)
            },
            if p.radio_band {
                radio
            } else {
                BiquadCoeffs::high_shelf(fs, 11_000.0, 0.85, p.air_11000hz_db)
            },
        ]
    }

    pub(super) fn follow_voice(&mut self, probability: f32, close_active: bool) {
        self.cleanup.follow_voice(probability);
        self.gate.follow_voice(probability);
        self.smooth_voice.set_voice_confidence(probability);
        self.leveler.set_active(close_active && probability >= 0.45);
    }

    pub fn sync_params(&mut self, next: DspParams) {
        let next = next.sanitized();
        if next == self.current_params {
            return;
        }
        // Re-enabling the chain must not replay a frozen envelope / delay line.
        if next.bypass != self.current_params.bypass {
            self.reset_runtime_state();
        }
        self.gate.configure(next.gate_open_db, 5.0, 80.0, -24.0);
        self.eq
            .update_bands(Self::build_eq_bands(self.sample_rate, &next));
        self.macro_eq.configure(
            next.macro_bass_db,
            next.macro_voice_db,
            next.macro_treble_db,
        );
        self.leveler
            .set_target_db(next.smart_volume.target_rms_db());
        self.compressor.configure(
            next.comp_threshold_db,
            next.comp_ratio,
            6.0,
            next.comp_attack_ms,
            next.comp_release_ms,
            next.comp_makeup_db,
        );
        self.current_params = next;
    }

    /// Clears every recursive state (filters, envelopes, lookahead buffer).
    fn reset_runtime_state(&mut self) {
        self.wire_clean.reset();
        self.cleanup = super::cleanup::Cleanup::new(self.sample_rate);
        self.dereverb.reset();
        self.smooth_voice.reset();
        self.gate.reset();
        self.eq.reset();
        self.macro_eq.reset();
        self.dynamic_eq.reset();
        self.leveler.reset();
        self.compressor.reset();
        self.parallel_comp.reset();
        self.exciter.reset();
        self.limiter.reset();
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32]) -> BlockMetrics {
        let mut gr_db = 0.0_f32;
        let mut gate_open = true;

        // A single NaN/Inf sample would latch into the IIR and envelope state
        // and silence the microphone until restart. Neutralise at the boundary.
        for sample in samples.iter_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }

        if !self.current_params.bypass {
            // 1. SIMD Input Gain Trim
            let gain_lin = 10.0_f32.powf(self.current_params.input_gain_db / 20.0);
            if (gain_lin - 1.0).abs() > 1.0e-4 {
                let gv = f32x8::splat(gain_lin);
                let (chunks, tail) = samples.as_chunks_mut::<8>();
                for chunk in chunks {
                    *chunk = (f32x8::new(*chunk) * gv).to_array();
                }
                for s in tail {
                    *s *= gain_lin;
                }
            }

            // 1a. Zero-latency loose-wire click & 50/60 Hz / USB buzz cleanup
            let wire_strength = self
                .current_params
                .noise_reduction
                .max(self.current_params.ai_mix)
                .max(self.current_params.earphone);
            let hum_strength = if wire_strength > 0.01 { 1.0 } else { 0.0 };
            self.wire_clean
                .process_block(samples, wire_strength, hum_strength);

            // Avoid double-suppressing broadband noise when DeepFilterNet3 AI is active,
            // but keep full breath/wind suppression active for close-mic airflow protection.
            let (cleanup_noise, cleanup_breath) = if self.current_params.ai_mix > 0.0 {
                (0.0, self.current_params.breath_suppression)
            } else {
                (
                    self.current_params.noise_reduction,
                    self.current_params.breath_suppression,
                )
            };
            self.cleanup.process(samples, cleanup_noise, cleanup_breath);

            // 1a. Lightweight time-domain late-reflection de-reverb
            self.dereverb
                .process_block(samples, self.current_params.de_reverb);

            // 1b. Subtle real-time vocal pitch smoothing (cold/hoarse voice polish)
            self.smooth_voice
                .process_block(samples, self.current_params.smooth_voice);

            // 2. Hysteresis Noise Gate
            self.gate.process_block(
                samples,
                self.current_params.gate_enabled && self.current_params.ai_mix == 0.,
            );
            gate_open = self.gate.is_open();

            // 3. 8-Band SIMD Parametric EQ + ASM Macro EQ (Bass/Voice/Treble) + Dynamic EQ
            self.eq.process_block(samples);
            self.macro_eq.process_block(samples);
            self.dynamic_eq
                .process_block(samples, self.current_params.dynamic_eq);

            // 3b. Smart Volume Auto-Leveler (ASM Quiet / Balanced / Loud target)
            let leveler_amount = if self.current_params.smart_volume == SmartVolumeMode::Off {
                0.0
            } else {
                self.current_params.auto_level
            };
            self.leveler.process_block(samples, leveler_amount);

            // 4. Soft-Knee Dynamic Range Compressor + Parallel Punch Blend
            let pmix = self.current_params.parallel_comp.clamp(0.0, 0.5);
            if pmix > 0.005 {
                for s in samples.iter_mut() {
                    let dry_s = *s;
                    let (main_s, mgr) = self.compressor.process_sample(dry_s);
                    let (par_s, _) = self.parallel_comp.process_sample(dry_s);
                    gr_db = gr_db.min(mgr);
                    *s = main_s * (1.0 - pmix) + par_s * pmix;
                }
            } else {
                gr_db = self.compressor.process_block(samples);
            }

            // 5. Sub-Harmonic Broadcast Chest Warmth Exciter + ASM Volume Boost (0..+12 dB)
            self.exciter
                .process_block(samples, self.current_params.sub_warmth_mix);
            let boost_lin = 10.0_f32.powf(self.current_params.volume_boost_db / 20.0);
            if (boost_lin - 1.0).abs() > 1.0e-4 {
                for s in samples.iter_mut() {
                    *s *= boost_lin;
                }
            }

            // 6. 4 ms Lookahead Brickwall Limiter (-1.0 dBFS)
            self.limiter.process_block(samples);
        }

        // Compute Peak & RMS dBFS for UI metering
        let mut peak = 0.0_f32;
        let mut sum_sq = 0.0_f32;
        for &s in samples.iter() {
            if !s.is_finite() {
                // Defensive: a numerically ill-conditioned block is muted and
                // the recursive state is rebuilt instead of propagating NaN.
                samples.fill(0.0);
                self.reset_runtime_state();
                return BlockMetrics {
                    peak_dbfs: -96.0,
                    rms_dbfs: -96.0,
                    gain_reduction_db: gr_db,
                    gate_open,
                };
            }
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += s * s;
        }
        let rms = (sum_sq / samples.len().max(1) as f32).sqrt();

        BlockMetrics {
            peak_dbfs: 20.0 * peak.max(1.0e-5).log10(),
            rms_dbfs: 20.0 * rms.max(1.0e-5).log10(),
            gain_reduction_db: gr_db,
            gate_open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_block(freq_hz: f32, sample_rate: f32, phase: &mut f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|_| {
                *phase += std::f32::consts::TAU * freq_hz / sample_rate;
                phase.sin() * 0.9
            })
            .collect()
    }

    #[test]
    fn non_finite_input_never_poisons_the_chain() {
        let mut chain = DeepVoiceChain::new(48_000.0, DspParams::default());
        let mut block = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5, -0.5];
        let metrics = chain.process_block(&mut block);
        assert!(block.iter().all(|s| s.is_finite()), "NaN leaked: {block:?}");
        assert!(metrics.peak_dbfs.is_finite() && metrics.rms_dbfs.is_finite());

        // The chain must still pass normal audio afterwards.
        let mut phase = 0.0;
        let mut audio = sine_block(220.0, 48_000.0, &mut phase, 4_800);
        let metrics = chain.process_block(&mut audio);
        assert!(audio.iter().all(|s| s.is_finite()));
        assert!(
            metrics.rms_dbfs > -60.0,
            "chain went silent after NaN: {} dBFS",
            metrics.rms_dbfs
        );
    }

    #[test]
    fn limiter_bounds_full_scale_output() {
        let params = DspParams {
            input_gain_db: 12.0,
            comp_makeup_db: 12.0,
            ..DspParams::default()
        };
        let mut chain = DeepVoiceChain::new(48_000.0, params);
        let ceiling = 10.0_f32.powf(-1.0 / 20.0);
        for _ in 0..20 {
            let mut block = vec![0.0_f32; 512];
            for (i, s) in block.iter_mut().enumerate() {
                *s = ((i as f32) * 0.05).sin(); // full-scale digital sine
                assert!(*s >= -1.0 && *s <= 1.0);
            }
            chain.process_block(&mut block);
            for s in block {
                assert!(s.is_finite(), "non-finite limiter output");
                assert!(
                    s.abs() <= ceiling + 1.0e-6,
                    "limiter exceeded ceiling: {} > {ceiling}",
                    s.abs()
                );
            }
        }
    }

    #[test]
    fn sanitized_params_are_always_finite_and_in_range() {
        let hostile = DspParams {
            preset_id: PresetId::Custom,
            bypass: false,
            input_gain_db: f32::NAN,
            gate_enabled: true,
            close_rms: f32::NAN,
            voice_focus: f32::NAN,
            earphone: f32::NAN,
            ai_mix: f32::NAN,
            impact_reduction: f32::NAN,
            de_esser: f32::NAN,
            noise_reduction: f32::NAN,
            breath_suppression: f32::NAN,
            gate_open_db: f32::NEG_INFINITY,
            radio_band: false,
            hpf_hz: 1.0e9,
            warmth_115hz_db: 1.0e9,
            mud_cut_320hz_db: f32::NAN,
            nasal_cut_950hz_db: -1.0e9,
            presence_3500hz_db: f32::INFINITY,
            de_ess_7000hz_db: f32::NAN,
            air_11000hz_db: 1.0e9,
            comp_threshold_db: f32::NAN,
            comp_ratio: 0.0,
            comp_makeup_db: 1.0e9,
            comp_attack_ms: f32::NAN,
            comp_release_ms: 1.0e9,
            sub_warmth_mix: f32::NAN,
            smooth_voice: f32::NAN,
            de_reverb: f32::NAN,
            dynamic_eq: f32::INFINITY,
            auto_level: f32::NEG_INFINITY,
            parallel_comp: 10.0,
            macro_bass_db: f32::NAN,
            macro_voice_db: 1.0e9,
            macro_treble_db: -1.0e9,
            smart_volume: SmartVolumeMode::Balanced,
            volume_boost_db: 99.0,
        }
        .sanitized();

        for (name, value) in [
            ("input_gain_db", hostile.input_gain_db),
            ("ai_mix", hostile.ai_mix),
            ("impact_reduction", hostile.impact_reduction),
            ("de_esser", hostile.de_esser),
            ("noise_reduction", hostile.noise_reduction),
            ("breath_suppression", hostile.breath_suppression),
            ("gate_open_db", hostile.gate_open_db),
            ("hpf_hz", hostile.hpf_hz),
            ("warmth_115hz_db", hostile.warmth_115hz_db),
            ("mud_cut_320hz_db", hostile.mud_cut_320hz_db),
            ("presence_3500hz_db", hostile.presence_3500hz_db),
            ("comp_threshold_db", hostile.comp_threshold_db),
            ("comp_ratio", hostile.comp_ratio),
            ("comp_makeup_db", hostile.comp_makeup_db),
            ("sub_warmth_mix", hostile.sub_warmth_mix),
        ] {
            assert!(value.is_finite(), "{name} is not finite: {value}");
        }
        assert!((0.0..=0.25).contains(&hostile.sub_warmth_mix));
        assert!((1.0..=20.0).contains(&hostile.comp_ratio));
        assert!((-24.0..=24.0).contains(&hostile.input_gain_db));
    }

    #[test]
    fn eq_is_stable_on_an_impulse() {
        let mut chain = DeepVoiceChain::new(48_000.0, DspParams::default());
        let mut block = vec![0.0_f32; 4_096];
        block[0] = 1.0;
        let mut tail_peak = 0.0_f32;
        for chunk in block.chunks_mut(128) {
            chain.process_block(chunk);
            for s in chunk.iter() {
                assert!(s.is_finite());
                tail_peak = tail_peak.max(s.abs());
            }
        }
        assert!(tail_peak < 32.0, "impulse response exploded: {tail_peak}");
    }

    #[test]
    fn bypass_is_transparent() {
        let mut chain = DeepVoiceChain::new(
            48_000.0,
            DspParams {
                bypass: true,
                ..DspParams::default()
            },
        );
        let mut block: Vec<f32> = (0..128).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let expected = block.clone();
        chain.process_block(&mut block);
        assert_eq!(block, expected);
    }
}
