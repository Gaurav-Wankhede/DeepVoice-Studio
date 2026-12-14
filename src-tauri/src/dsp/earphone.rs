//! Attenuate low-frequency air pressure and quieter, distant sounds. Level
//! separation cannot identify a speaker or unmix simultaneous voices.
pub(super) struct Earphone {
    bass: f32,
    bass_coeff: f32,
    rumble: f32,
    rumble_coeff: f32,
    reference: f32,
    hold: u8,
    gain: f32,
    wind: f32,
    rush: u8,
    exhale_frames: u8,
}
impl Earphone {
    pub fn new(rate: f32) -> Self {
        let pole = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate).exp();
        Self {
            bass: 0.,
            bass_coeff: pole(220.),
            rumble: 0.,
            rumble_coeff: pole(80.),
            reference: 0.008,
            hold: 20,
            gain: 1.,
            wind: 0.,
            rush: 0,
            exhale_frames: 0,
        }
    }
    #[cfg(test)]
    pub fn process(&mut self, samples: &mut [f32], speech: f32, strength: f32) {
        self.process_with_lookahead(samples, speech, strength, 0.0);
    }

    pub fn process_with_lookahead(
        &mut self,
        samples: &mut [f32],
        speech: f32,
        strength: f32,
        lookahead_level: f32,
    ) {
        let mut power = 0.;
        let mut residual = 0.;
        for &x in samples.iter() {
            self.rumble += self.rumble_coeff * (x - self.rumble);
            power += x * x;
            residual += (x - self.rumble).powi(2);
        }
        let level = (power / samples.len() as f32).sqrt();
        let low_ratio = residual / (power + 1e-12);
        // Wind has most of its energy below the voice fundamental. Leave
        // higher-frequency consonants intact by subtracting just the bass.
        let wind = ((0.50 - low_ratio) * 3.8).clamp(0., 1.) * strength;
        if speech > 0.58 && wind < 0.4 && level > 0.002 {
            self.reference += (level.min(0.10) - self.reference)
                * if level > self.reference { 0.035 } else { 0.002 };
        }
        let relative = level.max(lookahead_level) / self.reference.max(0.001);
        if relative > 0.24 {
            self.hold = 26;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        let quiet = if self.hold == 0 {
            ((0.24 - relative) * 6.).clamp(0., 1.)
        } else {
            0.
        };
        // Broadband blowing can carry more energy than speech. Require
        // noise-like samples and low model confidence to avoid treating
        // short unvoiced consonants as wind, while reacting within 10-20 ms.
        let crossings = samples
            .windows(2)
            .filter(|p| p[0].is_sign_positive() != p[1].is_sign_positive())
            .count();
        // Cancel post-speech hang time early if unvoiced turbulent breath dominates >= 20 ms.
        // Check raw lookahead_level too so upstream attenuation doesn't re-open Earphone mid-exhale.
        if speech >= 0.48 {
            self.exhale_frames = 0;
        } else if speech < 0.42
            && crossings * 12 > samples.len()
            && level.max(lookahead_level) > 0.002
        {
            self.exhale_frames = self.exhale_frames.saturating_add(1).min(12);
        } else {
            self.exhale_frames = self.exhale_frames.saturating_sub(1);
        }
        if self.exhale_frames >= 2 {
            self.hold = 0;
        }
        self.rush = if (crossings * 5 > samples.len() && speech < 0.42 && relative > 1.8)
            || self.exhale_frames >= 2
        {
            self.rush.saturating_add(1)
        } else {
            0
        };
        let turbulent = if self.exhale_frames >= 2 {
            ((f32::from(self.rush) - 1.) / 2.).clamp(0., 1.)
        } else {
            ((f32::from(self.rush) - 5.) / 4.).clamp(0., 1.)
        };
        let target = 1. - strength * quiet.max(turbulent) * 0.90;
        let gain_step = (target - self.gain) * if target > self.gain { 1.0 } else { 0.22 }
            / samples.len() as f32;
        let wind_step =
            (wind - self.wind) * if wind > self.wind { 1.0 } else { 0.35 } / samples.len() as f32;
        for x in samples {
            self.gain += gain_step;
            self.wind += wind_step;
            self.bass += self.bass_coeff * (*x - self.bass);
            *x = (*x - self.wind * self.bass) * self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sustained_air_and_distant_noise_fall_but_speech_recovers() {
        let mut e = Earphone::new(48000.);
        let mut seed = 9u32;
        for amplitude in [0.12, 0.0006] {
            for _ in 0..60 {
                let mut wave: [f32; 480] = std::array::from_fn(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    amplitude * (seed as i32 as f32 / i32::MAX as f32)
                });
                e.process(&mut wave, 0.1, 1.);
            }
            assert!(e.gain < 0.16);
            for _ in 0..2 {
                let mut speech: [f32; 480] =
                    std::array::from_fn(|i| 0.04 * (i as f32 * 0.03).sin());
                e.process(&mut speech, 0.95, 1.);
            }
            assert!(e.gain > 0.95);
        }
    }
    fn ratio(hz: f32) -> f32 {
        let mut filter = Earphone::new(48000.);
        let mut before = 0.;
        let mut after = 0.;
        for i in 0..50 {
            let mut frame: [f32; 480] = std::array::from_fn(|k| {
                0.05 * (std::f32::consts::TAU * hz * (i * 480 + k) as f32 / 48000.).sin()
            });
            before += frame.iter().map(|x| x * x).sum::<f32>();
            filter.process(&mut frame, 0.8, 1.);
            after += frame.iter().map(|x| x * x).sum::<f32>();
        }
        after / before
    }
    #[test]
    fn air_pressure_reduced_without_dulling_voiced_tones() {
        assert!(ratio(35.) < 0.1);
        assert!(ratio(125.) > 0.95);
    }
}
