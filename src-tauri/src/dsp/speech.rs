//! Native-rate 10 ms frames around a 48 kHz DeepFilterNet model and RNNoise VAD.
use super::chain::{BlockMetrics, DeepVoiceChain, DspParams};
use super::resample::{RateConverter, RateConverterError};
use deep_filter_rt::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::Array2;
use nnnoiseless::DenoiseState;

const N: usize = DenoiseState::FRAME_SIZE;
const SCALE: f32 = 32768.0;

struct DelayLine {
    samples: Vec<f32>,
    cursor: usize,
}

impl DelayLine {
    fn new(delay: usize) -> Self {
        Self {
            samples: vec![0.0; delay],
            cursor: 0,
        }
    }

    fn delay(&self) -> usize {
        self.samples.len()
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        if self.samples.is_empty() {
            output.copy_from_slice(input);
            return;
        }
        for (out, &sample) in output.iter_mut().zip(input) {
            *out = self.samples[self.cursor];
            self.samples[self.cursor] = sample;
            self.cursor = (self.cursor + 1) % self.samples.len();
        }
    }
}

pub(crate) struct Speech {
    pub probability: f32,
    pub suppressed: bool,
    focus: super::focus::Focus,
    model: Box<DenoiseState<'static>>,
    deep_filter: DfTract,
    chain: DeepVoiceChain,
    earphone: super::earphone::Earphone,
    converter: RateConverter,
    model_input: Vec<f32>,
    deep_filter_output: Vec<f32>,
    deep_filter_input_frame: Array2<f32>,
    deep_filter_output_frame: Array2<f32>,
    native_wet: Vec<f32>,
    dry: Vec<f32>,
    dry_delay: DelayLine,
    raw_delay: DelayLine,
    pub raw: Vec<f32>,
    pub output: Vec<f32>,
    ai: f32,
    deess_gain: f32,
    hiss: f32,
    previous_rms: f32,
    steady_frames: u8,
    steady_tonal_frames: u8,
    aperiodic_air_frames: u8,
    air_hold: u8,
    impact_hold: u8,
    speech_hold: u8,
    residual_gain: f32,
    low: f32,
    split: f32,
    release: f32,
    dry_lp_ring: Vec<f32>,
    dry_lp_cursor: usize,
    dry_lp_filled: usize,
    dry_lp_phase: usize,
    dry_lp_rate: f32,
    #[cfg(test)]
    debug_mix_rms: f32,
    #[cfg(test)]
    debug_earphone_rms: f32,
    #[cfg(test)]
    debug_focus_rms: f32,
    #[cfg(test)]
    debug_chain_rms: f32,
}

impl Speech {
    pub fn new(rate: u32, params: DspParams) -> Result<Self, RateConverterError> {
        let converter = RateConverter::new(rate)?;
        let len = converter.native_block();
        let fs = rate as f32;
        // Bound DeepFilterNet3 to the 24 dB naturalness sweet spot so speech
        // formants, warmth, and room air remain intact without pumping.
        let runtime_params = RuntimeParams::default().with_atten_lim(24.0);
        let deep_filter = DfTract::new(DfParams::default(), &runtime_params)
            .map_err(|error| RateConverterError::Denoiser(error.to_string()))?;
        // Match the EQ pipeline and limiter lookahead even in bypass.
        let chain_delay = (fs * 0.004).round() as usize + 7;
        let wet_delay = converter.wet_delay_native(deep_filter.delay());
        let dry_lp_rate = fs / 4.0;
        let dry_lp_len = (dry_lp_rate * 0.03).round().max(16.0) as usize;
        Ok(Self {
            suppressed: false,
            focus: Default::default(),
            probability: 0.,
            model: DenoiseState::new(),
            deep_filter,
            chain: DeepVoiceChain::new(fs, params),
            earphone: super::earphone::Earphone::new(fs),
            model_input: vec![0.0; converter.model_block()],
            deep_filter_output: vec![0.0; converter.model_block()],
            deep_filter_input_frame: Array2::zeros((1, N)),
            deep_filter_output_frame: Array2::zeros((1, N)),
            native_wet: vec![0.0; len],
            dry: vec![0.0; len],
            dry_delay: DelayLine::new(wet_delay),
            raw_delay: DelayLine::new(wet_delay + chain_delay),
            converter,
            raw: vec![0.0; len],
            output: vec![0.0; len],
            ai: params.ai_mix,
            deess_gain: 1.0,
            hiss: 0.0,
            previous_rms: 0.0,
            steady_frames: 0,
            steady_tonal_frames: 0,
            aperiodic_air_frames: 0,
            air_hold: 0,
            impact_hold: 0,
            speech_hold: 24,
            residual_gain: 1.0,
            low: 0.0,
            split: 1.0 - (-std::f32::consts::TAU * 4500.0 / fs).exp(),
            release: 1.0 - (-1.0 / (0.04 * fs)).exp(),
            dry_lp_ring: vec![0.0; dry_lp_len],
            dry_lp_cursor: 0,
            dry_lp_filled: 0,
            dry_lp_phase: 0,
            dry_lp_rate,
            #[cfg(test)]
            debug_mix_rms: 0.0,
            #[cfg(test)]
            debug_earphone_rms: 0.0,
            #[cfg(test)]
            debug_focus_rms: 0.0,
            #[cfg(test)]
            debug_chain_rms: 0.0,
        })
    }

    pub fn latency(&self) -> usize {
        self.raw_delay.delay()
    }

    pub fn process(
        &mut self,
        input: &[f32],
        p: DspParams,
    ) -> Result<BlockMetrics, RateConverterError> {
        if input.len() != self.output.len() {
            return Err(RateConverterError::ChunkMismatch {
                expected: self.output.len(),
                actual: input.len(),
            });
        }

        self.converter
            .convert_to_model_into(input, &mut self.model_input)?;
        let mut voice = 0.0_f32;
        for frame_index in 0..self.converter.model_frames_per_block() {
            let start = frame_index * N;
            let mut frame = [0.0; N];
            let mut clean = [0.0; N];
            for (target, &sample) in frame.iter_mut().zip(&self.model_input[start..start + N]) {
                *target = if sample.is_finite() {
                    sample.clamp(-1.0, 1.0) * SCALE
                } else {
                    0.0
                };
            }
            let probability = self.model.process_frame(&mut clean, &frame).clamp(0.0, 1.0);
            voice = voice.max(probability);
            for (input, &sample) in self
                .deep_filter_input_frame
                .row_mut(0)
                .iter_mut()
                .zip(&self.model_input[start..start + N])
            {
                *input = if sample.is_finite() {
                    sample.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
            }
            self.deep_filter
                .process(
                    self.deep_filter_input_frame.view(),
                    self.deep_filter_output_frame.view_mut(),
                )
                .map_err(|error| RateConverterError::Denoiser(error.to_string()))?;
            for (target, &sample) in self.deep_filter_output[start..start + N]
                .iter_mut()
                .zip(self.deep_filter_output_frame.row(0).iter())
            {
                *target = if sample.is_finite() { sample } else { 0.0 };
            }
        }
        self.converter
            .convert_from_model_into(&self.deep_filter_output, &mut self.native_wet)?;
        self.dry_delay.process(input, &mut self.dry);
        self.raw_delay.process(input, &mut self.raw);
        self.output.copy_from_slice(&self.native_wet);

        let adjacent = self.probability.max(voice);
        self.probability = voice;
        let previous_rms = self.previous_rms;
        let peak = self.dry.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
        let rms = (self.dry.iter().map(|x| x * x).sum::<f32>() / input.len() as f32).sqrt();
        let input_rms = (input.iter().map(|x| x * x).sum::<f32>() / input.len() as f32).sqrt();
        // `input` leads `self.output` by ~30 ms (`wet_delay`). Using it as a
        // zero-latency lookahead prevents Focus and Earphone from chopping
        // soft initial word consonants ("H" in "Hello") before the vowel arrives.
        let lookahead_rms = rms.max(input_rms);
        // Persistently flat, rapidly changing waveforms can survive the
        // neural mask. Recover immediately on voiced or changing energy.
        let crossings = self
            .dry
            .windows(2)
            .filter(|pair| pair[0].is_sign_positive() != pair[1].is_sign_positive())
            .count();
        let steady = (rms - self.previous_rms).abs() < rms * 0.16;
        self.previous_rms = rms;
        let hiss_target = if steady && crossings * 3 > input.len() && voice < 0.72 {
            1.0
        } else {
            0.0
        };
        let hiss_step = (hiss_target - self.hiss)
            * if hiss_target > self.hiss { 0.05 } else { 0.95 }
            / input.len() as f32;
        // Only apply extra transient reduction to isolated high-crest events.

        // A mic/table strike is broadband and has a sharp energy onset, but
        // RNNoise can label it as speech. Detect the transient independently
        // of its speech probability and keep the decision local to the attack.
        // Use a sample-rate-invariant 10 ms crossing threshold (>= 3 kHz) plus
        // an impulsive crest check so normal speech consonants are not ducked.
        let table_impact = peak > 0.10
            && peak > rms * 2.8
            && rms > previous_rms.max(0.002) * 1.8
            && crossings >= 60;
        if table_impact {
            self.impact_hold = 3;
        } else {
            self.impact_hold = self.impact_hold.saturating_sub(1);
        }
        let impact = if self.impact_hold > 0 {
            p.impact_reduction
        } else {
            0.0
        };
        // The neural mask can leave a low bed of room sound. Lower it gently
        // between phrases, holding 240 ms through soft word endings. Use
        // both adjacent probabilities because synthesis lags one frame.
        if adjacent >= 0.45 {
            self.speech_hold = 24;
        } else {
            self.speech_hold = self.speech_hold.saturating_sub(1);
        }
        let absence = if self.speech_hold == 0 {
            ((0.40 - adjacent) / 0.36).clamp(0., 0.55)
        } else {
            0.
        };
        // Air blasts can receive high speech probability from RNNoise. A
        // high zero-crossing rate plus stable block RMS identifies their
        // broadband texture. Keep a short hangover through level dips.
        // Detect blowing air / wind pressure directly on raw `self.dry` at 0 ms
        // onset (before DeepFilterNet3 or ai_mix blending). Close-mic airflow
        // creates either a sub-180 Hz pressure surge (low ZCR) or sub-1 kHz
        // turbulence (moderate/high ZCR) without crisp vocal formants.
        let dry_sub_pole =
            1.0 - (-std::f32::consts::TAU * 180.0 / (input.len() as f32 * 100.0)).exp();
        let dry_pole = 1.0 - (-std::f32::consts::TAU * 1000.0 / (input.len() as f32 * 100.0)).exp();
        let mut dry_sub_lp = 0.0_f32;
        let mut dry_lp = 0.0_f32;
        let mut dry_sub_sq = 0.0_f32;
        let mut dry_low_sq = 0.0_f32;
        let mut dry_tot_sq = 0.0_f32;
        for &s in &self.dry {
            dry_sub_lp += dry_sub_pole * (s - dry_sub_lp);
            dry_lp += dry_pole * (s - dry_lp);
            dry_sub_sq += dry_sub_lp * dry_sub_lp;
            dry_low_sq += dry_lp * dry_lp;
            dry_tot_sq += s * s;
            self.dry_lp_phase += 1;
            if self.dry_lp_phase == 4 {
                self.dry_lp_ring[self.dry_lp_cursor] = dry_lp;
                self.dry_lp_cursor = (self.dry_lp_cursor + 1) % self.dry_lp_ring.len();
                self.dry_lp_filled = (self.dry_lp_filled + 1).min(self.dry_lp_ring.len());
                self.dry_lp_phase = 0;
            }
        }
        let dry_periodicity = if rms > 0.006 && dry_low_sq > dry_tot_sq * 0.35 {
            self.dry_pitch_periodicity()
        } else {
            1.0
        };
        let aperiodic_low_turbulence =
            rms > 0.008 && dry_low_sq > dry_tot_sq * 0.40 && dry_periodicity < 0.42;
        if dry_periodicity >= 0.48 {
            self.aperiodic_air_frames = 0;
            self.air_hold = 0;
        } else if aperiodic_low_turbulence {
            self.aperiodic_air_frames = self.aperiodic_air_frames.saturating_add(1).min(12);
        } else {
            self.aperiodic_air_frames = self.aperiodic_air_frames.saturating_sub(1);
        }
        let instant_air = dry_tot_sq > 1e-6 * input.len() as f32
            && ((dry_sub_sq > dry_tot_sq * 0.55 && dry_periodicity < 0.48)
                || (dry_low_sq > dry_tot_sq * 0.60 && voice < 0.50 && crossings >= 20)
                || (dry_low_sq > dry_tot_sq * 0.15 && crossings >= 80));
        if instant_air || self.aperiodic_air_frames >= 3 {
            self.air_hold = 4;
        } else {
            self.air_hold = self.air_hold.saturating_sub(1);
        }
        let air_onset = self.air_hold > 0;
        let broadband = steady && crossings * 6 > input.len();
        self.steady_frames = if broadband {
            self.steady_frames.saturating_add(1).min(24)
        } else {
            self.steady_frames.saturating_sub(2)
        };
        let stationary = ((self.steady_frames as f32 - 5.) / 5.).clamp(0., 1.);

        // Distant steady tonal ("O"-like hum/drone/distant vowel) detector:
        // Oscillating low-ZCR (>=100 Hz) + steady RMS + significantly quieter than close author.
        let focus_ref = self.focus.current_reference(&p);
        let distant_tonal = steady
            && crossings >= 2
            && crossings * 3 <= input.len()
            && rms < focus_ref * 0.45
            && rms > 0.002;
        self.steady_tonal_frames = if rms > previous_rms * 2.0 {
            0
        } else if distant_tonal {
            self.steady_tonal_frames.saturating_add(1).min(45)
        } else {
            self.steady_tonal_frames.saturating_sub(3)
        };
        let tonal_duck = ((self.steady_tonal_frames as f32 - 20.0) / 15.0).clamp(0.0, 0.88)
            * p.voice_focus.max(p.ai_mix);

        let air_duck = if air_onset {
            p.earphone.max(p.breath_suppression) * 0.92
        } else {
            0.0
        };
        let target = (1.0 - absence.max(stationary) * p.ai_mix) * (1.0 - air_duck.max(tonal_duck));
        let reduction_step = (target - self.residual_gain)
            * if target > self.residual_gain {
                1.0
            } else if air_onset {
                0.85
            } else {
                0.12
            }
            / input.len() as f32;
        let ramp = (p.ai_mix - self.ai) / input.len() as f32;
        for (wet, &dry) in self.output.iter_mut().zip(&self.dry) {
            self.ai += ramp;
            self.hiss += hiss_step;
            self.residual_gain += reduction_step;
            let mix = self.ai + (1.0 - self.ai) * impact.max(if air_onset { p.earphone } else { 0.0 });
            let sample = if wet.is_finite() { *wet } else { dry };
            let x = (dry + mix * (sample - dry))
                * self.residual_gain
                * (1.0 - impact * 0.9)
                * (1.0 - self.hiss * self.ai * 0.8);
            // Dynamic high-band gain with fast attack and 40 ms recovery.
            self.low += self.split * (x - self.low);
            let high = x - self.low;
            let target = 1.0 - p.de_esser * ((high.abs() - 0.02) * 15.0).clamp(0.0, 1.0);
            self.deess_gain += (target - self.deess_gain)
                * if target < self.deess_gain {
                    0.25
                } else {
                    self.release
                };
            *wet = self.low + high * self.deess_gain;
        }
        #[cfg(test)]
        {
            self.debug_mix_rms =
                (self.output.iter().map(|x| x * x).sum::<f32>() / self.output.len() as f32).sqrt();
        }
        self.earphone
            .process_with_lookahead(&mut self.output, voice, p.earphone, input_rms);
        #[cfg(test)]
        {
            self.debug_earphone_rms =
                (self.output.iter().map(|x| x * x).sum::<f32>() / self.output.len() as f32).sqrt();
        }
        self.suppressed = self.focus.process(lookahead_rms, adjacent, &p, &mut self.output);
        #[cfg(test)]
        {
            self.debug_focus_rms =
                (self.output.iter().map(|x| x * x).sum::<f32>() / self.output.len() as f32).sqrt();
        }
        self.ai = p.ai_mix;
        if p.bypass {
            self.output.copy_from_slice(&self.raw);
        }
        self.chain.sync_params(p);
        self.chain.follow_voice(voice, !self.suppressed);
        let metrics = self.chain.process_block(&mut self.output);
        #[cfg(test)]
        {
            self.debug_chain_rms =
                (self.output.iter().map(|x| x * x).sum::<f32>() / self.output.len() as f32).sqrt();
        }
        Ok(metrics)
    }

    fn dry_pitch_periodicity(&self) -> f32 {
        let len = self.dry_lp_ring.len();
        if self.dry_lp_filled < len || len < 8 {
            return 1.0;
        }
        let mean = self.dry_lp_ring.iter().sum::<f32>() / len as f32;
        let min_lag = (self.dry_lp_rate / 300.0).floor().max(1.0) as usize;
        let max_lag = (self.dry_lp_rate / 70.0).ceil() as usize;
        let mut best = 0.0_f32;
        let mut best_lag = min_lag;
        for lag in min_lag..=max_lag.min(len.saturating_sub(2)) {
            let norm = self.dry_norm_corr(lag, mean);
            if norm > best {
                best = norm;
                best_lag = lag;
            }
        }
        let offset = (best_lag / 8).max(2);
        if best_lag <= min_lag + offset || best_lag + offset > max_lag {
            return 0.0;
        }
        let neighbors =
            (self.dry_norm_corr(best_lag - offset, mean) + self.dry_norm_corr(best_lag + offset, mean))
                * 0.5;
        if best > 0.45 && (best - neighbors) > 0.08 {
            best.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn dry_norm_corr(&self, lag: usize, mean: f32) -> f32 {
        let len = self.dry_lp_ring.len();
        let (mut cross, mut left, mut right) = (0.0_f32, 0.0_f32, 0.0_f32);
        for i in lag..len {
            let a = self.dry_lp_ring[(self.dry_lp_cursor + i) % len] - mean;
            let b = self.dry_lp_ring[(self.dry_lp_cursor + i - lag) % len] - mean;
            cross += a * b;
            left += a * a;
            right += b * b;
        }
        cross / (left * right).sqrt().max(1e-12)
    }
}

#[cfg(test)]
fn resample(input: &[f32], output: &mut [f32]) {
    if input.len() == output.len() {
        output.copy_from_slice(input);
        return;
    }
    let ratio = input.len() as f32 / output.len() as f32;
    for (i, y) in output.iter_mut().enumerate() {
        let pos = i as f32 * ratio;
        let j = pos as usize;
        let a = input[j];
        let b = input.get(j + 1).copied().unwrap_or(a);
        *y = a + (b - a) * pos.fract();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::dsp::chain::PresetId;

    // Exercise every option in the actual profile menu, including Custom's
    // factory fallback. This also catches stale serialized profile names.
    fn profiles() -> impl Iterator<Item = PresetId> {
        let options = include_str!("../../../ui/index.html")
            .split("id=\"presetSelect\"")
            .nth(1)
            .unwrap()
            .split("</select>")
            .next()
            .unwrap();
        options.split("<option ").skip(1).map(|line| {
            let key = line
                .split("value=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            serde_json::from_value(serde_json::json!(key)).unwrap()
        })
    }

    fn decode_base64(input: &str) -> Vec<u8> {
        let mut output = Vec::new();
        let mut accumulator = 0_u32;
        let mut bits = 0_u32;
        for byte in input.bytes() {
            if byte.is_ascii_whitespace() {
                continue;
            }
            if byte == b'=' {
                break;
            }
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                other => panic!("invalid base64 byte: {other}"),
            } as u32;
            accumulator = (accumulator << 6) | value;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                output.push((accumulator >> bits) as u8);
                accumulator &= (1 << bits) - 1;
            }
        }
        output
    }

    fn real_speech_fixture() -> Vec<f32> {
        let encoded = include_str!("testdata/speech_8k.pcm.b64");
        let bytes = decode_base64(encoded);
        assert_eq!(bytes.len(), 14_400);
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|sample| i16::from_le_bytes(*sample) as f32 / 32768.0)
            .collect()
    }

    fn resample_fixture(input: &[f32], output_len: usize) -> Vec<f32> {
        let ratio = input.len() as f32 / output_len as f32;
        (0..output_len)
            .map(|index| {
                let position = index as f32 * ratio;
                let left = position as usize;
                let fraction = position.fract();
                let a = input[left];
                let b = input.get(left + 1).copied().unwrap_or(a);
                a + (b - a) * fraction
            })
            .collect()
    }

    pub(crate) fn real_speech_fixture_pub() -> Vec<f32> {
        real_speech_fixture()
    }

    pub(crate) fn resample_fixture_pub(input: &[f32], output_len: usize) -> Vec<f32> {
        resample_fixture(input, output_len)
    }

    fn ai_only_params() -> DspParams {
        DspParams {
            preset_id: PresetId::Flat,
            bypass: false,
            input_gain_db: 0.0,
            close_rms: 0.0,
            voice_focus: 0.0,
            earphone: 0.0,
            ai_mix: 1.0,
            impact_reduction: 0.0,
            de_esser: 0.0,
            noise_reduction: 0.0,
            breath_suppression: 0.0,
            gate_enabled: false,
            gate_open_db: -42.0,
            radio_band: false,
            hpf_hz: 0.0,
            warmth_115hz_db: 0.0,
            mud_cut_320hz_db: 0.0,
            nasal_cut_950hz_db: 0.0,
            presence_3500hz_db: 0.0,
            de_ess_7000hz_db: 0.0,
            air_11000hz_db: 0.0,
            comp_threshold_db: -14.0,
            comp_ratio: 1.0,
            comp_makeup_db: 0.0,
            sub_warmth_mix: 0.0,
            smooth_voice: 0.0,
            de_reverb: 0.0,
            dynamic_eq: 0.0,
            auto_level: 0.0,
            parallel_comp: 0.0,
        }
    }

    fn process_fixture(rate: u32, params: DspParams) -> (Vec<f32>, Vec<f32>) {
        let fixture = real_speech_fixture();
        let input = resample_fixture(&fixture, fixture.len() * rate as usize / 8_000);
        let mut engine = Speech::new(rate, params).unwrap();
        let block = engine.output.len();
        let mut raw = Vec::new();
        let mut processed = Vec::new();
        for chunk in input.chunks(block) {
            let mut frame = vec![0.0; block];
            frame[..chunk.len()].copy_from_slice(chunk);
            engine.process(&frame, params).unwrap();
            raw.extend_from_slice(&engine.raw);
            processed.extend_from_slice(&engine.output);
        }
        let latency = engine.latency();
        (raw[latency..].to_vec(), processed[latency..].to_vec())
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32)
            .sqrt()
    }

    #[test]
    fn ai_only_processing_retains_loud_real_speech_at_native_rates() {
        let params = ai_only_params();
        for rate in [44_100, 48_000, 96_000] {
            let (raw, processed) = process_fixture(rate, params);
            let block = (rate as usize + 50) / 100;
            assert_eq!(raw.len(), processed.len());
            let mut active_raw = Vec::new();
            let mut active_processed = Vec::new();
            let mut worst_drop_db = 0.0_f32;
            for (raw_block, processed_block) in
                raw.chunks_exact(block).zip(processed.chunks_exact(block))
            {
                let raw_rms = rms(raw_block);
                if raw_rms < 0.03 {
                    continue;
                }
                let processed_rms = rms(processed_block);
                active_raw.extend_from_slice(raw_block);
                active_processed.extend_from_slice(processed_block);
                let drop_db = 20.0 * (raw_rms / processed_rms.max(1e-9)).log10();
                worst_drop_db = worst_drop_db.max(drop_db);
            }
            assert!(
                !active_raw.is_empty(),
                "fixture did not contain strong speech at {rate} Hz"
            );
            let overall_drop_db =
                20.0 * (rms(&active_raw) / rms(&active_processed).max(1e-9)).log10();
            assert!(
                overall_drop_db < 8.0,
                "AI removed {overall_drop_db:.1} dB of active speech at {rate} Hz"
            );
            assert!(
                worst_drop_db < 35.0,
                "AI removed {worst_drop_db:.1} dB from one strong speech frame at {rate} Hz"
            );
        }
    }

    #[test]
    fn default_profile_retains_active_real_speech() {
        let default = DspParams::from_preset(PresetId::CleanStudio);
        let scenarios = [
            ("default", default),
            (
                "no-legacy-cleanup",
                DspParams {
                    noise_reduction: 0.0,
                    breath_suppression: 0.0,
                    ..default
                },
            ),
            (
                "no-focus-earphone",
                DspParams {
                    voice_focus: 0.0,
                    earphone: 0.0,
                    ..default
                },
            ),
            ("ai-only", ai_only_params()),
        ];
        let mut failures = Vec::new();
        for rate in [44_100, 48_000, 96_000] {
            for (name, params) in scenarios {
                let (raw, processed) = process_fixture(rate, params);
                let block = (rate as usize + 50) / 100;
                let mut worst_drop_db = 0.0_f32;
                let mut active_frames = 0;
                for (raw_block, processed_block) in
                    raw.chunks_exact(block).zip(processed.chunks_exact(block))
                {
                    let raw_rms = rms(raw_block);
                    if raw_rms < 0.03 {
                        continue;
                    }
                    active_frames += 1;
                    let processed_rms = rms(processed_block);
                    let drop_db = 20.0 * (raw_rms / processed_rms.max(1e-9)).log10();
                    worst_drop_db = worst_drop_db.max(drop_db);
                }
                println!("{name} rate={rate} frames={active_frames} worst={worst_drop_db:.1} dB");
                if active_frames == 0 || worst_drop_db >= 35.0 {
                    failures.push(format!(
                        "{name} rate={rate} frames={active_frames} worst={worst_drop_db:.1} dB"
                    ));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "speech retention regressions:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn native_to_model_resampling_rejects_out_of_band_audio() {
        let rate = 96_000_u32;
        let mut converter = RateConverter::new(rate).unwrap();
        let input: Vec<f32> = (0..converter.native_block())
            .map(|index| {
                (index as f32 * std::f32::consts::TAU * 30_000.0 / rate as f32).sin() * 0.25
            })
            .collect();
        let mut model = vec![0.0; converter.model_block()];
        let mut analysed = Vec::new();
        for _ in 0..8 {
            converter.convert_to_model_into(&input, &mut model).unwrap();
            analysed.extend_from_slice(&model);
        }
        let alias_hz = 18_000.0_f32;
        let mut correlation = 0.0_f32;
        let mut energy = 0.0_f32;
        for (index, sample) in analysed.iter().enumerate() {
            let phase = index as f32 * std::f32::consts::TAU * alias_hz / 48_000.0;
            correlation += sample * phase.sin();
            energy += sample * sample;
        }
        let alias_amplitude = 2.0 * correlation.abs() / analysed.len() as f32;
        let signal_amplitude = (energy / analysed.len() as f32).sqrt();
        assert!(
            alias_amplitude < signal_amplitude * 0.02,
            "30 kHz input aliased to 18 kHz at {:.1}% amplitude",
            100.0 * alias_amplitude / signal_amplitude.max(1e-9)
        );
    }

    #[test]
    fn all_profiles_suppress_steady_room_noise() {
        assert_eq!(profiles().count(), 10);
        assert_eq!(profiles().filter(|id| *id == PresetId::Custom).count(), 1);
        assert_eq!(
            serde_json::from_str::<PresetId>(r#""my_voice""#).unwrap(),
            PresetId::Custom
        );
        for id in profiles() {
            let p = DspParams::from_preset(id);
            assert!(
                !p.bypass
                    && p.ai_mix >= 0.60
                    && p.noise_reduction >= 0.50
                    && p.breath_suppression >= 0.50
                    && p.earphone >= 0.60
                    && p.impact_reduction >= 0.65
            );
            let mut engine = Speech::new(44100, p).unwrap();
            let mut seed = 22u32;
            let (mut before, mut after) = (0.0_f32, 0.0_f32);
            for i in 0..120 {
                let frame: [f32; 441] = std::array::from_fn(|j| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let time = (i * 441 + j) as f32 / 44100.;
                    (time * std::f32::consts::TAU * 120.).sin() * 0.009
                        + seed as i32 as f32 / i32::MAX as f32 * 0.012
                });
                engine.process(&frame, p).unwrap();
                if i >= 60 {
                    before += engine.raw.iter().map(|x| x * x).sum::<f32>();
                    after += engine.output.iter().map(|x| x * x).sum::<f32>();
                }
            }
            println!("{id:?} {} dB", 10. * (after / before).log10());
            assert!(after < before * 0.15, "{id:?} insufficient attenuation");
        }
    }

    #[test]
    fn bypass_and_raw_are_aligned_at_native_rates() {
        let p = DspParams {
            bypass: true,
            ..DspParams::default()
        };
        for rate in [8000, 16000, 44100, 48000, 96000] {
            let mut engine = Speech::new(rate, p).unwrap();
            let n = engine.output.len();
            let offset_blocks = engine.latency().div_ceil(n);
            let mut input: Vec<_> = (0..n * 3).map(|i| (i as f32 * 0.01).sin()).collect();
            input.resize((offset_blocks + 3) * n, 0.0);
            let mut output = Vec::new();
            for frame in input.chunks_exact(n) {
                engine.process(frame, p).unwrap();
                assert_eq!(engine.raw, engine.output);
                output.extend_from_slice(&engine.output);
            }
            let offset = engine.latency();
            assert_eq!(output[offset..offset + 3 * n], input[..3 * n]);
        }
    }

    #[test]
    fn ai_stage_reduces_hiss_with_gate_and_band_cleanup_disabled() {
        let p = DspParams {
            gate_enabled: false,
            ai_mix: 1.0,
            noise_reduction: 0.0,
            impact_reduction: 0.0,
            breath_suppression: 0.0,
            de_esser: 0.0,
            ..DspParams::from_preset(PresetId::CleanStudio)
        };
        let mut engine = Speech::new(48000, p).unwrap();
        let mut seed = 1u32;
        let mut before = 0.0;
        let mut after = 0.0;
        for i in 0..100 {
            let frame: [f32; N] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32 * 0.02
            });
            engine.process(&frame, p).unwrap();
            if i >= 50 {
                before += engine.raw.iter().map(|x| x * x).sum::<f32>();
                after += engine.output.iter().map(|x| x * x).sum::<f32>();
            }
        }
        assert!(after.is_finite() && after < before * 0.25);
    }

    #[test]
    fn word_ending_trailing_syllable_is_not_suppressed() {
        let rate = 48_000_u32;
        let fixture = real_speech_fixture();
        let speech = resample_fixture(&fixture, fixture.len() * rate as usize / 8_000);
        let mut p = DspParams::from_preset(PresetId::CleanStudio);
        p.close_rms = 0.12; // calibrated from stressed syllables
        let mut engine = Speech::new(rate, p).unwrap();
        let block = engine.output.len();
        // Find active speech blocks (>= 0.04 RMS) and feed 400 ms loud + 350 ms soft (-13 dB) word ending.
        let active: Vec<&[f32]> = speech
            .chunks_exact(block)
            .filter(|c| rms(c) >= 0.04)
            .collect();
        assert!(active.len() >= 45, "not enough active speech frames");
        let mut raw_tail = Vec::new();
        let mut proc_tail = Vec::new();
        for frame_idx in 0..75 {
            let src = active[frame_idx % active.len()];
            let scale = if frame_idx < 40 { 1.0 } else { 0.22 };
            let frame: Vec<f32> = src.iter().map(|&s| s * scale).collect();
            engine.process(&frame, p).unwrap();
            if frame_idx >= 45 {
                raw_tail.extend_from_slice(&engine.raw);
                proc_tail.extend_from_slice(&engine.output);
            }
        }
        let drop_db = 20.0 * (rms(&raw_tail) / rms(&proc_tail).max(1e-9)).log10();
        println!("real-speech word-ending drop: {drop_db:.1} dB");
        assert!(
            drop_db < 10.0,
            "word ending was suppressed by {drop_db:.1} dB (expected < 10.0 dB)"
        );
    }

    #[test]
    fn initial_word_onset_consonant_is_not_suppressed() {
        let rate = 48_000_u32;
        let fixture = real_speech_fixture();
        let speech = resample_fixture(&fixture, fixture.len() * rate as usize / 8_000);
        let mut p = DspParams::from_preset(PresetId::CleanStudio);
        p.close_rms = 0.12;
        let mut engine = Speech::new(rate, p).unwrap();
        let block = engine.output.len();
        let active: Vec<&[f32]> = speech
            .chunks_exact(block)
            .filter(|c| rms(c) >= 0.04)
            .collect();
        assert!(active.len() >= 25);

        let mut raw_onset = Vec::new();
        let mut proc_onset = Vec::new();
        let mut seed = 77u32;
        // 0..600 ms: quiet room floor -> 600..640 ms: soft breathy initial consonant ("H") -> 640..900 ms: vowel ("ello")
        for frame_idx in 0..90 {
            let frame: Vec<f32> = if frame_idx < 60 {
                vec![0.0005; block]
            } else if frame_idx < 64 {
                (0..block)
                    .map(|_| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        (seed as i32 as f32 / i32::MAX as f32) * 0.018
                    })
                    .collect()
            } else {
                active[(frame_idx - 64) % active.len()].to_vec()
            };
            engine.process(&frame, p).unwrap();
            // engine.latency() is ~34 ms (~3.4 blocks), so frames 64..67 hold the 600..640 ms "H" onset.
            if (64..67).contains(&frame_idx) {
                raw_onset.extend_from_slice(&engine.raw);
                proc_onset.extend_from_slice(&engine.output);
            }
        }
        let drop_db = 20.0 * (rms(&raw_onset) / rms(&proc_onset).max(1e-9)).log10();
        println!("initial word onset ('H' in 'Hello') drop: {drop_db:.1} dB");
        assert!(
            drop_db < 8.0,
            "initial word onset was suppressed by {drop_db:.1} dB (expected < 8.0 dB)"
        );
    }

    #[test]
    fn ai_stage_reduces_hiss_at_native_rates() {
        let p = ai_only_params();
        for rate in [44_100_u32, 48_000, 96_000] {
            let mut engine = Speech::new(rate, p).unwrap();
            let block = engine.output.len();
            let mut seed = 1u32;
            let mut before = 0.0_f32;
            let mut after = 0.0_f32;
            for i in 0..100 {
                let frame: Vec<f32> = (0..block)
                    .map(|_| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        seed as i32 as f32 / i32::MAX as f32 * 0.02
                    })
                    .collect();
                engine.process(&frame, p).unwrap();
                if i >= 50 {
                    before += engine.raw.iter().map(|x| x * x).sum::<f32>();
                    after += engine.output.iter().map(|x| x * x).sum::<f32>();
                }
            }
            let atten_db = 10.0 * (after / before.max(1e-18)).max(1e-18).log10();
            assert!(
                after.is_finite() && after < before * 0.25,
                "rate={rate} Hz: expected >6 dB AI-only hiss attenuation, got {atten_db:.2} dB (before={before:.6}, after={after:.6})"
            );
        }
    }

    #[test]
    fn processed_and_raw_are_aligned_at_native_rates() {
        let p = DspParams {
            bypass: false,
            ai_mix: 0.98,
            voice_focus: 0.0,
            earphone: 0.0,
            ..DspParams::from_preset(PresetId::Flat)
        };
        for rate in [44_100_u32, 48_000, 96_000] {
            let (raw, processed) = process_fixture(rate, p);
            assert_eq!(raw.len(), processed.len());
            let max_lag = (rate as usize / 100).max(1); // +/- 10 ms search window
            let start = max_lag;
            let end = raw.len().saturating_sub(max_lag);
            let mut best_lag: isize = 0;
            let mut best_corr = f64::NEG_INFINITY;
            for lag in -(max_lag as isize)..=(max_lag as isize) {
                let proc_start = (start as isize + lag) as usize;
                let corr: f64 = raw[start..end]
                    .iter()
                    .zip(&processed[proc_start..proc_start + (end - start)])
                    .map(|(r, p)| (r.abs() as f64) * (p.abs() as f64))
                    .sum();
                if corr > best_corr {
                    best_corr = corr;
                    best_lag = lag;
                }
            }
            let max_allowed_lag = (rate as isize / 1000).max(1); // <= 1 ms
            assert!(
                best_lag.abs() <= max_allowed_lag,
                "rate={rate} Hz: raw vs processed envelope misaligned by {best_lag} samples (allowed +/-{max_allowed_lag})"
            );
        }
    }

    #[test]
    fn rnnoise_frame_alignment_probe() {
        let mut model = DenoiseState::new();
        let amplitudes = [0.5, 0.01, 0.5, 0.01, 0.5, 0.01];
        for (frame, amplitude) in amplitudes.into_iter().enumerate() {
            let input: [f32; N] = std::array::from_fn(|i| {
                amplitude * (i as f32 * std::f32::consts::TAU * 220.0 / 48_000.0).sin()
            });
            let mut output = [0.0; N];
            let probability = model.process_frame(&mut output, &input);
            let rms = |samples: &[f32]| {
                (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
            };
            println!(
                "frame={frame} input_rms={:.4} output_rms={:.4} probability={probability:.3}",
                rms(&input),
                rms(&output)
            );
        }
    }

    #[test]
    #[ignore = "supply a native-rate mono WAV in DEEPVOICE_MIC_WAV"]
    fn native_rnnoise_alignment_probe() {
        let path = std::env::var("DEEPVOICE_MIC_WAV").unwrap();
        let mut reader = hound::WavReader::open(path).unwrap();
        let spec = reader.spec();
        let samples: Vec<f32> = reader
            .samples::<i32>()
            .map(|x| x.unwrap() as f32 / 8_388_608.0)
            .collect();
        let block = (spec.sample_rate as usize + 50) / 100;
        let mut model = DenoiseState::new();
        let mut previous = vec![0.0; block];
        for (i, chunk) in samples.chunks(block).enumerate() {
            let mut input = vec![0.0; block];
            input[..chunk.len()].copy_from_slice(chunk);
            let mut frame = [0.0; N];
            let mut clean = [0.0; N];
            resample(&input, &mut frame);
            for value in &mut frame {
                *value = value.clamp(-1.0, 1.0) * SCALE;
            }
            model.process_frame(&mut clean, &frame);
            let mut wet = vec![0.0; block];
            resample(&clean, &mut wet);
            let rms = |samples: &[f32]| {
                (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
            };
            if i % 25 == 0 {
                println!(
                    "frame={i} previous_rms={:.4} wet_rms={:.4} ratio={:.3}",
                    rms(&previous),
                    rms(&wet) / SCALE,
                    rms(&wet) / SCALE / rms(&previous).max(1e-9)
                );
            }
            previous = input;
        }
    }

    #[test]
    #[ignore = "supply a native-rate mono WAV in DEEPVOICE_MIC_WAV"]
    fn native_fixture_denoise_diagnostics() {
        let path = std::env::var("DEEPVOICE_MIC_WAV").unwrap();
        let mut reader = hound::WavReader::open(path).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.channels, 1);
        let samples: Vec<f32> = match spec.bits_per_sample {
            16 => reader
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.0)
                .collect(),
            24 => reader
                .samples::<i32>()
                .map(|x| x.unwrap() as f32 / 8388608.0)
                .collect(),
            bits => panic!("unsupported fixture bit depth: {bits}"),
        };
        let p = DspParams::from_preset(PresetId::CleanStudio);
        let mut engine = Speech::new(spec.sample_rate, p).unwrap();
        let block = engine.output.len();
        let mut raw = Vec::new();
        let mut processed = Vec::new();
        for (i, chunk) in samples.chunks(block).enumerate() {
            let mut input = vec![0.0; block];
            input[..chunk.len()].copy_from_slice(chunk);
            engine.process(&input, p).unwrap();
            if i % 25 == 0 {
                let raw_rms = (engine.raw.iter().map(|x| x * x).sum::<f32>()
                    / engine.raw.len() as f32)
                    .sqrt();
                let crossings = engine
                    .raw
                    .windows(2)
                    .filter(|pair| pair[0].is_sign_positive() != pair[1].is_sign_positive())
                    .count();
                let periodicity = {
                    let min_lag = (spec.sample_rate as usize / 300).max(1);
                    let max_lag = (spec.sample_rate as usize / 70).min(engine.raw.len() / 2);
                    let energy: f32 = engine.raw.iter().map(|x| x * x).sum();
                    (min_lag..=max_lag)
                        .map(|lag| {
                            let correlation: f32 = engine.raw[lag..]
                                .iter()
                                .zip(&engine.raw[..engine.raw.len() - lag])
                                .map(|(a, b)| a * b)
                                .sum();
                            correlation / energy.max(1e-12)
                        })
                        .fold(0.0_f32, f32::max)
                };
                println!(
                    "frame={i} probability={:.3} steady_frames={} residual_gain={:.3} crossings={crossings} periodicity={periodicity:.3} raw={:.1} dBFS mix={:.1} earphone={:.1} focus={:.1} chain={:.1} dBFS",
                    engine.probability,
                    engine.steady_frames,
                    engine.residual_gain,
                    20.0 * raw_rms.max(1e-9).log10(),
                    20.0 * engine.debug_mix_rms.max(1e-9).log10(),
                    20.0 * engine.debug_earphone_rms.max(1e-9).log10(),
                    20.0 * engine.debug_focus_rms.max(1e-9).log10(),
                    20.0 * engine.debug_chain_rms.max(1e-9).log10(),
                );
            }
            raw.extend_from_slice(&engine.raw);
            processed.extend_from_slice(&engine.output);
        }
        let start = engine.latency().min(raw.len());
        let rms =
            |xs: &[f32]| (xs.iter().map(|x| x * x).sum::<f32>() / xs.len().max(1) as f32).sqrt();
        let raw_rms = rms(&raw[start..]);
        let processed_rms = rms(&processed[start..]);
        println!(
            "rate={} raw={:.2} dBFS processed={:.2} dBFS change={:.2} dB",
            spec.sample_rate,
            20.0 * raw_rms.max(1e-9).log10(),
            20.0 * processed_rms.max(1e-9).log10(),
            20.0 * (processed_rms / raw_rms.max(1e-9)).log10(),
        );
    }

    #[test]
    #[ignore = "supply a mono WAV in DEEPVOICE_MIC_WAV; simulated wind is mixed over the recording"]
    fn recorded_mic_audio_rejects_added_wind() {
        let mut reader =
            hound::WavReader::open(std::env::var("DEEPVOICE_MIC_WAV").unwrap()).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.channels, 1);
        let speech: Vec<f32> = match spec.bits_per_sample {
            16 => reader
                .samples::<i16>()
                .map(|sample| sample.unwrap() as f32 / 32768.0)
                .collect(),
            24 => reader
                .samples::<i32>()
                .map(|sample| sample.unwrap() as f32 / 8_388_608.0)
                .collect(),
            bits => panic!("unsupported fixture bit depth: {bits}"),
        };
        assert!(speech.len() > spec.sample_rate as usize * 2);

        let mut params = DspParams::from_preset(PresetId::Flat);
        params.ai_mix = 1.0;
        params.noise_reduction = 0.0;
        params.breath_suppression = 0.96;
        params.voice_focus = 0.0;
        params.earphone = 0.0;
        params.gate_enabled = false;
        params.hpf_hz = 0.0;
        params.comp_ratio = 1.0;
        params.comp_makeup_db = 0.0;

        let start = spec.sample_rate as usize;
        let end = (start + spec.sample_rate as usize).min(speech.len());
        let corner = 1.0 - (-std::f32::consts::TAU * 110.0 / spec.sample_rate as f32).exp();
        let mut seed = 0x6d2b_79f5u32;
        let mut lowpass = 0.0;
        let mut wind = vec![0.0_f32; speech.len()];
        let mut noisy_speech = speech.clone();
        for (i, (noise, sample)) in wind.iter_mut().zip(&mut noisy_speech).enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = seed as i32 as f32 / i32::MAX as f32;
            lowpass += corner * (white - lowpass);
            if (start..end).contains(&i) {
                *noise = lowpass * 2.2;
                *sample += *noise;
            }
        }

        let mut clean_engine = Speech::new(spec.sample_rate, params).unwrap();
        let mut windy_engine = Speech::new(spec.sample_rate, params).unwrap();
        let block = clean_engine.output.len();
        let mut clean_output = Vec::with_capacity(speech.len());
        let mut windy_output = Vec::with_capacity(speech.len());
        for offset in (0..speech.len()).step_by(block) {
            let mut clean_input = vec![0.0; block];
            let mut windy_input = vec![0.0; block];
            let count = block.min(speech.len() - offset);
            clean_input[..count].copy_from_slice(&speech[offset..offset + count]);
            windy_input[..count].copy_from_slice(&noisy_speech[offset..offset + count]);
            clean_engine.process(&clean_input, params).unwrap();
            windy_engine.process(&windy_input, params).unwrap();
            clean_output.extend_from_slice(&clean_engine.output);
            windy_output.extend_from_slice(&windy_engine.output);
        }

        let latency = clean_engine.latency();
        let region = (start + latency)..(end + latency).min(clean_output.len());
        let residual: Vec<f32> = region
            .clone()
            .map(|i| windy_output[i] - clean_output[i])
            .collect();
        let residual_rms = rms(&residual);
        let injected_rms = rms(&wind[start..end]);
        let attenuation_db = 20.0 * (residual_rms / injected_rms.max(1e-9)).log10();
        println!(
            "recorded mic audio + simulated wind: residual {:.1} dB relative to injected wind",
            attenuation_db
        );
        assert!(
            attenuation_db < -3.0,
            "recorded-voice wind residual was only attenuated {attenuation_db:.1} dB"
        );
    }

    #[test]
    #[ignore = "supply a 48 kHz mono 16-bit WAV in DEEPVOICE_TEST_WAV"]
    fn speech_with_background_noise() {
        let mut reader =
            hound::WavReader::open(std::env::var("DEEPVOICE_TEST_WAV").unwrap()).unwrap();
        let speech: Vec<_> = reader
            .samples::<i16>()
            .map(|x| x.unwrap() as f32 / SCALE)
            .collect();
        for id in profiles() {
            let p = DspParams::from_preset(id);
            let mut engine = Speech::new(48000, p).unwrap();
            let mut output = Vec::new();
            let mut seed = 1u32;
            let start = std::time::Instant::now();
            for i in 0..(speech.len() / N + 105) {
                let frame: [f32; N] = std::array::from_fn(|j| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = seed as i32 as f32 / i32::MAX as f32 * 0.01;
                    let index = i * N + j;
                    noise
                        + if index >= 48000 {
                            speech.get(index - 48000).copied().unwrap_or(0.0)
                        } else {
                            0.0
                        }
                });
                engine.process(&frame, p).unwrap();
                output.extend_from_slice(&engine.output);
            }
            let out = &output[engine.latency()..];
            let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            let floor = rms(&out[24000..48000]);
            let active = rms(&out[48000..48000 + speech.len()]);
            println!(
                "Speech RMS {active}, background RMS {floor}, elapsed {:?}",
                start.elapsed()
            );
            assert!(active > floor * 10.0 && active > rms(&speech) * 0.25);
            assert!(floor < 0.003);
        }
    }
}
