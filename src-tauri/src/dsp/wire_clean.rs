//! Zero-latency loose-wire & electrical hum cleaner.
//! 1. Sliding MAD impulse de-clicker erases 1-2 sample static/cable pops without smearing consonants.
//! 2. Narrowband-verified high-Q harmonic notch banks suppress steady 50 Hz / 60 Hz mains
//!    harmonics and 1 kHz USB bus whine only when a continuous electrical carrier is locked.

use super::biquad::{BiquadCoeffs, BiquadState};

const HUM_60_FREQS: [f32; 4] = [60.0, 120.0, 180.0, 240.0];
const HUM_50_FREQS: [f32; 4] = [50.0, 100.0, 150.0, 200.0];
const USB_FREQS: [f32; 2] = [1000.0, 2000.0];

struct NotchFamily<const N: usize> {
    notches: [(BiquadCoeffs, BiquadState); N],
    probe_narrow: (BiquadCoeffs, BiquadState),
    probe_wide: (BiquadCoeffs, BiquadState),
    probe_harmonic: Option<(BiquadCoeffs, BiquadState)>,
    narrow_env: f32,
    wide_env: f32,
    harmonic_env: f32,
    lock_frames: u8,
    mix: f32,
}

impl<const N: usize> NotchFamily<N> {
    fn new(sample_rate: f32, freqs: [f32; N], probe_hz: f32, second_probe_hz: Option<f32>) -> Self {
        let notches = freqs.map(|f| (BiquadCoeffs::notch(sample_rate, f, 30.0), BiquadState::new()));
        Self {
            notches,
            probe_narrow: (BiquadCoeffs::bandpass(sample_rate, probe_hz, 14.0), BiquadState::new()),
            probe_wide: (BiquadCoeffs::bandpass(sample_rate, probe_hz, 2.2), BiquadState::new()),
            probe_harmonic: second_probe_hz.map(|f| {
                (BiquadCoeffs::bandpass(sample_rate, f, 14.0), BiquadState::new())
            }),
            narrow_env: 0.0,
            wide_env: 0.0,
            harmonic_env: 0.0,
            lock_frames: 0,
            mix: 0.0,
        }
    }

    fn reset(&mut self) {
        for (_, st) in &mut self.notches {
            st.reset();
        }
        self.probe_narrow.1.reset();
        self.probe_wide.1.reset();
        if let Some((_, st)) = &mut self.probe_harmonic {
            st.reset();
        }
        self.narrow_env = 0.0;
        self.wide_env = 0.0;
        self.harmonic_env = 0.0;
        self.lock_frames = 0;
        self.mix = 0.0;
    }

    fn process_block(&mut self, samples: &mut [f32], strength: f32) {
        if samples.is_empty() {
            return;
        }
        let mut narrow_sq = 0.0_f32;
        let mut wide_sq = 0.0_f32;
        let mut harm_sq = 0.0_f32;

        for &x in samples.iter() {
            let n = self.probe_narrow.1.tick(x, &self.probe_narrow.0);
            let w = self.probe_wide.1.tick(x, &self.probe_wide.0);
            narrow_sq += n * n;
            wide_sq += w * w;
            if let Some((c, st)) = &mut self.probe_harmonic {
                let h = st.tick(x, c);
                harm_sq += h * h;
            }
        }
        let inv_n = 1.0 / samples.len() as f32;
        let n_rms = (narrow_sq * inv_n).sqrt();
        let w_rms = (wide_sq * inv_n).sqrt();
        let h_rms = (harm_sq * inv_n).sqrt();

        // Track sustained energy floor (fast enough to lock steady hum in ~160 ms).
        let alpha_n = if n_rms > self.narrow_env { 0.12 } else { 0.18 };
        let alpha_w = if w_rms > self.wide_env { 0.12 } else { 0.18 };
        self.narrow_env += alpha_n * (n_rms - self.narrow_env);
        self.wide_env += alpha_w * (w_rms - self.wide_env);
        if self.probe_harmonic.is_some() {
            let alpha_h = if h_rms > self.harmonic_env { 0.12 } else { 0.18 };
            self.harmonic_env += alpha_h * (h_rms - self.harmonic_env);
        }

        let tone_present = self.narrow_env.max(self.harmonic_env) > 0.00045
            && self.narrow_env.max(self.harmonic_env) > self.wide_env * 0.55;
        if tone_present {
            self.lock_frames = self.lock_frames.saturating_add(1).min(24);
        } else {
            self.lock_frames = self.lock_frames.saturating_sub(2);
        }

        // Wait ~100 ms of sustained electrical carrier before engaging notches.
        let target_mix = ((f32::from(self.lock_frames) - 8.0) / 8.0).clamp(0.0, 1.0) * strength;
        let step = (target_mix - self.mix) / samples.len() as f32;

        for x in samples.iter_mut() {
            self.mix += step;
            let dry = *x;
            let mut notched = dry;
            for (c, st) in &mut self.notches {
                notched = st.tick(notched, c);
            }
            *x = dry + self.mix * (notched - dry);
        }
    }
}

pub struct WireClean {
    history: [f32; 4],
    hum60: NotchFamily<4>,
    hum50: NotchFamily<4>,
    usb_buzz: NotchFamily<2>,
}

impl WireClean {
    pub fn new(sample_rate: f32) -> Self {
        let fs = sample_rate.max(8_000.0);
        Self {
            history: [0.0; 4],
            hum60: NotchFamily::new(fs, HUM_60_FREQS, 60.0, Some(120.0)),
            hum50: NotchFamily::new(fs, HUM_50_FREQS, 50.0, Some(100.0)),
            usb_buzz: NotchFamily::new(fs, USB_FREQS, 1000.0, None),
        }
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.hum60.reset();
        self.hum50.reset();
        self.usb_buzz.reset();
    }

    #[inline(always)]
    fn median4(a: f32, b: f32, c: f32, d: f32) -> f32 {
        let mut arr = [a, b, c, d];
        arr.sort_unstable_by(f32::total_cmp);
        0.5 * (arr[1] + arr[2])
    }

    /// Erases isolated 1-2 sample electrostatic / loose-wire clicks in place (0 latency).
    fn declick(&mut self, samples: &mut [f32], strength: f32) {
        if samples.len() < 4 || strength <= 0.01 {
            return;
        }
        let threshold_scale = 6.5 - 2.0 * strength; // 4.5..6.5x local neighbor spread
        let mut h = self.history;

        for i in 0..samples.len() {
            let cur = samples[i];
            let next1 = samples.get(i + 1).copied().unwrap_or(cur);
            let next2 = samples.get(i + 2).copied().unwrap_or(next1);

            // Check 1-sample spike using 2 left + 2 right neighbors.
            let left1 = h[3];
            let left2 = h[2];
            let med = Self::median4(left2, left1, next1, next2);
            let span = (left2 - med)
                .abs()
                .max((left1 - med).abs())
                .max((next1 - med).abs())
                .max((next2 - med).abs());
            let dev = (cur - med).abs();
            let cleaned = if dev > 0.025 && dev > span * threshold_scale && span < dev * 0.30 {
                let interp = 0.5 * (left1 + next1);
                cur + strength * (interp - cur)
            } else if i + 1 < samples.len() {
                // Check 2-sample loose-wire impulse `[cur, next1]` flanked by `[left2, left1]` and `[next2, next3]`.
                let next3 = samples.get(i + 3).copied().unwrap_or(next2);
                let pair_med = Self::median4(left2, left1, next2, next3);
                let outer_span = (left2 - pair_med)
                    .abs()
                    .max((left1 - pair_med).abs())
                    .max((next2 - pair_med).abs())
                    .max((next3 - pair_med).abs());
                let dev_cur = (cur - pair_med).abs();
                let dev_n1 = (next1 - pair_med).abs();
                if dev_cur > 0.03
                    && dev_n1 > 0.03
                    && dev_cur > outer_span * (threshold_scale + 0.5)
                    && dev_n1 > outer_span * (threshold_scale + 0.5)
                    && outer_span < dev_cur.min(dev_n1) * 0.25
                {
                    let interp = left1 + (next2 - left1) * (1.0 / 3.0);
                    cur + strength * (interp - cur)
                } else {
                    cur
                }
            } else {
                cur
            };

            samples[i] = cleaned;
            h = [h[1], h[2], h[3], cleaned];
        }
        self.history = h;
    }

    pub fn process_block(&mut self, samples: &mut [f32], click_strength: f32, hum_strength: f32) {
        let click_amt = click_strength.clamp(0.0, 1.0);
        if click_amt > 0.01 {
            self.declick(samples, click_amt);
        }
        let hum_amt = hum_strength.clamp(0.0, 1.0);
        if hum_amt > 0.01 {
            self.hum60.process_block(samples, hum_amt);
            self.hum50.process_block(samples, hum_amt);
            self.usb_buzz.process_block(samples, hum_amt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn bypass_leaves_audio_unchanged() {
        let mut clean = WireClean::new(48_000.0);
        let orig = vec![0.1, -0.2, 0.85, -0.75, 0.05, 0.02];
        let mut buf = orig.clone();
        clean.process_block(&mut buf, 0.0, 0.0);
        assert_eq!(buf, orig);
    }

    #[test]
    fn removes_loose_wire_clicks_without_dulling_speech() {
        let fs = 48_000.0_f32;
        let mut clean = WireClean::new(fs);
        let speech: Vec<f32> = (0..960)
            .map(|i| 0.12 * (TAU * 210.0 * i as f32 / fs).sin() + 0.04 * (TAU * 1800.0 * i as f32 / fs).sin())
            .collect();
        let mut clicked = speech.clone();
        clicked[120] = 0.92;
        clicked[420] = -0.88;
        clicked[421] = -0.82; // 2-sample loose-wire burst

        clean.process_block(&mut clicked, 1.0, 1.0);
        let spike_err = (clicked[120] - speech[120])
            .abs()
            .max((clicked[420] - speech[420]).abs())
            .max((clicked[421] - speech[421]).abs());
        assert!(
            spike_err < 0.08,
            "loose-wire click survived de-clicker: err={spike_err:.3}"
        );

        let speech_rms = (speech.iter().map(|x| x * x).sum::<f32>() / speech.len() as f32).sqrt();
        let out_rms = (clicked.iter().map(|x| x * x).sum::<f32>() / clicked.len() as f32).sqrt();
        assert!(
            (out_rms / speech_rms) > 0.95,
            "voice energy altered by de-clicker: ratio={:.3}",
            out_rms / speech_rms
        );
    }

    #[test]
    fn notches_60hz_and_usb_hum_while_sparing_isolated_voice() {
        let fs = 48_000.0_f32;
        let mut wire = WireClean::new(fs);
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();

        // Feed 600 ms of 60 Hz + 120 Hz + 1 kHz wire buzz.
        let mut hum_out = Vec::new();
        for b in 0..60 {
            let mut block: Vec<f32> = (0..480)
                .map(|i| {
                    let t = (b * 480 + i) as f32 / fs;
                    0.04 * (TAU * 60.0 * t).sin()
                        + 0.03 * (TAU * 120.0 * t).sin()
                        + 0.03 * (TAU * 1000.0 * t).sin()
                })
                .collect();
            let in_rms = rms(&block);
            wire.process_block(&mut block, 1.0, 1.0);
            if b >= 50 {
                hum_out.push(rms(&block) / in_rms);
            }
        }
        let avg_hum_ratio = hum_out.iter().sum::<f32>() / hum_out.len() as f32;
        assert!(
            avg_hum_ratio < 0.25,
            "steady electrical hum was not notched deeply enough: ratio={avg_hum_ratio:.3}"
        );

        // Fresh WireClean on isolated 180 Hz + 350 Hz voice must NOT lose level.
        let mut clean_voice = WireClean::new(fs);
        let mut voice_retention = Vec::new();
        for b in 0..40 {
            let mut block: Vec<f32> = (0..480)
                .map(|i| {
                    let t = (b * 480 + i) as f32 / fs;
                    0.12 * (TAU * 180.0 * t).sin() + 0.06 * (TAU * 350.0 * t).sin()
                })
                .collect();
            let in_rms = rms(&block);
            clean_voice.process_block(&mut block, 1.0, 1.0);
            if b >= 30 {
                voice_retention.push(rms(&block) / in_rms);
            }
        }
        let avg_voice = voice_retention.iter().sum::<f32>() / voice_retention.len() as f32;
        assert!(
            avg_voice > 0.94,
            "clean voice was over-notched: retention={avg_voice:.3}"
        );
    }
}
