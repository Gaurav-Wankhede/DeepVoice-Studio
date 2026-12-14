use std::f32::consts::TAU;
use wide::f32x8;

/// Normalized second-order IIR biquad coefficients (Direct Form II Transposed).
#[derive(Debug, Clone, Copy)]
pub struct BiquadCoeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoeffs {
    pub const fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// 2nd-order Butterworth / RBJ High-Pass Filter (12 dB/oct).
    pub fn high_pass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let clamped_f = freq_hz.clamp(20.0, sample_rate * 0.45);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        let b0 = (1.0 + cos_w0) * 0.5 / a0;
        Self {
            b0,
            b1: -(1.0 + cos_w0) / a0,
            b2: b0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    pub fn low_pass(fs: f32, hz: f32, q: f32) -> Self {
        let mut c = Self::high_pass(fs, hz, q);
        c.b0 = (1. + c.a1 + c.a2) * 0.25;
        c.b1 = 2. * c.b0;
        c.b2 = c.b0;
        c
    }

    /// 2nd-order RBJ Notch Filter for surgical electrical hum removal.
    pub fn notch(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let clamped_f = freq_hz.clamp(20.0, sample_rate * 0.45);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.5));
        let a0 = 1.0 + alpha;
        Self {
            b0: 1.0 / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: 1.0 / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// 2nd-order RBJ Constant-Peak Bandpass Filter (0 dB peak at `freq_hz`).
    pub fn bandpass(sample_rate: f32, freq_hz: f32, q: f32) -> Self {
        let clamped_f = freq_hz.clamp(20.0, sample_rate * 0.45);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// RBJ Peaking Parametric EQ Filter.
    pub fn peaking(sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 {
            return Self::bypass();
        }
        let clamped_f = freq_hz.clamp(20.0, sample_rate * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// RBJ High-Shelf Filter (adds studio vocal air above cutoff).
    pub fn high_shelf(sample_rate: f32, freq_hz: f32, slope: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 {
            return Self::bypass();
        }
        let clamped_f = freq_hz.clamp(100.0, sample_rate * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0
            * 0.5
            * ((a + 1.0 / a) * (1.0 / slope.max(0.1) - 1.0) + 2.0)
                .max(0.0)
                .sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0,
            b2: (a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0,
            a2: ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }

    /// RBJ Low-Shelf Filter (Arctis Sound Manager Bass macro).
    pub fn low_shelf(sample_rate: f32, freq_hz: f32, slope: f32, gain_db: f32) -> Self {
        if gain_db.abs() < 0.01 {
            return Self::bypass();
        }
        let clamped_f = freq_hz.clamp(25.0, sample_rate * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = TAU * clamped_f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0
            * 0.5
            * ((a + 1.0 / a) * (1.0 / slope.max(0.1) - 1.0) + 2.0)
                .max(0.0)
                .sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0,
            b2: (a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (-2.0 * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0,
            a2: ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }

    /// Exact magnitude response |H(e^{j*w})| in dB at `freq_hz` for Sonar EQ plotting.
    pub fn magnitude_db(&self, sample_rate: f32, freq_hz: f32) -> f32 {
        let w = TAU * freq_hz.clamp(1.0, sample_rate * 0.49) / sample_rate;
        let (sin1, cos1) = w.sin_cos();
        let (sin2, cos2) = (2.0 * w).sin_cos();
        let num_re = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let num_im = -self.b1 * sin1 - self.b2 * sin2;
        let den_re = 1.0 + self.a1 * cos1 + self.a2 * cos2;
        let den_im = -self.a1 * sin1 - self.a2 * sin2;
        let num_sq = num_re * num_re + num_im * num_im;
        let den_sq = (den_re * den_re + den_im * den_im).max(1.0e-18);
        10.0 * (num_sq / den_sq).max(1.0e-12).log10()
    }
}

/// Reusable Direct-Form II Transposed biquad state (shared across DynamicEQ and SonarMacroEQ).
#[derive(Debug, Clone, Copy)]
pub struct BiquadState {
    z1: f32,
    z2: f32,
}

impl Default for BiquadState {
    fn default() -> Self {
        Self::new()
    }
}

impl BiquadState {
    pub const fn new() -> Self {
        Self { z1: 0.0, z2: 0.0 }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline(always)]
    pub fn tick(&mut self, x: f32, c: &BiquadCoeffs) -> f32 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2 + 1.0e-20;
        self.z2 = c.b2 * x - c.a2 * y + 1.0e-20;
        y
    }
}

/// Evaluates 8 cascaded serial EQ bands in parallel using 8-lane SIMD pipelining (`wide::f32x8`).
/// Exact serial math with only 7 samples of total pipeline latency (0.146 ms @ 48 kHz).
pub struct SimdParametricEq8 {
    b0: f32x8,
    b1: f32x8,
    b2: f32x8,
    a1: f32x8,
    a2: f32x8,
    s1: f32x8,
    s2: f32x8,
    pipe: [f32; 8],
}

impl SimdParametricEq8 {
    pub fn new(bands: [BiquadCoeffs; 8]) -> Self {
        Self {
            b0: f32x8::new(bands.map(|c| c.b0)),
            b1: f32x8::new(bands.map(|c| c.b1)),
            b2: f32x8::new(bands.map(|c| c.b2)),
            a1: f32x8::new(bands.map(|c| c.a1)),
            a2: f32x8::new(bands.map(|c| c.a2)),
            s1: f32x8::ZERO,
            s2: f32x8::ZERO,
            pipe: [0.0; 8],
        }
    }

    /// Updates coefficients smoothly without resetting delay state (click-free live tuning).
    pub fn update_bands(&mut self, bands: [BiquadCoeffs; 8]) {
        self.b0 = f32x8::new(bands.map(|c| c.b0));
        self.b1 = f32x8::new(bands.map(|c| c.b1));
        self.b2 = f32x8::new(bands.map(|c| c.b2));
        self.a1 = f32x8::new(bands.map(|c| c.a1));
        self.a2 = f32x8::new(bands.map(|c| c.a2));
    }

    /// Clears the 8 parallel integrator states and the sample pipeline.
    pub fn reset(&mut self) {
        self.s1 = f32x8::ZERO;
        self.s2 = f32x8::ZERO;
        self.pipe = [0.0; 8];
    }

    #[inline(always)]
    pub fn process_block(&mut self, samples: &mut [f32]) {
        // Denormals would otherwise stall the 8 cascaded IIR lanes on silence.
        const ANTI_DENORMAL: f32x8 = f32x8::new([1.0e-20; 8]);

        for sample in samples.iter_mut() {
            let x = f32x8::new([
                *sample,
                self.pipe[0],
                self.pipe[1],
                self.pipe[2],
                self.pipe[3],
                self.pipe[4],
                self.pipe[5],
                self.pipe[6],
            ]);

            let y = self.b0 * x + self.s1;
            self.s1 = self.b1 * x - self.a1 * y + self.s2 + ANTI_DENORMAL;
            self.s2 = self.b2 * x - self.a2 * y + ANTI_DENORMAL;

            self.pipe = y.to_array();
            *sample = self.pipe[7];
        }
    }
}
