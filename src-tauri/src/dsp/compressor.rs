/// Soft-knee dynamic range compressor with exact quadratic knee smoothing
/// and asymmetric attack/release ballistics.
pub struct SoftKneeCompressor {
    sample_rate: f32,
    threshold_db: f32,
    ratio: f32,
    knee_db: f32,
    makeup_db: f32,
    att_coeff: f32,
    rel_coeff: f32,
    env: f32,
}

impl SoftKneeCompressor {
    pub fn new(
        sample_rate: f32,
        threshold_db: f32,
        ratio: f32,
        knee_db: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
    ) -> Self {
        let mut comp = Self {
            sample_rate,
            threshold_db,
            ratio,
            knee_db,
            makeup_db,
            att_coeff: 0.0,
            rel_coeff: 0.0,
            env: 0.0,
        };
        comp.configure(
            threshold_db,
            ratio,
            knee_db,
            attack_ms,
            release_ms,
            makeup_db,
        );
        comp
    }

    pub fn configure(
        &mut self,
        threshold_db: f32,
        ratio: f32,
        knee_db: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
    ) {
        self.threshold_db = threshold_db;
        self.ratio = ratio.max(1.0);
        self.knee_db = knee_db.max(0.01);
        self.makeup_db = makeup_db;
        self.att_coeff = 1.0 - (-1.0 / ((attack_ms.max(0.5) * 0.001) * self.sample_rate)).exp();
        self.rel_coeff = 1.0 - (-1.0 / ((release_ms.max(5.0) * 0.001) * self.sample_rate)).exp();
    }

    /// Clears recursive detector state (used after bypass and NaN recovery).
    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    /// Processes a single sample and returns `(processed_sample, gain_reduction_db)`.
    #[inline(always)]
    pub fn process_sample(&mut self, x: f32) -> (f32, f32) {
        let t = self.threshold_db;
        let r = self.ratio;
        let w = self.knee_db;
        let half_w = 0.5 * w;
        let inv_r_minus_1 = (1.0 / r) - 1.0;

        let level = x.abs();
        let coeff = if level > self.env {
            self.att_coeff
        } else {
            self.rel_coeff
        };
        // The DC term keeps the envelope out of the denormal range.
        self.env = coeff * level + (1.0 - coeff) * self.env + 1.0e-20;

        let x_db = 20.0 * self.env.max(1.0e-6).log10();
        let over = x_db - t;

        let y_db = if 2.0 * over < -w {
            x_db
        } else if 2.0 * over <= w {
            x_db + (inv_r_minus_1 * (over + half_w).powi(2)) / (2.0 * w)
        } else {
            t + over / r
        };

        let gr_db = y_db - x_db;
        let gain = 10.0_f32.powf((gr_db + self.makeup_db) * 0.05);
        (x * gain, gr_db)
    }

    /// Processes a block in-place and returns the maximum gain reduction applied (<= 0.0 dB).
    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32]) -> f32 {
        let mut max_gr_db = 0.0_f32;
        for x in samples.iter_mut() {
            let (out, gr_db) = self.process_sample(*x);
            max_gr_db = max_gr_db.min(gr_db);
            *x = out;
        }
        max_gr_db
    }
}
