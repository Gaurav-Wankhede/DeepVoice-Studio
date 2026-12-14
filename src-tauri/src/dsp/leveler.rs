/// Gated real-time broadcast Auto-Leveler (slow RMS AGC).
/// Smoothly brings quiet or off-axis speech toward commercial podcast loudness
/// (~ -18 dBFS active RMS / ~ -16 LUFS integrated) while ignoring room noise below -50 dBFS.
pub struct AutoLeveler {
    target_rms_db: f32,
    gate_floor_db: f32,
    max_boost_db: f32,
    max_cut_db: f32,
    att_coeff: f32,
    rel_coeff: f32,
    gain_db: f32,
    active: bool,
}

impl AutoLeveler {
    pub fn new(sample_rate: f32) -> Self {
        let fs = sample_rate.max(8_000.0);
        // Block-based smoothing coefficients (updated per sample for invariance)
        Self {
            target_rms_db: -18.5,
            gate_floor_db: -36.0,
            max_boost_db: 10.0,
            max_cut_db: -6.0,
            att_coeff: 1.0 - (-1.0 / (0.22 * fs)).exp(),
            rel_coeff: 1.0 - (-1.0 / (0.55 * fs)).exp(),
            gain_db: 0.0,
            active: true,
        }
    }

    pub fn set_target_db(&mut self, target_rms_db: Option<f32>) {
        if let Some(target) = target_rms_db {
            self.target_rms_db = target;
        }
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn reset(&mut self) {
        self.gain_db = 0.0;
        self.active = true;
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32], amount: f32) {
        let amt = amount.clamp(0.0, 1.0);
        if amt < 0.01 || samples.is_empty() {
            self.gain_db = 0.0;
            return;
        }

        let sum_sq: f32 = samples.iter().map(|&x| x * x).sum();
        let rms = (sum_sq / samples.len() as f32).sqrt();
        let rms_db = 20.0 * rms.max(1.0e-6).log10();

        // Only adjust gain during confirmed close speech; freeze/relax during silence or distant noise.
        let target_gain_db = if self.active && rms_db > self.gate_floor_db {
            (self.target_rms_db - rms_db).clamp(self.max_cut_db, self.max_boost_db) * amt
        } else {
            0.0
        };

        for x in samples.iter_mut() {
            let c = if target_gain_db < self.gain_db {
                self.att_coeff
            } else {
                self.rel_coeff
            };
            self.gain_db += c * (target_gain_db - self.gain_db);
            let gain = 10.0_f32.powf(self.gain_db * 0.05);
            *x *= gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leveler_boosts_quiet_speech_and_ignores_silence() {
        let mut leveler = AutoLeveler::new(48_000.0);
        // Very quiet speech (-34 dBFS ~ 0.02 RMS) -> should lift toward target
        let mut quiet = vec![0.02_f32; 48_000];
        for chunk in quiet.chunks_mut(480) {
            leveler.process_block(chunk, 1.0);
        }
        let out_rms = (quiet[36_000..].iter().map(|x| x * x).sum::<f32>() / 12_000.0).sqrt();
        assert!(
            out_rms > 0.04,
            "expected quiet voice to be lifted cleanly: out_rms={out_rms}"
        );

        // Near-silence (-66 dBFS ~ 0.0005) -> should not lift noise floor
        leveler.reset();
        let mut silence = vec![0.0005_f32; 9_600];
        for chunk in silence.chunks_mut(480) {
            leveler.process_block(chunk, 1.0);
        }
        let sil_rms = (silence[4_800..].iter().map(|x| x * x).sum::<f32>() / 4_800.0).sqrt();
        assert!(
            (sil_rms - 0.0005).abs() < 1e-4,
            "silence must not be boosted: sil_rms={sil_rms}"
        );
    }
}
