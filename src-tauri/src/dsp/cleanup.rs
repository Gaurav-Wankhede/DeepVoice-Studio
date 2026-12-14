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
    recover: f32,
    reduce: f32,
    airflow_reduce: f32,
    airflow_active: bool,
    analysis_history: Vec<f32>,
    analysis_cursor: usize,
    analysis_filled: usize,
    analysis_rate: f32,
    decimation_phase: usize,
}

impl Cleanup {
    pub fn new(rate: f32) -> Self {
        let pole = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate).exp();
        let analysis_rate = rate / 4.0;
        let history_len = (analysis_rate * 0.03).round().max(1.0) as usize;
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
            recover: pole(120.0),
            reduce: pole(12.0),
            airflow_reduce: pole(180.0),
            airflow_active: false,
            analysis_history: vec![0.0; history_len],
            analysis_cursor: 0,
            analysis_filled: 0,
            analysis_rate,
            decimation_phase: 0,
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
            self.decimation_phase += 1;
            if self.decimation_phase == 4 {
                self.analysis_history[self.analysis_cursor] = mid;
                self.analysis_cursor = (self.analysis_cursor + 1) % self.analysis_history.len();
                self.analysis_filled = (self.analysis_filled + 1).min(self.analysis_history.len());
                self.decimation_phase = 0;
            }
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
        let periodicity = self.pitch_periodicity();
        // Airflow tends to put disproportionate energy below 200 Hz without
        // stable pitch. This avoids the old unconditional bass cut on voiced
        // notes while retaining the fast transient/noise checks as fallbacks.
        let aperiodic_wind = low_to_mid_db > 4.0 && periodicity < 0.45;
        let turbulent_burst = low_mid > 0.70 && high < 0.28 && crossing_rate > 0.045;
        let airflow = total > 0.00003 && (aperiodic_wind || turbulent_burst);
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
        let airflow_confidence = (self.airflow_frames as f32 / 2.0).clamp(0.0, 1.0);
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
            // Breath cleanup is intentionally stronger than ambience cleanup.
            let breath_gain = (1.0 - breath * confidence).powi(2);
            self.target[i] = (1.0 - noise * mask) * breath_gain;
        }
    }

    fn pitch_periodicity(&self) -> f32 {
        let len = self.analysis_history.len();
        if self.analysis_filled < len || len < 8 {
            // Unknown periodicity is not evidence of wind; avoid attenuating
            // the onset of a low-pitched word before the analysis window fills.
            return 1.0;
        }
        let mean = self.analysis_history.iter().sum::<f32>() / len as f32;
        let min_lag = (self.analysis_rate / 300.0).floor().max(1.0) as usize;
        let max_lag = (self.analysis_rate / 70.0).ceil() as usize;
        let mut best = 0.0_f32;
        let mut best_lag = min_lag;
        for lag in min_lag..=max_lag.min(len.saturating_sub(2)) {
            let normalized = self.normalized_correlation(lag, mean);
            if normalized > best {
                best = normalized;
                best_lag = lag;
            }
        }
        // Low-pass turbulence can have high autocorrelation without a pitch.
        // Require a local periodic peak to stand out from both sides of its
        // candidate period; a monotonic correlation tail is not voiced pitch.
        let offset = (best_lag / 8).max(2);
        if best_lag <= min_lag + offset || best_lag + offset > max_lag {
            return 0.0;
        }
        let neighbors = (self.normalized_correlation(best_lag - offset, mean)
            + self.normalized_correlation(best_lag + offset, mean))
            * 0.5;
        let prominence = best - neighbors;
        if best > 0.45 && prominence > 0.08 {
            best.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn normalized_correlation(&self, lag: usize, mean: f32) -> f32 {
        let len = self.analysis_history.len();
        let (mut cross, mut left, mut right) = (0.0, 0.0, 0.0);
        for i in lag..len {
            let a = self.analysis_history[(self.analysis_cursor + i) % len] - mean;
            let b = self.analysis_history[(self.analysis_cursor + i - lag) % len] - mean;
            cross += a * b;
            left += a * a;
            right += b * b;
        }
        cross / (left * right).sqrt().max(1e-12)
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
