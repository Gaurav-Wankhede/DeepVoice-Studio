use std::f32::consts::TAU;

use super::biquad::BiquadCoeffs;

struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    const fn new() -> Self {
        Self { z1: 0.0, z2: 0.0 }
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline(always)]
    fn tick(&mut self, x: f32, c: &BiquadCoeffs) -> f32 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2 + 1.0e-20;
        self.z2 = c.b2 * x - c.a2 * y + 1.0e-20;
        y
    }
}

fn bandpass_coeffs(sample_rate: f32, freq_hz: f32, q: f32) -> BiquadCoeffs {
    let f = freq_hz.clamp(20.0, sample_rate * 0.45);
    let w0 = TAU * f / sample_rate;
    let alpha = w0.sin() / (2.0 * q.max(0.2));
    let a0 = 1.0 + alpha;
    BiquadCoeffs {
        b0: alpha / a0,
        b1: 0.0,
        b2: -alpha / a0,
        a1: (-2.0 * w0.cos()) / a0,
        a2: (1.0 - alpha) / a0,
    }
}

struct DynamicBand {
    sample_rate: f32,
    freq_hz: f32,
    q: f32,
    threshold_db: f32,
    max_cut_db: f32,
    det_coeffs: BiquadCoeffs,
    det_state: BiquadState,
    eq_coeffs: BiquadCoeffs,
    eq_state: BiquadState,
    att_coeff: f32,
    rel_coeff: f32,
    env: f32,
    current_gain_db: f32,
}

impl DynamicBand {
    fn new(
        sample_rate: f32,
        freq_hz: f32,
        q: f32,
        threshold_db: f32,
        max_cut_db: f32,
        attack_ms: f32,
        release_ms: f32,
    ) -> Self {
        let fs = sample_rate.max(8_000.0);
        Self {
            sample_rate: fs,
            freq_hz,
            q,
            threshold_db,
            max_cut_db,
            det_coeffs: bandpass_coeffs(fs, freq_hz, q),
            det_state: BiquadState::new(),
            eq_coeffs: BiquadCoeffs::bypass(),
            eq_state: BiquadState::new(),
            att_coeff: 1.0 - (-1.0 / ((attack_ms.max(1.0) * 0.001) * fs)).exp(),
            rel_coeff: 1.0 - (-1.0 / ((release_ms.max(10.0) * 0.001) * fs)).exp(),
            env: 0.0,
            current_gain_db: 0.0,
        }
    }

    fn reset(&mut self) {
        self.det_state.reset();
        self.eq_state.reset();
        self.eq_coeffs = BiquadCoeffs::bypass();
        self.env = 0.0;
        self.current_gain_db = 0.0;
    }

    fn process_block(&mut self, samples: &mut [f32], amount: f32) {
        if samples.is_empty() {
            return;
        }
        // Detect band energy across the block to choose target dynamic cut.
        for &x in samples.iter() {
            let bp = self.det_state.tick(x, &self.det_coeffs).abs();
            let c = if bp > self.env {
                self.att_coeff
            } else {
                self.rel_coeff
            };
            self.env = c * bp + (1.0 - c) * self.env + 1.0e-20;
        }
        let env_db = 20.0 * self.env.max(1.0e-6).log10();
        let over_db = (env_db - self.threshold_db).max(0.0);
        let target_cut = -((over_db * 0.55).min(self.max_cut_db)) * amount.clamp(0.0, 1.0);
        self.current_gain_db += 0.35 * (target_cut - self.current_gain_db);
        self.eq_coeffs =
            BiquadCoeffs::peaking(self.sample_rate, self.freq_hz, self.q, self.current_gain_db);

        for x in samples.iter_mut() {
            *x = self.eq_state.tick(*x, &self.eq_coeffs);
        }
    }
}

/// 2-Band Studio Dynamic EQ:
/// - 280 Hz (Q 1.4): tames proximity boom / room mud only when it flares up
/// - 1650 Hz (Q 1.8): tames nasal/upper-mid harshness dynamically
pub struct DynamicEq2Band {
    mud_band: DynamicBand,
    nasal_band: DynamicBand,
}

impl DynamicEq2Band {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            mud_band: DynamicBand::new(sample_rate, 280.0, 1.4, -24.0, 4.5, 10.0, 80.0),
            nasal_band: DynamicBand::new(sample_rate, 1650.0, 1.8, -25.0, 3.5, 8.0, 70.0),
        }
    }

    pub fn reset(&mut self) {
        self.mud_band.reset();
        self.nasal_band.reset();
    }

    pub fn process_block(&mut self, samples: &mut [f32], amount: f32) {
        let amt = amount.clamp(0.0, 1.0);
        if amt < 0.01 {
            return;
        }
        self.mud_band.process_block(samples, amt);
        self.nasal_band.process_block(samples, amt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn dynamic_eq_zero_amount_is_transparent() {
        let mut deq = DynamicEq2Band::new(48_000.0);
        let orig: Vec<f32> = (0..480)
            .map(|i| 0.3 * (TAU * 280.0 * i as f32 / 48_000.0).sin())
            .collect();
        let mut buf = orig.clone();
        deq.process_block(&mut buf, 0.0);
        assert_eq!(buf, orig);
    }

    #[test]
    fn dynamic_eq_tames_loud_280hz_mud_without_touching_quiet_280hz() {
        let mut deq = DynamicEq2Band::new(48_000.0);
        let rate = 48_000.0;
        let quiet_tone: Vec<f32> = (0..4800)
            .map(|i| 0.02 * (TAU * 280.0 * i as f32 / rate).sin())
            .collect();
        let mut quiet_out = quiet_tone.clone();
        for chunk in quiet_out.chunks_mut(480) {
            deq.process_block(chunk, 1.0);
        }
        let quiet_in_rms = (quiet_tone[2400..].iter().map(|x| x * x).sum::<f32>() / 2400.0).sqrt();
        let quiet_out_rms = (quiet_out[2400..].iter().map(|x| x * x).sum::<f32>() / 2400.0).sqrt();
        assert!(
            (quiet_out_rms - quiet_in_rms).abs() < quiet_in_rms * 0.05,
            "quiet tone should stay untouched: in={quiet_in_rms}, out={quiet_out_rms}"
        );

        deq.reset();
        let loud_tone: Vec<f32> = (0..4800)
            .map(|i| 0.45 * (TAU * 280.0 * i as f32 / rate).sin())
            .collect();
        let mut loud_out = loud_tone.clone();
        for chunk in loud_out.chunks_mut(480) {
            deq.process_block(chunk, 1.0);
        }
        let loud_in_rms = (loud_tone[2400..].iter().map(|x| x * x).sum::<f32>() / 2400.0).sqrt();
        let loud_out_rms = (loud_out[2400..].iter().map(|x| x * x).sum::<f32>() / 2400.0).sqrt();
        assert!(
            loud_out_rms < loud_in_rms * 0.78,
            "loud mud should be dynamically reduced: in={loud_in_rms}, out={loud_out_rms}"
        );
    }
}
