//! Relative level is a proxy for proximity, not an estimate in metres.
//! Use the raw mic level before compression, AGC in this app, or EQ.
use super::chain::DspParams;

fn rms(xs: &[f32]) -> f32 {
    (xs.iter().map(|x| x * x).sum::<f32>() / xs.len().max(1) as f32).sqrt()
}

/// Estimate the typical strong syllable from the mic test. Ignore isolated
/// peaks and reject short, stationary or nearly silent calibration attempts.
pub(crate) fn reference(samples: &[f32], rate: u32) -> Option<f32> {
    let mut levels: Vec<_> = samples
        .chunks_exact((rate as usize / 50).max(1))
        .map(rms)
        .filter(|x| x.is_finite())
        .collect();
    if levels.len() < 50 {
        return None;
    }
    levels.sort_unstable_by(f32::total_cmp);
    let low = levels[levels.len() / 10];
    let high = levels[levels.len() * 9 / 10];
    if high < 0.003 || high < low * 2.5 {
        return None;
    }
    Some(high.min(0.35))
}

pub(super) struct Focus {
    estimate: f32,
    envelope: f32,
    hold: u8,
    gain: f32,
}
impl Default for Focus {
    fn default() -> Self {
        Self {
            estimate: 0.018,
            envelope: 0.,
            hold: 24,
            gain: 1.,
        }
    }
}
impl Focus {
    pub(crate) fn current_reference(&self, params: &DspParams) -> f32 {
        if params.close_rms > 0. {
            params.close_rms
        } else {
            self.estimate
        }
    }

    // One call per 10 ms. Follow louder voiced frames much faster than
    // quieter ones. Do not let sustained distant speech or "O"-like hums lower the reference.
    pub fn process(
        &mut self,
        level: f32,
        voice: f32,
        params: &DspParams,
        output: &mut [f32],
    ) -> bool {
        if voice > 0.72 && level > self.estimate * 0.62 {
            let bounded = level.min(self.estimate * 2.).min(0.25);
            self.estimate += (bounded - self.estimate)
                * if bounded > self.estimate {
                    0.05
                } else {
                    0.0005
                };
        }
        let reference = self.current_reference(params);
        self.envelope = level.max(self.envelope * 0.76);
        // Focus sets the opening threshold relative to the close author's strong
        // syllables (~ -18 dB to -10 dB) so trailing word endings stay intact via
        // the 240 ms hold while distant room chatter & tonal hums stay suppressed.
        let strength = params.voice_focus;
        let threshold = reference * (0.06 + 0.16 * strength);
        let ratio = self.envelope / threshold.max(1e-6);
        if ratio >= 1.0 {
            self.hold = 24;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        let below = if self.hold > 0 {
            0.
        } else {
            ((1. - ratio) / 0.45).clamp(0., 1.)
        };
        let target = 10f32.powf(-2. * strength * below);
        let ramp = (target - self.gain) * if target > self.gain { 1. } else { 0.38 }
            / output.len().max(1) as f32;
        for x in output {
            self.gain += ramp;
            *x *= self.gain;
        }
        self.gain < 0.3 && !params.bypass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_rejects_constant_noise_and_ignores_transients() {
        let mut clip = vec![0.008; 48000];
        assert!(reference(&clip, 48000).is_none());
        clip[0..20000].fill(0.001);
        clip[30000..47999].fill(0.03);
        clip[47999] = 1.;
        assert!((reference(&clip, 48000).unwrap() - 0.03).abs() < 0.0001);
    }
    #[test]
    fn quiet_speech_is_attenuated_after_hold_and_close_voice_recovers() {
        let mut focus = Focus::default();
        let p = DspParams {
            close_rms: 0.04,
            voice_focus: 0.78,
            ..DspParams::default()
        };
        let mut frame = [1.; 480];
        focus.process(0.04, 0.99, &p, &mut frame);
        for _ in 0..10 {
            focus.process(0.004, 0.99, &p, &mut frame);
        }
        assert!(focus.gain > 0.99);
        for _ in 0..50 {
            focus.process(0.004, 0.99, &p, &mut frame);
        }
        assert!(focus.gain < 0.05);
        focus.process(0.04, 0.99, &p, &mut frame);
        assert!(focus.gain > 0.99);
    }

    #[test]
    fn distant_background_cannot_drag_reference_down() {
        let mut focus = Focus::default();
        let p = DspParams {
            voice_focus: 0.65,
            ..DspParams::default()
        };
        let mut frame = [1.; 480];
        // Establish close author at 0.08 RMS
        for _ in 0..40 {
            focus.process(0.08, 0.95, &p, &mut frame);
        }
        let peak_ref = focus.current_reference(&p);
        assert!(peak_ref > 0.05);
        // Distant background tonal noise at 0.009 RMS (~ -19 dB) even with high VAD
        for _ in 0..100 {
            focus.process(0.009, 0.95, &p, &mut frame);
        }
        assert!(
            (focus.current_reference(&p) - peak_ref).abs() < 1e-4,
            "distant noise must not lower author reference"
        );
        assert!(
            focus.gain < 0.30,
            "distant background must be attenuated: gain={}",
            focus.gain
        );
    }
}
