use wide::f32x8;

/// 4 ms Lookahead Brickwall Limiter with SIMD final safety clamp (-1.0 dBFS ceiling).
/// Prevents harsh clipping on loud plosive "P"/"B" transients.
pub struct LookaheadLimiter {
    delay_buf: Vec<f32>,
    write_idx: usize,
    ceiling: f32,
    rel_coeff: f32,
    gain: f32,
}

impl LookaheadLimiter {
    pub fn new(sample_rate: f32, lookahead_ms: f32, ceiling_db: f32, release_ms: f32) -> Self {
        let delay_samples = ((lookahead_ms * 0.001) * sample_rate).round().max(1.0) as usize;
        let ceiling = 10.0_f32.powf(ceiling_db / 20.0);
        let rel_coeff = 1.0 - (-1.0 / ((release_ms.max(5.0) * 0.001) * sample_rate)).exp();
        Self {
            delay_buf: vec![0.0; delay_samples],
            write_idx: 0,
            ceiling,
            rel_coeff,
            gain: 1.0,
        }
    }

    /// Clears the lookahead delay line and gain recuperation state.
    pub fn reset(&mut self) {
        self.delay_buf.fill(0.0);
        self.write_idx = 0;
        self.gain = 1.0;
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32]) {
        let len = self.delay_buf.len();

        for x in samples.iter_mut() {
            let input = *x;
            let delayed = self.delay_buf[self.write_idx];
            self.delay_buf[self.write_idx] = input;
            self.write_idx = (self.write_idx + 1) % len;

            let peak = input.abs().max(delayed.abs());
            let desired_gain = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };

            if desired_gain < self.gain {
                // Instant attack across lookahead window
                self.gain = desired_gain;
            } else {
                self.gain = self.rel_coeff * desired_gain + (1.0 - self.rel_coeff) * self.gain;
            }

            *x = delayed * self.gain;
        }

        // Vectorized brickwall safety guard (wide::f32x8)
        let ceil_v = f32x8::splat(self.ceiling);
        let neg_ceil_v = f32x8::splat(-self.ceiling);
        let (chunks, tail) = samples.as_chunks_mut::<8>();
        for chunk in chunks {
            let v = f32x8::new(*chunk);
            *chunk = v.max(neg_ceil_v).min(ceil_v).to_array();
        }
        for s in tail {
            *s = s.clamp(-self.ceiling, self.ceiling);
        }
    }
}
