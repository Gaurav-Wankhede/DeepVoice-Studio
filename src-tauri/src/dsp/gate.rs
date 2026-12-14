/// Hysteresis Noise Gate modeled on SteelSeries Sonar's vocal gate.
/// Uses dual thresholds (open / close), hold timer, and smooth floor attenuation
/// to avoid choppy word cutoffs or dead digital silence.
pub struct HysteresisGate {
    sample_rate: f32,
    speech_confidence: f32,
    open_thresh_lin: f32,
    close_thresh_lin: f32,
    floor_gain: f32,
    hold_samples: usize,
    att_coeff: f32,
    rel_coeff: f32,
    env: f32,
    gain: f32,
    is_open: bool,
    hold_counter: usize,
}

impl HysteresisGate {
    pub fn new(
        sample_rate: f32,
        open_db: f32,
        hysteresis_db: f32,
        hold_ms: f32,
        floor_db: f32,
    ) -> Self {
        let mut gate = Self {
            sample_rate,
            speech_confidence: 0.0,
            open_thresh_lin: 0.0,
            close_thresh_lin: 0.0,
            floor_gain: 0.01,
            hold_samples: 0,
            att_coeff: 0.0,
            rel_coeff: 0.0,
            env: 0.0,
            gain: 1.0,
            is_open: false,
            hold_counter: 0,
        };
        gate.configure(open_db, hysteresis_db, hold_ms, floor_db);
        gate.gain = gate.floor_gain;
        gate
    }

    pub fn configure(&mut self, open_db: f32, hysteresis_db: f32, hold_ms: f32, floor_db: f32) {
        self.open_thresh_lin = 10.0_f32.powf(open_db / 20.0);
        self.close_thresh_lin = 10.0_f32.powf((open_db - hysteresis_db.abs()) / 20.0);
        self.floor_gain = 10.0_f32.powf(floor_db / 20.0);
        self.hold_samples = ((hold_ms * 0.001) * self.sample_rate) as usize;
        // Fast opening to retain consonants, smooth 160 ms Audacity/Sonar decay into pauses
        self.att_coeff = 1.0 - (-1.0 / (0.0015 * self.sample_rate)).exp();
        self.rel_coeff = 1.0 - (-1.0 / (0.160 * self.sample_rate)).exp();
    }

    // A likely speech frame can open up to 6 dB below the chosen threshold.
    pub fn follow_voice(&mut self, probability: f32) {
        let delta = probability - self.speech_confidence;
        self.speech_confidence += delta * if delta > 0.0 { 0.65 } else { 0.08 };
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Clears recursive detector state (used after bypass and NaN recovery).
    pub fn reset(&mut self) {
        self.speech_confidence = 0.0;
        self.env = 0.0;
        self.gain = self.floor_gain;
        self.is_open = false;
        self.hold_counter = 0;
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32], enabled: bool) {
        // Silence stays bit-exact when the gate is disabled.
        if !enabled {
            self.is_open = true;
            self.gain = 1.0;
            return;
        }

        // Flush denormals: without the DC term, decaying envelopes/cascade
        // stalls (100x CPU) inside the real-time thread.
        const ANTI_DENORMAL: f32 = 1.0e-20;
        let env_att = 1.0 - (-1.0 / (0.002 * self.sample_rate)).exp();
        let env_rel = 1.0 - (-1.0 / (0.040 * self.sample_rate)).exp();

        let scale = 1.0 - 0.5 * self.speech_confidence;
        for x in samples.iter_mut() {
            let level = x.abs();
            let ec = if level > self.env { env_att } else { env_rel };
            self.env = ec * level + (1.0 - ec) * self.env + ANTI_DENORMAL;

            if self.env >= self.open_thresh_lin * scale {
                self.is_open = true;
                // Keep real speech open longer across natural pauses, close promptly on unvoiced noise.
                self.hold_counter = if self.speech_confidence >= 0.55 {
                    self.hold_samples.saturating_mul(2)
                } else {
                    self.hold_samples
                };
            } else if self.env < self.close_thresh_lin * scale {
                if self.hold_counter > 0 {
                    self.hold_counter -= 1;
                } else {
                    self.is_open = false;
                }
            }

            let target = if self.is_open { 1.0 } else { self.floor_gain };
            let gc = if target > self.gain {
                self.att_coeff
            } else {
                self.rel_coeff
            };
            self.gain = gc * target + (1.0 - gc) * self.gain + ANTI_DENORMAL;
            *x *= self.gain;
        }
    }
}
