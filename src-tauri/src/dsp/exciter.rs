use std::f32::consts::TAU;

/// Subtle Low-End Broadcast Warmth Exciter.
/// Isolates vocal chest frequencies below ~185 Hz using a one-pole low-pass filter,
/// drives them through soft `tanh` harmonic saturation, and blends back cleanly.
pub struct SubWarmthExciter {
    lp_alpha: f32,
    lp_state: f32,
}

impl SubWarmthExciter {
    pub fn new(sample_rate: f32, cutoff_hz: f32) -> Self {
        let rc = 1.0 / (TAU * cutoff_hz);
        let dt = 1.0 / sample_rate;
        let lp_alpha = dt / (rc + dt);
        Self {
            lp_alpha,
            lp_state: 0.0,
        }
    }

    /// Clears the low-pass memory (used after bypass and NaN recovery).
    pub fn reset(&mut self) {
        self.lp_state = 0.0;
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32], mix: f32) {
        let clamped_mix = mix.clamp(0.0, 0.25);
        if clamped_mix < 0.001 {
            return;
        }

        for x in samples.iter_mut() {
            // The DC term keeps the one-pole state out of the denormal range.
            self.lp_state += self.lp_alpha * (*x - self.lp_state) + 1.0e-20;
            // Soft odd-harmonic tube/transformer warmth on low vocal fundamental only
            let saturated = (self.lp_state * 2.6).tanh() * 0.45;
            *x += saturated * clamped_mix;
        }
    }
}
