//! Subtle real-time vocal pitch smoothing (YIN F0 tracker + dual-tap Hann
//! overlap-add shifter) to stabilize cold/hoarse pitch jitter without robotic artifacts.

use std::f32::consts::TAU;

const BUF_LEN: usize = 2048;
const ANALYSIS_LEN: usize = 512;

pub struct SmoothVoice {
    ring: Vec<f32>,
    write_idx: usize,
    analysis: Vec<f32>,
    diff: Vec<f32>,
    cmndf: Vec<f32>,
    sample_rate: f32,
    smoothed_f0: f32,
    ratio: f32,
    phase: f32,
    window_samples: f32,
    voiced_confidence: f32,
    samples_since_analysis: usize,
    analysis_hop: usize,
}

impl SmoothVoice {
    pub fn new(sample_rate: f32) -> Self {
        let rate = sample_rate.max(8_000.0);
        Self {
            ring: vec![0.0; BUF_LEN],
            write_idx: 0,
            analysis: vec![0.0; ANALYSIS_LEN],
            diff: vec![0.0; ANALYSIS_LEN / 2],
            cmndf: vec![0.0; ANALYSIS_LEN / 2],
            sample_rate: rate,
            smoothed_f0: 0.0,
            ratio: 1.0,
            phase: 0.0,
            window_samples: (rate * 0.022).clamp(256.0, 1024.0),
            voiced_confidence: 0.0,
            samples_since_analysis: 0,
            analysis_hop: (rate * 0.01).round().max(64.0) as usize,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_idx = 0;
        self.smoothed_f0 = 0.0;
        self.ratio = 1.0;
        self.phase = 0.0;
        self.samples_since_analysis = 0;
    }

    pub fn set_voice_confidence(&mut self, confidence: f32) {
        self.voiced_confidence = confidence.clamp(0.0, 1.0);
    }

    fn read_delayed(&self, delay: f32) -> f32 {
        let d = delay.clamp(1.0, (BUF_LEN - 2) as f32);
        let idx_f = (self.write_idx as f32 + BUF_LEN as f32 - d) % BUF_LEN as f32;
        let i0 = idx_f as usize % BUF_LEN;
        let i1 = (i0 + 1) % BUF_LEN;
        let frac = idx_f - idx_f.floor();
        self.ring[i0] + (self.ring[i1] - self.ring[i0]) * frac
    }

    /// YIN fundamental frequency estimator over 75..360 Hz.
    fn detect_f0(&mut self) -> Option<f32> {
        let decimate = (self.sample_rate / 12_000.0).floor().max(1.0) as usize;
        let eff_rate = self.sample_rate / decimate as f32;
        let n = ANALYSIS_LEN;
        let mut energy = 0.0_f32;
        for i in 0..n {
            let back = (n - 1 - i) * decimate + 1;
            let s = self.ring[(self.write_idx + BUF_LEN - (back % BUF_LEN)) % BUF_LEN];
            self.analysis[i] = s;
            energy += s * s;
        }
        if (energy / n as f32).sqrt() < 0.008 {
            return None;
        }

        let half = n / 2;
        let min_tau = (eff_rate / 360.0).floor().max(4.0) as usize;
        let max_tau = (eff_rate / 75.0).ceil().min((half - 2) as f32) as usize;
        if max_tau <= min_tau {
            return None;
        }

        self.diff[0] = 0.0;
        self.cmndf[0] = 1.0;
        let mut running_sum = 0.0_f32;
        for tau in 1..=max_tau {
            let mut sum = 0.0_f32;
            for j in 0..half {
                let d = self.analysis[j] - self.analysis[j + tau];
                sum += d * d;
            }
            self.diff[tau] = sum;
            running_sum += sum;
            self.cmndf[tau] = if running_sum > 1e-12 {
                sum * tau as f32 / running_sum
            } else {
                1.0
            };
        }

        // Find first local minimum below YIN threshold 0.18, or global minimum < 0.25.
        let mut best_tau = None;
        let mut min_val = 0.25_f32;
        for tau in min_tau..max_tau {
            let v = self.cmndf[tau];
            if v < 0.18 && v <= self.cmndf[tau - 1] && v <= self.cmndf[tau + 1] {
                best_tau = Some(tau);
                break;
            }
            if v < min_val {
                min_val = v;
                best_tau = Some(tau);
            }
        }
        let tau = best_tau?;
        // Parabolic refinement for sub-sample frequency precision.
        let s0 = self.cmndf[tau.saturating_sub(1)];
        let s1 = self.cmndf[tau];
        let s2 = self.cmndf[(tau + 1).min(max_tau)];
        let denom = 2.0 * (2.0 * s1 - s0 - s2);
        let shift = if denom.abs() > 1e-6 {
            ((s0 - s2) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let refined_tau = tau as f32 + shift;
        let f0 = eff_rate / refined_tau.max(1.0);
        (75.0..=360.0).contains(&f0).then_some(f0)
    }

    fn update_target_ratio(&mut self, amount: f32) {
        if self.voiced_confidence < 0.35 && amount < 0.85 {
            // Unvoiced/consonant frame: relax back to 1.0x pitch ratio.
            self.ratio += 0.25 * (1.0 - self.ratio);
            return;
        }
        let Some(f0) = self.detect_f0() else {
            self.ratio += 0.25 * (1.0 - self.ratio);
            return;
        };
        if self.smoothed_f0 <= 0.0 || (f0 / self.smoothed_f0 - 1.0).abs() > 0.35 {
            self.smoothed_f0 = f0;
        } else {
            // Smooth out rapid cold/hoarse pitch jitter before quantizing.
            self.smoothed_f0 += 0.35 * (f0 - self.smoothed_f0);
        }

        // Chromatic semitone quantization with +-15 cent humanize deadzone.
        let midi = 69.0 + 12.0 * (self.smoothed_f0 / 440.0).log2();
        let nearest = midi.round();
        let cents = (midi - nearest) * 100.0;
        let target_midi = if cents.abs() <= 15.0 {
            midi
        } else {
            midi + (nearest - midi) * (amount * 0.78).clamp(0.0, 0.90)
        };
        let target_f0 = 440.0 * 2.0_f32.powf((target_midi - 69.0) / 12.0);
        let raw_ratio = (target_f0 / f0).clamp(0.917, 1.091); // max +-1.5 semitones
        let retune_speed = 0.08 + 0.32 * amount;
        self.ratio += retune_speed * (raw_ratio - self.ratio);
    }

    pub fn process_block(&mut self, samples: &mut [f32], amount: f32) {
        let strength = amount.clamp(0.0, 1.0);
        if strength <= 0.01 {
            for &s in samples.iter() {
                self.ring[self.write_idx] = s;
                self.write_idx = (self.write_idx + 1) % BUF_LEN;
            }
            self.ratio = 1.0;
            return;
        }

        let wet_mix = (strength * 0.85).clamp(0.0, 0.85);
        for s in samples.iter_mut() {
            let dry = *s;
            self.ring[self.write_idx] = dry;
            self.write_idx = (self.write_idx + 1) % BUF_LEN;
            self.samples_since_analysis += 1;
            if self.samples_since_analysis >= self.analysis_hop {
                self.samples_since_analysis = 0;
                self.update_target_ratio(strength);
            }

            let step = (1.0 - self.ratio) / self.window_samples;
            self.phase = (self.phase + step).rem_euclid(1.0);
            let p1 = self.phase;
            let p2 = (self.phase + 0.5).rem_euclid(1.0);
            let d1 = p1 * self.window_samples + 4.0;
            let d2 = p2 * self.window_samples + 4.0;
            let w1 = 0.5 * (1.0 - (TAU * p1).cos());
            let w2 = 0.5 * (1.0 - (TAU * p2).cos());
            let shifted = self.read_delayed(d1) * w1 + self.read_delayed(d2) * w2;
            *s = dry + wet_mix * (shifted - dry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_is_transparent() {
        let mut smoother = SmoothVoice::new(48_000.0);
        let orig: Vec<f32> = (0..480).map(|i| (i as f32 * 0.03).sin() * 0.2).collect();
        let mut buf = orig.clone();
        smoother.process_block(&mut buf, 0.0);
        assert_eq!(buf, orig);
    }

    #[test]
    fn yin_detects_voiced_sine_pitch() {
        let rate = 48_000.0;
        let mut smoother = SmoothVoice::new(rate);
        smoother.set_voice_confidence(0.95);
        let freq = 146.83_f32; // D3
        let mut buf: Vec<f32> = (0..2048)
            .map(|i| 0.25 * (TAU * freq * i as f32 / rate).sin())
            .collect();
        smoother.process_block(&mut buf, 0.5);
        let detected = smoother.detect_f0().expect("expected valid F0");
        assert!(
            (detected - freq).abs() < 3.0,
            "expected ~{freq} Hz, got {detected:.2} Hz"
        );
    }

    #[test]
    fn unvoiced_noise_leaves_ratio_at_unity() {
        let mut smoother = SmoothVoice::new(48_000.0);
        smoother.set_voice_confidence(0.05);
        let mut seed = 42u32;
        let mut buf: Vec<f32> = (0..1024)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed as i32 as f32 / i32::MAX as f32) * 0.1
            })
            .collect();
        smoother.process_block(&mut buf, 0.5);
        assert!((smoother.ratio - 1.0).abs() < 0.01);
        assert!(buf.iter().all(|s| s.is_finite()));
    }
}
