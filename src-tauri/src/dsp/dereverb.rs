/// Time-domain dual-envelope late-reflection (room reverb tail) suppressor.
/// Compares a fast direct-sound envelope against a slow room-tail envelope and
/// gently attenuates decaying reflections without chopping active speech or word endings.
pub struct DeReverb {
    fast_att: f32,
    fast_rel: f32,
    slow_att: f32,
    slow_rel: f32,
    gain_att: f32,
    gain_rel: f32,
    fast_env: f32,
    slow_env: f32,
    gain: f32,
}

impl DeReverb {
    pub fn new(sample_rate: f32) -> Self {
        let fs = sample_rate.max(8_000.0);
        let coeff = |ms: f32| 1.0 - (-1.0 / ((ms * 0.001) * fs)).exp();
        Self {
            fast_att: coeff(3.0),
            fast_rel: coeff(14.0),
            slow_att: coeff(40.0),
            slow_rel: coeff(210.0),
            gain_att: coeff(10.0),
            gain_rel: coeff(35.0),
            fast_env: 0.0,
            slow_env: 0.0,
            gain: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.fast_env = 0.0;
        self.slow_env = 0.0;
        self.gain = 1.0;
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32], amount: f32) {
        let amt = amount.clamp(0.0, 1.0);
        if amt < 0.01 {
            self.gain = 1.0;
            return;
        }

        // Max tail attenuation ~ -7.5 dB (0.42 linear) at amount = 1.0
        let min_gain = 1.0 - 0.58 * amt;

        for x in samples.iter_mut() {
            let level = x.abs();
            let fc = if level > self.fast_env {
                self.fast_att
            } else {
                self.fast_rel
            };
            self.fast_env = fc * level + (1.0 - fc) * self.fast_env + 1.0e-20;

            let sc = if level > self.slow_env {
                self.slow_att
            } else {
                self.slow_rel
            };
            self.slow_env = sc * level + (1.0 - sc) * self.slow_env + 1.0e-20;

            // When direct energy drops well below the decaying room tail, gently duck the tail.
            let ratio = self.fast_env / self.slow_env.max(1.0e-5);
            let target = if self.slow_env > 1.0e-4 && ratio < 0.78 {
                let tail_depth = ((0.78 - ratio) / 0.50).clamp(0.0, 1.0);
                1.0 - (1.0 - min_gain) * tail_depth
            } else {
                1.0
            };

            let gc = if target < self.gain {
                self.gain_att
            } else {
                self.gain_rel
            };
            self.gain += gc * (target - self.gain);
            *x *= self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dereverb_zero_amount_is_transparent() {
        let mut dr = DeReverb::new(48_000.0);
        let original = vec![0.25_f32; 480];
        let mut buf = original.clone();
        dr.process_block(&mut buf, 0.0);
        assert_eq!(buf, original);
    }

    #[test]
    fn dereverb_attenuates_decaying_tail_after_impulse() {
        let mut dr = DeReverb::new(48_000.0);
        // 40 ms loud speech burst followed by 120 ms decaying room tail
        let mut dry = vec![0.4_f32; 1920];
        for i in 0..5760 {
            let decay = (-((i as f32) / 2400.0)).exp();
            dry.push(0.12 * decay * ((i as f32) * 0.15).sin());
        }
        let mut wet = dry.clone();
        dr.process_block(&mut wet, 0.8);

        let tail_dry_rms: f32 =
            (dry[2880..].iter().map(|x| x * x).sum::<f32>() / (dry.len() - 2880) as f32).sqrt();
        let tail_wet_rms: f32 =
            (wet[2880..].iter().map(|x| x * x).sum::<f32>() / (wet.len() - 2880) as f32).sqrt();
        assert!(
            tail_wet_rms < tail_dry_rms * 0.85,
            "expected tail reduction: dry={tail_dry_rms}, wet={tail_wet_rms}"
        );
    }
}
