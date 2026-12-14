use serde::{Deserialize, Serialize};
use wide::f32x8;

use super::biquad::{BiquadCoeffs, SimdParametricEq8};
use super::compressor::SoftKneeCompressor;
use super::exciter::SubWarmthExciter;
use super::gate::HysteresisGate;
use super::limiter::LookaheadLimiter;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct DspParams {
    pub preset_id: PresetId,
    pub bypass: bool,
    pub input_gain_db: f32,
    #[serde(default)]
    pub close_rms: f32,
    #[serde(default = "default_focus")]
    pub voice_focus: f32,
    #[serde(default)]
    pub earphone: f32,
    #[serde(default)]
    pub ai_mix: f32,
    #[serde(default)]
    pub impact_reduction: f32,
    #[serde(default)]
    pub de_esser: f32,
    #[serde(default)]
    pub noise_reduction: f32,
    #[serde(default)]
    pub breath_suppression: f32,
    pub gate_enabled: bool,
    pub gate_open_db: f32,
    #[serde(default)]
    pub radio_band: bool,
    pub hpf_hz: f32,
    pub warmth_115hz_db: f32,
    pub mud_cut_320hz_db: f32,
    pub nasal_cut_950hz_db: f32,
    pub presence_3500hz_db: f32,
    pub de_ess_7000hz_db: f32,
    pub air_11000hz_db: f32,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    pub sub_warmth_mix: f32,
    #[serde(default)]
    pub smooth_voice: f32,
    #[serde(default)]
    pub de_reverb: f32,
    #[serde(default)]
    pub dynamic_eq: f32,
    #[serde(default)]
    pub auto_level: f32,
    #[serde(default)]
    pub parallel_comp: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PresetId {
    #[serde(alias = "decode")]
    Clarity,
    ClarityHigh,
    ClarityLow,
    Flat,
    WalkieTalkie,
    #[serde(alias = "blueprint")]
    DeepVoice,
    DeepBroadcast,
    DeepVoicePro,
    Creator,
    BroadcastLow,
    BroadcastHigh,
    LessNasal,
    MaximumCleanup,
    NoisyRoom,
    SoftNarration,
    DocumentaryDark,
    PodcastWarm,
    CleanStudio,
    #[serde(alias = "my_voice")]
    Custom,
}

fn default_focus() -> f32 {
    0.65
}

impl Default for DspParams {
    fn default() -> Self {
        Self::from_preset(PresetId::CleanStudio)
    }
}

impl DspParams {
    /// Last line of defence for every value that reaches the real-time DSP
    /// thread. The UI is untrusted input: a `NaN`, an infinity or an absurd
    /// gain must never poison the filter state (which would silence audio
    /// permanently). Out-of-range values are clamped, non-finite ones are
    /// replaced by the current preset's value.
    pub fn sanitized(self) -> Self {
        let source = self;
        let fallback = Self::from_preset(source.preset_id);
        let clamp_or = |value: f32, default: f32, min: f32, max: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                default
            }
        };
        Self {
            preset_id: source.preset_id,
            bypass: source.bypass,
            input_gain_db: clamp_or(source.input_gain_db, fallback.input_gain_db, -24.0, 24.0),
            close_rms: clamp_or(source.close_rms, 0., 0., 0.35),
            voice_focus: clamp_or(source.voice_focus, fallback.voice_focus, 0., 1.),
            earphone: clamp_or(source.earphone, fallback.earphone, 0., 1.),
            ai_mix: clamp_or(source.ai_mix, fallback.ai_mix, 0.0, 1.0),
            impact_reduction: clamp_or(
                source.impact_reduction,
                fallback.impact_reduction,
                0.0,
                1.0,
            ),
            de_esser: clamp_or(source.de_esser, fallback.de_esser, 0.0, 1.0),
            noise_reduction: clamp_or(source.noise_reduction, fallback.noise_reduction, 0.0, 1.0),
            breath_suppression: clamp_or(
                source.breath_suppression,
                fallback.breath_suppression,
                0.0,
                1.0,
            ),
            gate_enabled: source.gate_enabled,
            gate_open_db: clamp_or(source.gate_open_db, fallback.gate_open_db, -80.0, -3.0),
            radio_band: source.radio_band,
            hpf_hz: clamp_or(source.hpf_hz, fallback.hpf_hz, 0.0, 800.0),
            warmth_115hz_db: clamp_or(
                source.warmth_115hz_db,
                fallback.warmth_115hz_db,
                -12.0,
                12.0,
            ),
            mud_cut_320hz_db: clamp_or(
                source.mud_cut_320hz_db,
                fallback.mud_cut_320hz_db,
                -18.0,
                12.0,
            ),
            nasal_cut_950hz_db: clamp_or(
                source.nasal_cut_950hz_db,
                fallback.nasal_cut_950hz_db,
                -18.0,
                12.0,
            ),
            presence_3500hz_db: clamp_or(
                source.presence_3500hz_db,
                fallback.presence_3500hz_db,
                -18.0,
                12.0,
            ),
            de_ess_7000hz_db: clamp_or(
                source.de_ess_7000hz_db,
                fallback.de_ess_7000hz_db,
                -24.0,
                12.0,
            ),
            air_11000hz_db: clamp_or(source.air_11000hz_db, fallback.air_11000hz_db, -18.0, 12.0),
            comp_threshold_db: clamp_or(
                source.comp_threshold_db,
                fallback.comp_threshold_db,
                -60.0,
                0.0,
            ),
            comp_ratio: clamp_or(source.comp_ratio, fallback.comp_ratio, 1.0, 20.0),
            comp_makeup_db: clamp_or(source.comp_makeup_db, fallback.comp_makeup_db, 0.0, 24.0),
            sub_warmth_mix: clamp_or(source.sub_warmth_mix, fallback.sub_warmth_mix, 0.0, 0.25),
            smooth_voice: clamp_or(source.smooth_voice, fallback.smooth_voice, 0.0, 1.0),
            de_reverb: clamp_or(source.de_reverb, fallback.de_reverb, 0.0, 1.0),
            dynamic_eq: clamp_or(source.dynamic_eq, fallback.dynamic_eq, 0.0, 1.0),
            auto_level: clamp_or(source.auto_level, fallback.auto_level, 0.0, 1.0),
            parallel_comp: clamp_or(source.parallel_comp, fallback.parallel_comp, 0.0, 0.5),
        }
    }

    pub fn from_preset(id: PresetId) -> Self {
        match id {
            PresetId::Flat => Self {
                preset_id: id,
                hpf_hz: 0.,
                warmth_115hz_db: 0.,
                mud_cut_320hz_db: 0.,
                presence_3500hz_db: 0.,
                de_ess_7000hz_db: 0.,
                air_11000hz_db: 0.,
                de_esser: 0.,
                comp_ratio: 1.,
                comp_makeup_db: 0.,
                sub_warmth_mix: 0.,
                smooth_voice: 0.,
                de_reverb: 0.,
                dynamic_eq: 0.,
                auto_level: 0.,
                parallel_comp: 0.,
                ..Self::from_preset(PresetId::CleanStudio)
            },
            PresetId::WalkieTalkie => Self {
                preset_id: id,
                radio_band: true,
                hpf_hz: 300.,
                nasal_cut_950hz_db: 4.,
                presence_3500hz_db: 3.,
                comp_ratio: 4.,
                comp_threshold_db: -22.,
                comp_makeup_db: 4.,
                ..Self::from_preset(PresetId::Flat)
            },
            PresetId::ClarityHigh => Self {
                preset_id: id,
                hpf_hz: 95.,
                warmth_115hz_db: 1.5,
                mud_cut_320hz_db: -2.,
                presence_3500hz_db: 2.4,
                de_esser: 0.55,
                air_11000hz_db: 0.5,
                ..Self::from_preset(PresetId::Clarity)
            },
            PresetId::ClarityLow => Self {
                preset_id: id,
                warmth_115hz_db: 0.5,
                mud_cut_320hz_db: -4.5,
                presence_3500hz_db: 4.,
                sub_warmth_mix: 0.,
                ..Self::from_preset(PresetId::Clarity)
            },
            PresetId::Clarity => Self {
                preset_id: id,
                warmth_115hz_db: 3.0,
                de_esser: 0.45,
                gate_open_db: -42.0,
                sub_warmth_mix: 0.05,
                ..Self::from_preset(PresetId::Creator)
            },
            PresetId::DeepVoice => Self {
                preset_id: id,
                input_gain_db: 0.0,
                hpf_hz: 60.0,
                warmth_115hz_db: 5.5,
                mud_cut_320hz_db: -4.0,
                nasal_cut_950hz_db: -1.5,
                presence_3500hz_db: 1.0,
                air_11000hz_db: 0.5,
                de_esser: 0.35,
                comp_threshold_db: -18.0,
                comp_ratio: 3.0,
                comp_makeup_db: 2.5,
                gate_open_db: -42.0,
                sub_warmth_mix: 0.12,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::DeepVoicePro => Self {
                preset_id: id,
                hpf_hz: 63.0,
                warmth_115hz_db: 5.2,
                mud_cut_320hz_db: -4.0,
                sub_warmth_mix: 0.09,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::Creator => Self {
                preset_id: id,
                presence_3500hz_db: 3.2,
                de_esser: 0.55,
                warmth_115hz_db: 2.6,
                comp_ratio: 3.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::BroadcastLow => Self {
                preset_id: id,
                warmth_115hz_db: 2.0,
                mud_cut_320hz_db: -5.5,
                presence_3500hz_db: 4.0,
                sub_warmth_mix: 0.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::BroadcastHigh => Self {
                preset_id: id,
                hpf_hz: 105.0,
                warmth_115hz_db: -1.0,
                mud_cut_320hz_db: -2.0,
                presence_3500hz_db: 5.0,
                de_esser: 0.72,
                de_ess_7000hz_db: -4.0,
                air_11000hz_db: 2.0,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::LessNasal => Self {
                preset_id: id,
                nasal_cut_950hz_db: -5.5,
                ..Self::from_preset(PresetId::PodcastWarm)
            },
            PresetId::MaximumCleanup => Self {
                voice_focus: 0.85,
                ai_mix: 0.90,
                noise_reduction: 0.90,
                breath_suppression: 0.85,
                impact_reduction: 0.90,
                earphone: 0.90,
                preset_id: id,
                ..Self::from_preset(PresetId::NoisyRoom)
            },
            // Research-backed Sonar / DeepFilterNet3 studio sweet spots:
            // ai_mix = 0.65 (natural warmth & zero metallic gating),
            // voice_focus = 0.45, earphone = 0.65 (airflow protection without choking).
            PresetId::DeepBroadcast => Self {
                bypass: false,
                gate_enabled: true,
                radio_band: false,
                ai_mix: 0.80,
                close_rms: 0.,
                voice_focus: default_focus(),
                earphone: 0.90,
                noise_reduction: 0.65,
                breath_suppression: 0.90,
                impact_reduction: 0.85,
                preset_id: id,
                input_gain_db: 1.5,
                de_esser: 0.32,
                gate_open_db: -42.0,
                hpf_hz: 85.0,
                warmth_115hz_db: 3.2,
                mud_cut_320hz_db: -3.2,
                nasal_cut_950hz_db: -1.0,
                presence_3500hz_db: 2.8,
                de_ess_7000hz_db: -1.5,
                air_11000hz_db: 2.0,
                comp_threshold_db: -23.0,
                comp_ratio: 3.5,
                comp_makeup_db: 4.5,
                sub_warmth_mix: 0.04,
                smooth_voice: 0.0,
                de_reverb: 0.45,
                dynamic_eq: 0.70,
                auto_level: 0.65,
                parallel_comp: 0.22,
            },
            PresetId::NoisyRoom => Self {
                preset_id: id,
                ai_mix: 0.95,
                voice_focus: 0.65,
                earphone: 0.85,
                gate_open_db: -36.0,
                hpf_hz: 90.0,
                air_11000hz_db: 1.2,
                comp_makeup_db: 3.5,
                de_reverb: 0.60,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::SoftNarration => Self {
                preset_id: id,
                gate_open_db: -41.0,
                hpf_hz: 65.0,
                warmth_115hz_db: 3.0,
                comp_ratio: 2.5,
                sub_warmth_mix: 0.04,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::DocumentaryDark => Self {
                preset_id: id,
                input_gain_db: 2.5,
                de_esser: 0.28,
                gate_open_db: -35.0,
                hpf_hz: 68.0,
                warmth_115hz_db: 5.5,
                mud_cut_320hz_db: -4.5,
                nasal_cut_950hz_db: -2.0,
                presence_3500hz_db: 2.2,
                de_ess_7000hz_db: -2.5,
                air_11000hz_db: 1.0,
                comp_threshold_db: -20.0,
                comp_ratio: 4.0,
                comp_makeup_db: 4.5,
                sub_warmth_mix: 0.10,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::PodcastWarm => Self {
                preset_id: id,
                input_gain_db: 1.5,
                de_esser: 0.28,
                gate_open_db: -38.0,
                hpf_hz: 80.0,
                warmth_115hz_db: 2.8,
                mud_cut_320hz_db: -2.5,
                nasal_cut_950hz_db: -1.0,
                presence_3500hz_db: 2.0,
                de_ess_7000hz_db: -1.5,
                air_11000hz_db: 1.8,
                comp_threshold_db: -16.0,
                comp_ratio: 3.0,
                comp_makeup_db: 2.5,
                sub_warmth_mix: 0.04,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
            PresetId::CleanStudio | PresetId::Custom => Self {
                preset_id: id,
                input_gain_db: 0.5,
                voice_focus: 0.35,
                earphone: 0.65,
                de_reverb: 0.25,
                de_esser: 0.30,
                gate_open_db: -44.0,
                hpf_hz: 95.0,
                warmth_115hz_db: 0.6,
                mud_cut_320hz_db: -3.0,
                nasal_cut_950hz_db: -0.5,
                presence_3500hz_db: 3.0,
                de_ess_7000hz_db: -1.2,
                air_11000hz_db: 2.5,
                comp_threshold_db: -22.0,
                comp_ratio: 3.0,
                comp_makeup_db: 3.5,
                sub_warmth_mix: 0.015,
                parallel_comp: 0.18,
                ..Self::from_preset(PresetId::DeepBroadcast)
            },
        }
    }
}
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
    cleanup: super::cleanup::Cleanup,
    dereverb: super::dereverb::DeReverb,
    smooth_voice: super::smooth_voice::SmoothVoice,
    gate: HysteresisGate,
    eq: SimdParametricEq8,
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
        Self {
            sample_rate,
            current_params: params,
            cleanup: super::cleanup::Cleanup::new(sample_rate),
            dereverb: super::dereverb::DeReverb::new(sample_rate),
            smooth_voice: super::smooth_voice::SmoothVoice::new(sample_rate),
            gate: HysteresisGate::new(sample_rate, params.gate_open_db, 5.0, 105.0, -60.0),
            eq: SimdParametricEq8::new(bands),
            dynamic_eq: super::dynamic_eq::DynamicEq2Band::new(sample_rate),
            leveler: super::leveler::AutoLeveler::new(sample_rate),
            compressor: SoftKneeCompressor::new(
                sample_rate,
                params.comp_threshold_db,
                params.comp_ratio,
                6.0,
                8.0,
                95.0,
                params.comp_makeup_db,
            ),
            parallel_comp: SoftKneeCompressor::new(sample_rate, -24.0, 4.0, 6.0, 2.0, 65.0, 3.0),
            exciter: SubWarmthExciter::new(sample_rate, 185.0),
            limiter: LookaheadLimiter::new(sample_rate, 4.0, -1.0, 50.0),
        }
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
        self.gate.configure(next.gate_open_db, 5.0, 105.0, -60.0);
        self.eq
            .update_bands(Self::build_eq_bands(self.sample_rate, &next));
        self.compressor.configure(
            next.comp_threshold_db,
            next.comp_ratio,
            6.0,
            8.0,
            95.0,
            next.comp_makeup_db,
        );
        self.current_params = next;
    }

    /// Clears every recursive state (filters, envelopes, lookahead buffer).
    fn reset_runtime_state(&mut self) {
        self.cleanup = super::cleanup::Cleanup::new(self.sample_rate);
        self.dereverb.reset();
        self.smooth_voice.reset();
        self.gate.reset();
        self.eq.reset();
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

            // 3. 8-Band SIMD Parametric EQ + 2-Band Dynamic EQ
            self.eq.process_block(samples);
            self.dynamic_eq
                .process_block(samples, self.current_params.dynamic_eq);

            // 3b. Gated Broadcast Auto-Leveler (slow RMS targeter before compression)
            self.leveler
                .process_block(samples, self.current_params.auto_level);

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

            // 5. Sub-Harmonic Broadcast Chest Warmth Exciter
            self.exciter
                .process_block(samples, self.current_params.sub_warmth_mix);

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
            sub_warmth_mix: f32::NAN,
            smooth_voice: f32::NAN,
            de_reverb: f32::NAN,
            dynamic_eq: f32::INFINITY,
            auto_level: f32::NEG_INFINITY,
            parallel_comp: 10.0,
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
