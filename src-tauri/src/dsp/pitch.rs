/// Reusable decimated autocorrelation pitch-periodicity detector.
/// Distinguishes harmonic voiced speech (70–300 Hz) from aperiodic wind/breath turbulence.
pub(super) struct PitchRing {
    ring: Vec<f32>,
    cursor: usize,
    filled: usize,
    phase: usize,
    rate: f32,
}

impl PitchRing {
    pub fn new(sample_rate: f32) -> Self {
        let rate = (sample_rate / 4.0).max(2_000.0);
        let len = (rate * 0.03).round().max(16.0) as usize;
        Self {
            ring: vec![0.0; len],
            cursor: 0,
            filled: 0,
            phase: 0,
            rate,
        }
    }

    #[inline(always)]
    pub fn push_sample(&mut self, sample: f32) {
        self.phase += 1;
        if self.phase == 4 {
            self.ring[self.cursor] = sample;
            self.cursor = (self.cursor + 1) % self.ring.len();
            self.filled = (self.filled + 1).min(self.ring.len());
            self.phase = 0;
        }
    }

    pub fn periodicity(&self) -> f32 {
        let len = self.ring.len();
        if self.filled < len || len < 8 {
            return 1.0;
        }
        let mean = self.ring.iter().sum::<f32>() / len as f32;
        let min_lag = (self.rate / 300.0).floor().max(1.0) as usize;
        let max_lag = (self.rate / 70.0).ceil() as usize;
        let mut best = 0.0_f32;
        let mut best_lag = min_lag;
        for lag in min_lag..=max_lag.min(len.saturating_sub(2)) {
            let norm = self.normalized_correlation(lag, mean);
            if norm > best {
                best = norm;
                best_lag = lag;
            }
        }
        let offset = (best_lag / 8).max(2);
        if best_lag <= min_lag + offset || best_lag + offset > max_lag {
            return 0.0;
        }
        let neighbors = (self.normalized_correlation(best_lag - offset, mean)
            + self.normalized_correlation(best_lag + offset, mean))
            * 0.5;
        if best > 0.45 && (best - neighbors) > 0.08 {
            best.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn normalized_correlation(&self, lag: usize, mean: f32) -> f32 {
        let len = self.ring.len();
        let (mut cross, mut left, mut right) = (0.0_f32, 0.0_f32, 0.0_f32);
        for i in lag..len {
            let a = self.ring[(self.cursor + i) % len] - mean;
            let b = self.ring[(self.cursor + i - lag) % len] - mean;
            cross += a * b;
            left += a * a;
            right += b * b;
        }
        cross / (left * right).sqrt().max(1e-12)
    }
}
