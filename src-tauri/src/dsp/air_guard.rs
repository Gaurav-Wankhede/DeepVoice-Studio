use std::f32::consts::TAU;

use super::pitch::PitchRing;

/// Zero-copy close-mic airflow, wind turbulence, and distant steady tonal detector.
/// Borrows `&[f32]` raw pre-filter frames so `<200 Hz` wind & aperiodic breath blasts
/// are caught at 0 ms before downstream HPF/AI stages reshape the spectrum.
pub(super) struct AirGuard {
    sub_pole: f32,
    low_pole: f32,
    pitch: PitchRing,
    aperiodic_frames: u8,
    postfix_frames: u8,
    voiced_trail: u8,
    air_hold: u8,
    onset_guard: u8,
    steady_tonal_frames: u8,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AirFrameContext {
    pub rms: f32,
    pub previous_rms: f32,
    pub steady: bool,
    pub crossings: usize,
    pub voice: f32,
    pub focus_ref: f32,
    pub tonal_strength: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AirDecision {
    pub air_onset: bool,
    pub tonal_duck: f32,
}

impl AirGuard {
    pub fn new(sample_rate: f32, block_len: usize) -> Self {
        let block_f = block_len.max(1) as f32 * 100.0;
        Self {
            sub_pole: 1.0 - (-TAU * 180.0 / block_f).exp(),
            low_pole: 1.0 - (-TAU * 1000.0 / block_f).exp(),
            pitch: PitchRing::new(sample_rate),
            aperiodic_frames: 0,
            postfix_frames: 0,
            voiced_trail: 0,
            air_hold: 0,
            onset_guard: 0,
            steady_tonal_frames: 0,
        }
    }

    pub fn analyze(&mut self, dry: &[f32], ctx: AirFrameContext) -> AirDecision {
        let AirFrameContext {
            rms,
            previous_rms,
            steady,
            crossings,
            voice,
            focus_ref,
            tonal_strength,
        } = ctx;
        let mut sub_lp = 0.0_f32;
        let mut low_lp = 0.0_f32;
        let mut sub_sq = 0.0_f32;
        let mut low_sq = 0.0_f32;
        let mut tot_sq = 0.0_f32;

        for &s in dry {
            sub_lp += self.sub_pole * (s - sub_lp);
            low_lp += self.low_pole * (s - low_lp);
            sub_sq += sub_lp * sub_lp;
            low_sq += low_lp * low_lp;
            tot_sq += s * s;
            self.pitch.push_sample(low_lp);
        }

        if voice >= 0.50 {
            self.voiced_trail = 75;
        } else {
            self.voiced_trail = self.voiced_trail.saturating_sub(1);
        }

        // Detect postfix blown-air exhales right after words (> 20 ms unvoiced turbulence),
        // letting sharp 10 ms final consonants ('t'/'k'/'p') pass cleanly.
        let unvoiced_postfix_puff = self.voiced_trail > 0 && voice < 0.46;
        if !unvoiced_postfix_puff && rms > previous_rms.max(0.002) * 1.45 && sub_sq <= tot_sq * 0.72
        {
            self.onset_guard = 4;
            self.aperiodic_frames = 0;
            self.air_hold = 0;
        } else {
            self.onset_guard = self.onset_guard.saturating_sub(1);
        }

        let periodicity = if rms > 0.006 && low_sq > tot_sq * 0.35 {
            self.pitch.periodicity()
        } else {
            1.0
        };
        let pitch_settled = self.onset_guard == 0;
        let aperiodic_low =
            pitch_settled && rms > 0.008 && low_sq > tot_sq * 0.40 && periodicity < 0.42;
        if periodicity >= 0.48 && !unvoiced_postfix_puff {
            self.aperiodic_frames = 0;
            self.air_hold = 0;
        } else if aperiodic_low {
            self.aperiodic_frames = self.aperiodic_frames.saturating_add(1).min(12);
        } else {
            self.aperiodic_frames = self.aperiodic_frames.saturating_sub(1);
        }

        let postfix_turbulent = unvoiced_postfix_puff
            && rms > 0.0025
            && ((voice < 0.32 && (low_sq > tot_sq * 0.18 || crossings >= 20))
                || (crossings >= 24 && periodicity < 0.55));
        let sustained_breath =
            pitch_settled && voice < 0.25 && periodicity < 0.42 && crossings >= 24 && rms > 0.0035;
        if voice >= 0.50 {
            self.postfix_frames = 0;
        } else if postfix_turbulent || sustained_breath {
            self.postfix_frames = self.postfix_frames.saturating_add(1).min(12);
            // Keep postfix exhale latched as long as unvoiced blowing continues.
            self.voiced_trail = self.voiced_trail.max(10);
        } else {
            self.postfix_frames = self.postfix_frames.saturating_sub(1);
        }

        let breath_ready = (unvoiced_postfix_puff && self.postfix_frames >= 2)
            || (!unvoiced_postfix_puff && self.postfix_frames >= 2);
        let instant_air = tot_sq > 1e-6 * dry.len() as f32
            && ((sub_sq > tot_sq * 0.72 && periodicity < 0.48)
                || breath_ready
                || (pitch_settled
                    && ((sub_sq > tot_sq * 0.50 && periodicity < 0.48)
                        || (rms > 0.015
                            && low_sq > tot_sq * 0.52
                            && periodicity < 0.38
                            && crossings >= 12)
                        || (low_sq > tot_sq * 0.60 && voice < 0.50 && crossings >= 20)))
                || (low_sq > tot_sq * 0.15 && crossings >= 80));
        if instant_air || self.aperiodic_frames >= 2 {
            self.air_hold = 5;
        } else {
            self.air_hold = self.air_hold.saturating_sub(1);
        }

        // Only attenuate ultra-quiet sustained background drones (< -18 dB below close voice, >= 450 ms)
        // so normal -7..-18 dB unstressed voice syllables ("I am") are never touched.
        let distant_tonal =
            steady && crossings >= 2 && crossings * 3 <= dry.len() && rms < focus_ref * 0.12 && rms > 0.002;
        self.steady_tonal_frames = if rms > previous_rms * 2.0 {
            0
        } else if distant_tonal {
            self.steady_tonal_frames.saturating_add(1).min(65)
        } else {
            self.steady_tonal_frames.saturating_sub(3)
        };
        let tonal_duck =
            ((self.steady_tonal_frames as f32 - 45.0) / 20.0).clamp(0.0, 0.88) * tonal_strength;

        AirDecision {
            air_onset: self.air_hold > 0,
            tonal_duck,
        }
    }
}
