//! Stateful native-rate conversion around the 48 kHz enhancement frame size.
use rubato::{
    Fft, FixedSync, ResampleError, Resampler, ResamplerConstructionError, WindowFunction,
    audioadapter_buffers::direct::SequentialSlice,
};
use thiserror::Error;

pub(crate) const MODEL_RATE: usize = 48_000;
pub(crate) const MODEL_FRAME: usize = 480;

#[derive(Debug, Error)]
pub(crate) enum RateConverterError {
    #[error("sample rate must be greater than zero")]
    InvalidSampleRate,
    #[error("resampler construction failed: {0}")]
    Construction(#[from] ResamplerConstructionError),
    #[error("resampling failed: {0}")]
    Resample(#[from] ResampleError),
    #[error("resampler chunk mismatch: expected {expected}, got {actual}")]
    ChunkMismatch { expected: usize, actual: usize },
    #[error("DeepFilterNet inference failed: {0}")]
    Denoiser(String),
}

/// Converts one exact-duration native block to 48 kHz model frames and back.
///
/// The block duration is chosen so an integer number of 10 ms model frames
/// fits exactly. This keeps the streaming rate mathematically locked without
/// restarting the anti-alias filter at every callback boundary.
pub(crate) struct RateConverter {
    native_rate: usize,
    native_block: usize,
    model_block: usize,
    model_frames_per_block: usize,
    to_model: Option<Fft<f32>>,
    from_model: Option<Fft<f32>>,
}

impl RateConverter {
    pub fn new(sample_rate: u32) -> Result<Self, RateConverterError> {
        let native_rate =
            usize::try_from(sample_rate).map_err(|_| RateConverterError::InvalidSampleRate)?;
        if native_rate == 0 {
            return Err(RateConverterError::InvalidSampleRate);
        }

        let model_frames_per_block = 100 / gcd(native_rate, 100);
        let native_block = native_rate
            .checked_mul(model_frames_per_block)
            .and_then(|value| value.checked_div(100))
            .ok_or(RateConverterError::InvalidSampleRate)?;
        let model_block = model_frames_per_block * MODEL_FRAME;

        let (to_model, from_model) = if native_rate == MODEL_RATE {
            (None, None)
        } else {
            let to_model = Fft::<f32>::new_custom(
                native_rate,
                MODEL_RATE,
                native_block,
                1,
                1,
                WindowFunction::BlackmanHarris2,
                FixedSync::Both,
            )?;
            let from_model = Fft::<f32>::new_custom(
                MODEL_RATE,
                native_rate,
                model_block,
                1,
                1,
                WindowFunction::BlackmanHarris2,
                FixedSync::Both,
            )?;
            if to_model.input_frames_next() != native_block
                || to_model.output_frames_next() != model_block
            {
                return Err(RateConverterError::ChunkMismatch {
                    expected: native_block,
                    actual: to_model.input_frames_next(),
                });
            }
            if from_model.input_frames_next() != model_block
                || from_model.output_frames_next() != native_block
            {
                return Err(RateConverterError::ChunkMismatch {
                    expected: model_block,
                    actual: from_model.input_frames_next(),
                });
            }
            (Some(to_model), Some(from_model))
        };

        Ok(Self {
            native_rate,
            native_block,
            model_block,
            model_frames_per_block,
            to_model,
            from_model,
        })
    }

    pub fn native_block(&self) -> usize {
        self.native_block
    }

    pub fn model_block(&self) -> usize {
        self.model_block
    }

    pub fn model_frames_per_block(&self) -> usize {
        self.model_frames_per_block
    }

    /// Native samples by which the wet signal trails the dry input after both
    /// band-limited conversions and the neural model's own synthesis delay.
    pub fn wet_delay_native(&self, model_delay: usize) -> usize {
        let to_model_delay = self
            .to_model
            .as_ref()
            .map_or(0, |resampler| resampler.output_delay());
        let from_model_delay = self
            .from_model
            .as_ref()
            .map_or(0, |resampler| resampler.output_delay());
        let numerator =
            (to_model_delay + model_delay) * self.native_rate + from_model_delay * MODEL_RATE;
        div_round(numerator, MODEL_RATE)
    }

    pub fn convert_to_model_into(
        &mut self,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), RateConverterError> {
        if input.len() != self.native_block || output.len() != self.model_block {
            return Err(RateConverterError::ChunkMismatch {
                expected: self.native_block,
                actual: input.len(),
            });
        }
        if let Some(resampler) = self.to_model.as_mut() {
            let input_adapter = SequentialSlice::new(input, 1, input.len()).map_err(|_| {
                RateConverterError::ChunkMismatch {
                    expected: input.len(),
                    actual: 0,
                }
            })?;
            let output_len = output.len();
            let mut output_adapter =
                SequentialSlice::new_mut(output, 1, output_len).map_err(|_| {
                    RateConverterError::ChunkMismatch {
                        expected: output_len,
                        actual: 0,
                    }
                })?;
            let (input_frames, output_frames) =
                resampler.process_into_buffer(&input_adapter, &mut output_adapter, None)?;
            if input_frames != input.len() || output_frames != output.len() {
                return Err(RateConverterError::ChunkMismatch {
                    expected: output.len(),
                    actual: output_frames,
                });
            }
        } else {
            output.copy_from_slice(input);
        }
        Ok(())
    }

    pub fn convert_from_model_into(
        &mut self,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), RateConverterError> {
        if input.len() != self.model_block || output.len() != self.native_block {
            return Err(RateConverterError::ChunkMismatch {
                expected: self.model_block,
                actual: input.len(),
            });
        }
        if let Some(resampler) = self.from_model.as_mut() {
            let input_adapter = SequentialSlice::new(input, 1, input.len()).map_err(|_| {
                RateConverterError::ChunkMismatch {
                    expected: input.len(),
                    actual: 0,
                }
            })?;
            let output_len = output.len();
            let mut output_adapter =
                SequentialSlice::new_mut(output, 1, output_len).map_err(|_| {
                    RateConverterError::ChunkMismatch {
                        expected: output_len,
                        actual: 0,
                    }
                })?;
            let (input_frames, output_frames) =
                resampler.process_into_buffer(&input_adapter, &mut output_adapter, None)?;
            if input_frames != input.len() || output_frames != output.len() {
                return Err(RateConverterError::ChunkMismatch {
                    expected: output.len(),
                    actual: output_frames,
                });
            }
        } else {
            output.copy_from_slice(input);
        }
        Ok(())
    }
}

fn gcd(mut left: usize, mut right: usize) -> usize {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn div_round(numerator: usize, denominator: usize) -> usize {
    (numerator + denominator / 2) / denominator
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: usize, frequency: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|index| {
                (index as f32 * std::f32::consts::TAU * frequency / rate as f32).sin() * 0.25
            })
            .collect()
    }

    #[test]
    fn native_to_model_rejects_out_of_band_audio() {
        let mut converter = RateConverter::new(96_000).unwrap();
        let input = tone(96_000, 30_000.0, converter.native_block());
        let mut model = vec![0.0; converter.model_block()];
        let mut analysed = Vec::new();
        for _ in 0..8 {
            converter.convert_to_model_into(&input, &mut model).unwrap();
            analysed.extend_from_slice(&model);
        }

        let alias_hz = 18_000.0_f32;
        let mut correlation = 0.0_f32;
        let mut energy = 0.0_f32;
        for (index, sample) in analysed.iter().enumerate() {
            let phase = index as f32 * std::f32::consts::TAU * alias_hz / MODEL_RATE as f32;
            correlation += sample * phase.sin();
            energy += sample * sample;
        }
        let alias_amplitude = 2.0 * correlation.abs() / analysed.len() as f32;
        let signal_amplitude = (energy / analysed.len() as f32).sqrt();
        assert!(
            alias_amplitude < signal_amplitude * 0.02,
            "30 kHz input aliased to 18 kHz at {:.1}% amplitude",
            100.0 * alias_amplitude / signal_amplitude.max(1e-9)
        );
    }

    #[test]
    fn round_trip_tone_preserves_level_after_filter_settles() {
        let mut converter = RateConverter::new(96_000).unwrap();
        let mut model = vec![0.0; converter.model_block()];
        let mut round_trip = vec![0.0; converter.native_block()];
        let mut peak = 0.0_f32;
        for block in 0..20 {
            let native: Vec<f32> = (0..converter.native_block())
                .map(|i| {
                    let sample = block * converter.native_block() + i;
                    0.25 * (sample as f32 * std::f32::consts::TAU * 1000.0 / 96_000.0).sin()
                })
                .collect();
            converter
                .convert_to_model_into(&native, &mut model)
                .unwrap();
            converter
                .convert_from_model_into(&model, &mut round_trip)
                .unwrap();
            if block > 4 {
                peak = peak.max(round_trip.iter().fold(0.0_f32, |m, x| m.max(x.abs())));
            }
        }
        assert!(
            peak > 0.20 && peak < 0.30,
            "round-trip tone peak was {peak}"
        );
    }

    #[test]
    fn exact_blocks_cover_an_integer_number_of_model_frames() {
        for rate in [8_000, 16_000, 22_050, 44_100, 48_000, 96_000] {
            let converter = RateConverter::new(rate).unwrap();
            assert_eq!(
                converter.native_block() * MODEL_RATE,
                converter.model_block() * rate as usize
            );
            assert_eq!(
                converter.model_block(),
                converter.model_frames_per_block() * MODEL_FRAME
            );
        }
    }
}
