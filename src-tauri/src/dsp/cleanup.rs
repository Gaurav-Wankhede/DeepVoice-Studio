//! Complementary low, mid and high bands with independent noise estimates.
//! Accumulate 10 ms statistics across arbitrary callback boundaries.
pub(super) struct Cleanup {
    filters: [f32; 2],
    poles: [f32; 2],
    energy: [f32; 3],
    floor: [f32; 3],
    gain: [f32; 3],
    target: [f32; 3],
    count: usize,
    crossings: usize,
    previous_sample: f32,
    frame: usize,
    airy_frames: u8,
    airflow_frames: u8,
    onset_guard: u8,
    prev_total: f32,
    recover: f32,
    reduce: f32,
    airflow_reduce: f32,
    airflow_active: bool,
    voice_prob: f32,
    voiced_trail: u8,
    pitch: super::pitch::PitchRing,
}

impl Cleanup {
    pub fn new(rate: f32) -> Self {
        let pole = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate).exp();
        Self {
            filters: [0.0; 2],
            // Boundaries follow wind-noise energy (typically below ~1.2 kHz)
            // instead of speech-presence bands. This makes mic turbulence
            // visible to the detector even when the blast is loud.
            poles: [pole(200.0), pole(1200.0)],
            energy: [0.0; 3],
            floor: [1e-7; 3],
            gain: [1.0; 3],
            target: [1.0; 3],
            count: 0,
            crossings: 0,
            previous_sample: 0.0,
            frame: (rate * 0.01).round().max(1.0) as usize,
            airy_frames: 0,
            airflow_frames: 0,
            onset_guard: 0,
            prev_total: 0.0,
            recover: pole(120.0),
            reduce: pole(12.0),
            airflow_reduce: pole(180.0),
            airflow_active: false,
            voice_prob: 0.0,
            voiced_trail: 0,
            pitch: super::pitch::PitchRing::new(rate),
        }
    }

    pub fn follow_voice(&mut self, probability: f32) {
        self.voice_prob = probability;
        if probability >= 0.50 {
            self.voiced_trail = 75;
        } else {
            self.voiced_trail = self.voiced_trail.saturating_sub(1);
        }
    }

    pub fn process(&mut self, samples: &mut [f32], noise: f32, breath: f32) {
        for x in samples {
            if x.is_sign_positive() != self.previous_sample.is_sign_positive() {
                self.crossings += 1;
            }
            self.previous_sample = *x;
            for (lp, a) in self.filters.iter_mut().zip(self.poles) {
                *lp += a * (*x - *lp);
            }
            let [low, mid] = self.filters;
            self.pitch.push_sample(mid);
            let bands = [low, mid - low, *x - mid];
            let mut out = *x;
            for (i, band) in bands.into_iter().enumerate() {
                self.energy[i] += band * band;
                let delta = self.target[i] - self.gain[i];
                self.gain[i] += delta
                    * if delta > 0.0 {
                        self.recover
                    } else if self.airflow_active {
                        self.airflow_reduce
                    } else {
                        self.reduce
                    };
                out += band * (self.gain[i] - 1.0);
            }
            *x = out;
            self.count += 1;
            if self.count == self.frame {
                self.update(noise, breath);
                self.count = 0;
                self.crossings = 0;
                self.energy.fill(0.0);
            }
        }
    }

    fn update(&mut self, noise: f32, breath: f32) {
        let power = self.energy.map(|e| e / self.frame as f32);
        let total = power.iter().sum::<f32>();
        // Air striking a headset mic is non-stationary and often much louder
        // than room noise. Detect its low/mid-heavy spectrum plus noisy
        // crossings; do not gate this path on an absolute loudness ceiling.
        let low_mid = (power[0] + power[1]) / (total + 1e-12);
        let high = power[2] / (total + 1e-12);
        let crossing_rate = self.crossings as f32 / self.frame as f32;
        let low_to_mid_db = 10.0 * ((power[0] + 1e-12) / (power[1] + power[2] + 1e-12)).log10();
        let unvoiced_postfix = self.voiced_trail > 0 && self.voice_prob < 0.20;
        if !unvoiced_postfix && total > self.prev_total.max(1e-5) * 2.1 && low_to_mid_db <= 5.5 {
            self.onset_guard = 4;
            self.airflow_frames = 0;
        } else {
            self.onset_guard = self.onset_guard.saturating_sub(1);
        }
        self.prev_total = total;
        let periodicity = self.pitch.periodicity();
        // Airflow tends to put disproportionate energy below 200 Hz without
        // stable pitch, or sustained non-speech exhale (`voice_prob < 0.20`) right after words.
        let aperiodic_wind =
            self.onset_guard == 0 && low_to_mid_db > 4.0 && periodicity < 0.45;
        let turbulent_burst = low_mid > 0.70 && high < 0.28 && crossing_rate > 0.045;
        let postfix_exhale = unvoiced_postfix
            && ((total > 0.000012 && (periodicity < 0.48 || (crossing_rate > 0.035 && low_mid > 0.20)))
                || (self.airflow_active && total > 1e-8));
        if postfix_exhale {
            self.voiced_trail = self.voiced_trail.max(10);
        }
        let airflow = (total > 0.00003 && (aperiodic_wind || turbulent_burst)) || postfix_exhale;
        let airy = power[0] < 0.18 * total && total < 0.08;
        self.airy_frames = if airy {
            self.airy_frames.saturating_add(1).min(16)
        } else {
            self.airy_frames.saturating_sub(2)
        };
        let (airy_start, airy_ramp) = if total > 0.0064 {
            (2.0, 3.0)
        } else {
            (6.0, 5.0)
        };
        let airy_confidence = ((self.airy_frames as f32 - airy_start) / airy_ramp).clamp(0.0, 1.0);
        // A close plosive is a sustained, low-heavy burst. Delay activation
        // long enough to preserve short consonants and brief breaths.
        self.airflow_frames = if airflow {
            self.airflow_frames.saturating_add(1).min(16)
        } else if self.airflow_frames > 0 {
            self.airflow_frames.saturating_sub(1)
        } else {
            0
        };
        let airflow_confidence = if postfix_exhale {
            ((self.airflow_frames as f32 - 2.0) / 2.0).clamp(0.0, 1.0)
        } else {
            (self.airflow_frames as f32 / 2.0).clamp(0.0, 1.0)
        };
        self.airflow_active = airflow_confidence > 0.4;
        let confidence = airy_confidence.max(airflow_confidence);
        for (i, p) in power.into_iter().enumerate() {
            // Follow quieter intervals quickly. Limit upward movement so a
            // long vowel cannot become the estimated background level.
            let floor = &mut self.floor[i];
            let estimate = p.min(0.0001);
            let speed = if estimate < *floor { 0.18 } else { 0.025 };
            *floor += speed * (estimate - *floor);
            let mask = (1.5 * *floor / (p + 1e-12)).min(1.0);
            let breath_gain = (1.0 - breath * confidence).powi(2);
            // Release band attenuation cleanly only on genuine periodic voiced speech, never on aperiodic air blasts.
            let voice_open =
                if !airflow && periodicity >= 0.45 && self.voiced_trail > 0 && self.voice_prob >= 0.58 {
                    1.0
                } else {
                    (1.0 - noise * mask) * breath_gain
                };
            self.target[i] = voice_open;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize, level: f32) -> Vec<f32> {
        let mut seed = 123u32;
        (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                level * (seed as i32 as f32 / i32::MAX as f32)
            })
            .collect()
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    fn steady_noise_falls_and_low_voice_recovers() {
        let mut cleanup = Cleanup::new(48000.0);
        let mut room = noise(96000, 0.012);
        let before = power(&room[72000..]);
        for block in room.chunks_mut(257) {
            cleanup.process(block, 0.7, 0.0);
        }
        let ratio = power(&room[72000..]) / before;
        println!("room change {} dB", 10.0 * ratio.log10());
        assert!(ratio < 0.16);
        let mut voice: Vec<_> = (0..24000)
            .map(|i| 0.12 * (i as f32 * std::f32::consts::TAU / 400.0).sin())
            .collect();
        let before = power(&voice[2400..]);
        cleanup.process(&mut voice, 0.7, 0.8);
        assert!(power(&voice[2400..]) > before * 0.9);
    }

    #[test]
    fn sustained_air_falls_but_short_burst_passes() {
        let mut air = noise(18000, 0.06);
        let original = air.clone();
        Cleanup::new(44100.0).process(&mut air, 0.0, 0.8);
        assert_eq!(air[..2205], original[..2205]);
        let ratio = power(&air[9000..]) / power(&original[9000..]);
        println!("air change {} dB", 10.0 * ratio.log10());
        assert!(ratio < 0.06);
    }

    #[test]
    fn loud_flowing_air_is_reduced() {
        let mut air = noise(24000, 0.15);
        let original = air.clone();
        Cleanup::new(44100.0).process(&mut air, 0.98, 0.90);
        let ratio = power(&air[12000..]) / power(&original[12000..]);
        assert!(
            ratio < 0.08,
            "loud airflow reduction was only {:.1} dB",
            10.0 * ratio.log10()
        );
    }

    #[test]
    fn close_mic_gust_is_reduced_above_the_old_loudness_ceiling() {
        let mut seed = 0x4d59_5df4u32;
        let mut low_pass = 0.0f32;
        let mut gust = Vec::with_capacity(48_000);
        for _ in 0..48_000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = seed as i32 as f32 / i32::MAX as f32;
            low_pass += 0.055 * (white - low_pass);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let hiss = seed as i32 as f32 / i32::MAX as f32;
            gust.push(0.72 * low_pass + 0.22 * hiss);
        }
        let original = gust.clone();
        let before = power(&original[12_000..]);
        let mut cleanup = Cleanup::new(48_000.0);
        for block in gust.chunks_mut(480) {
            cleanup.process(block, 1.0, 0.96);
        }
        let after = power(&gust[12_000..]);
        let attenuation_db = 10.0 * (after / before).log10();
        assert!(
            attenuation_db < -18.0,
            "close-mic gust was only attenuated {attenuation_db:.1} dB"
        );
    }

    #[test]
    fn low_pitched_periodic_voice_is_not_classified_as_wind() {
        let mut cleanup = Cleanup::new(48_000.0);
        let mut voice: Vec<f32> = (0..48_000)
            .map(|i| {
                let phase = i as f32 * std::f32::consts::TAU * 90.0 / 48_000.0;
                0.16 * phase.sin() + 0.035 * (2.0 * phase).sin()
            })
            .collect();
        let before = power(&voice[24_000..]);
        for block in voice.chunks_mut(480) {
            cleanup.process(block, 0.0, 0.96);
        }
        let after = power(&voice[24_000..]);
        assert!(
            after > before * 0.90,
            "periodic 90 Hz voice was attenuated by {:.1} dB",
            10.0 * (after / before).log10()
        );
    }

    #[test]
    fn disabled_cleanup_is_transparent() {
        let mut audio = noise(48000, 0.01);
        let original = audio.clone();
        Cleanup::new(48000.0).process(&mut audio, 0.0, 0.0);
        assert_eq!(audio, original);
    }
}
