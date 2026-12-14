use serde::{Deserialize, Serialize};

use super::biquad::{BiquadCoeffs, BiquadState};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EqCurvePoint {
    pub freq_hz: f32,
    pub gain_db: f32,
}

/// Arctis Sound Manager (ASM) 3-band macro tone stage:
/// Bass (105 Hz low shelf), Voice (2.4 kHz peaking), Treble (8.5 kHz high shelf).
pub struct SonarMacroEq {
    sample_rate: f32,
    coeffs: [BiquadCoeffs; 3],
    states: [BiquadState; 3],
    active: bool,
}

impl SonarMacroEq {
    pub fn new(sample_rate: f32, bass_db: f32, voice_db: f32, treble_db: f32) -> Self {
        let mut eq = Self {
            sample_rate: sample_rate.max(8_000.0),
            coeffs: [BiquadCoeffs::bypass(); 3],
            states: [BiquadState::new(); 3],
            active: false,
        };
        eq.configure(bass_db, voice_db, treble_db);
        eq
    }

    pub fn build_coeffs(sample_rate: f32, bass_db: f32, voice_db: f32, treble_db: f32) -> [BiquadCoeffs; 3] {
        [
            BiquadCoeffs::low_shelf(sample_rate, 105.0, 0.707, bass_db),
            BiquadCoeffs::peaking(sample_rate, 2_400.0, 1.0, voice_db),
            BiquadCoeffs::high_shelf(sample_rate, 8_500.0, 0.707, treble_db),
        ]
    }

    pub fn configure(&mut self, bass_db: f32, voice_db: f32, treble_db: f32) {
        self.coeffs = Self::build_coeffs(self.sample_rate, bass_db, voice_db, treble_db);
        self.active = bass_db.abs() >= 0.01 || voice_db.abs() >= 0.01 || treble_db.abs() >= 0.01;
    }

    pub fn coeffs(&self) -> &[BiquadCoeffs; 3] {
        &self.coeffs
    }

    pub fn reset(&mut self) {
        for s in &mut self.states {
            s.reset();
        }
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32]) {
        if !self.active {
            return;
        }
        for x in samples.iter_mut() {
            let mut v = *x;
            for (state, coeff) in self.states.iter_mut().zip(self.coeffs.iter()) {
                v = state.tick(v, coeff);
            }
            *x = v;
        }
    }
}

/// Evaluates combined log-frequency magnitude response (20 Hz .. 20 kHz) over cascaded biquads.
pub fn compute_eq_curve(sample_rate: f32, bands: &[BiquadCoeffs], points: usize) -> Vec<EqCurvePoint> {
    let n = points.max(8);
    let min_log = 20.0_f32.ln();
    let max_log = (sample_rate * 0.45).min(20_000.0).ln();
    (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            let freq_hz = (min_log + t * (max_log - min_log)).exp();
            let gain_db = bands
                .iter()
                .map(|c| c.magnitude_db(sample_rate, freq_hz))
                .sum::<f32>()
                .clamp(-24.0, 24.0);
            EqCurvePoint { freq_hz, gain_db }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_eq_zero_is_transparent_and_curve_reflects_boost() {
        let mut eq = SonarMacroEq::new(48_000.0, 0.0, 0.0, 0.0);
        let orig = vec![0.15_f32; 480];
        let mut buf = orig.clone();
        eq.process_block(&mut buf);
        assert_eq!(buf, orig);

        let boosted = SonarMacroEq::build_coeffs(48_000.0, 6.0, 4.0, -3.0);
        let curve = compute_eq_curve(48_000.0, &boosted, 32);
        assert_eq!(curve.len(), 32);
        let sub = curve.first().unwrap().gain_db;
        let air = curve.last().unwrap().gain_db;
        assert!(sub > 4.5, "expected bass boost near 20 Hz, got {sub}");
        assert!(air < -2.0, "expected treble cut near 20 kHz, got {air}");
    }
}
