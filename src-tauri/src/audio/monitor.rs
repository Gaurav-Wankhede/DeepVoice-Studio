use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat};
use rtrb::{Consumer, Producer, RingBuffer};

pub type Failure = Box<dyn Fn(String) + Send + 'static>;

pub fn open(
    rate: u32,
    device_name: Option<&str>,
    failure: Failure,
) -> Result<(cpal::Stream, Producer<f32>, String), String> {
    open_with_gain(rate, device_name, 0.35, failure)
}

fn find_output_device(device_name: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    match device_name {
        Some(target) => host
            .output_devices()
            .map_err(|e| format!("Failed to enumerate audio output devices: {e}"))?
            .find(|d| d.to_string() == target)
            .ok_or_else(|| format!("Output device '{target}' not found")),
        None => host
            .default_output_device()
            .ok_or_else(|| "No audio output available".to_string()),
    }
}

pub fn open_with_gain(
    rate: u32,
    device_name: Option<&str>,
    gain: f32,
    failure: Failure,
) -> Result<(cpal::Stream, Producer<f32>, String), String> {
    let device = find_output_device(device_name)?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let (tx, rx) = RingBuffer::new((rate as usize / 10).max(4096));
    let reader = Reader::new(rx, rate, config.sample_rate);
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, reader, gain, failure),
        SampleFormat::I16 => build::<i16>(&device, config, reader, gain, failure),
        SampleFormat::U16 => build::<u16>(&device, config, reader, gain, failure),
        SampleFormat::I32 => build::<i32>(&device, config, reader, gain, failure),
        other => return Err(format!("Unsupported monitor output format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, tx, device.to_string()))
}

fn build<T: cpal::SizedSample + FromSample<f32> + Copy + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut reader: Reader,
    gain: f32,
    failure: Failure,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels).max(1);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(reader.next().clamp(-1.0, 1.0) * gain));
            }
        },
        move |err| failure(err.to_string()),
        None,
    )
}

// Linear interpolation is confined to the headphone feed. Re-prime after
// starvation so the callback never repeats a stale sample or waits for input.
struct Reader {
    rx: Consumer<f32>,
    prime: usize,
    step: f64,
    phase: f64,
    pair: Option<(f32, f32)>,
}

impl Reader {
    fn new(rx: Consumer<f32>, input: u32, output: u32) -> Self {
        Self {
            rx,
            prime: (input as usize / 80).max(2),
            step: f64::from(input) / f64::from(output.max(1)),
            phase: 0.0,
            pair: None,
        }
    }

    fn next(&mut self) -> f32 {
        if self.pair.is_none() {
            if self.rx.slots() < self.prime {
                return 0.0;
            }
            self.pair = self.rx.pop().ok().zip(self.rx.pop().ok());
            self.phase = 0.0;
        }
        let Some((mut a, mut b)) = self.pair else {
            return 0.0;
        };
        while self.phase >= 1.0 {
            let Ok(next) = self.rx.pop() else {
                self.pair = None;
                return 0.0;
            };
            a = b;
            b = next;
            self.phase -= 1.0;
        }
        self.pair = Some((a, b));
        let sample = a + (b - a) * self.phase as f32;
        self.phase += self.step;
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolates_and_restarts_after_underrun() {
        let (mut tx, rx) = RingBuffer::new(128);
        let mut reader = Reader::new(rx, 8000, 16000);
        assert_eq!(reader.next(), 0.0);
        for i in 0..100 {
            tx.push(i as f32).unwrap();
        }
        for i in 0..198 {
            assert_eq!(reader.next(), i as f32 * 0.5);
        }
        assert_eq!(reader.next(), 0.0);
        for _ in 0..100 {
            tx.push(-0.5).unwrap();
        }
        assert_eq!(reader.next(), -0.5);
    }
}

pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32), String> {
    let mut reader = hound::WavReader::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("Invalid WAV preview: {e}"))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels).max(1);
    let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .map(|s| s.unwrap_or(0.0))
            .collect(),
        (hound::SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32_768.0)
            .collect(),
        (hound::SampleFormat::Int, 24 | 32) => {
            let scale = if spec.bits_per_sample == 24 {
                8_388_608.0
            } else {
                2_147_483_648.0
            };
            reader
                .samples::<i32>()
                .map(|s| s.unwrap_or(0) as f32 / scale)
                .collect()
        }
        other => return Err(format!("Unsupported WAV preview format {other:?}")),
    };
    let mono = if channels == 1 {
        raw
    } else {
        raw.chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };
    Ok((mono, spec.sample_rate))
}

pub fn open_wav_playback(
    samples: Vec<f32>,
    rate: u32,
    device_name: Option<&str>,
    loop_audio: bool,
    start_sec: f64,
    failure: Failure,
) -> Result<cpal::Stream, String> {
    if samples.is_empty() || rate == 0 {
        return Err("Empty audio preview".to_string());
    }
    let device = find_output_device(device_name)?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let cursor = WavCursor::new(samples, rate, config.sample_rate, loop_audio, start_sec);
    let stream = match format {
        SampleFormat::F32 => build_wav::<f32>(&device, config, cursor, failure),
        SampleFormat::I16 => build_wav::<i16>(&device, config, cursor, failure),
        SampleFormat::U16 => build_wav::<u16>(&device, config, cursor, failure),
        SampleFormat::I32 => build_wav::<i32>(&device, config, cursor, failure),
        other => return Err(format!("Unsupported output format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

struct WavCursor {
    samples: Vec<f32>,
    step: f64,
    pos: f64,
    loop_audio: bool,
    preroll: usize,
}

impl WavCursor {
    fn new(
        samples: Vec<f32>,
        input_rate: u32,
        output_rate: u32,
        loop_audio: bool,
        start_sec: f64,
    ) -> Self {
        let len = samples.len().max(1);
        let start_idx = (start_sec.max(0.0) * f64::from(input_rate)) as usize;
        let pos = if loop_audio {
            (start_idx % len) as f64
        } else {
            start_idx.min(len) as f64
        };
        // Give CoreAudio / hardware DAC ~150 ms to wake up on cold stream start
        // so opening words are never clipped on initial Test Mic / Preview play.
        let preroll = if start_sec <= 0.01 {
            (output_rate as usize * 150) / 1000
        } else {
            0
        };
        Self {
            samples,
            step: f64::from(input_rate) / f64::from(output_rate.max(1)),
            pos,
            loop_audio,
            preroll,
        }
    }

    fn next(&mut self) -> f32 {
        if self.preroll > 0 {
            self.preroll -= 1;
            return 0.0;
        }
        let len = self.samples.len();
        if len == 0 {
            return 0.0;
        }
        let idx = self.pos as usize;
        if idx >= len {
            if self.loop_audio {
                self.pos %= len as f64;
            } else {
                return 0.0;
            }
        }
        let i0 = (self.pos as usize) % len;
        let i1 = if self.loop_audio {
            (i0 + 1) % len
        } else {
            (i0 + 1).min(len - 1)
        };
        let frac = (self.pos - self.pos.floor()) as f32;
        let s0 = self.samples[i0];
        let s1 = self.samples[i1];
        self.pos += self.step;
        if self.loop_audio && self.pos >= len as f64 {
            self.pos -= len as f64;
        }
        (s0 + (s1 - s0) * frac).clamp(-1.0, 1.0)
    }
}

fn build_wav<T: cpal::SizedSample + FromSample<f32> + Copy + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut cursor: WavCursor,
    failure: Failure,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels).max(1);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(cursor.next()));
            }
        },
        move |err| failure(err.to_string()),
        None,
    )
}

#[cfg(test)]
mod wav_tests {
    use super::*;

    #[test]
    fn decode_wav_and_cursor_loop_correctly() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::new(&mut bytes, spec).unwrap();
        w.write_sample(16_384i16).unwrap();
        w.write_sample(-16_384i16).unwrap();
        w.finalize().unwrap();
        let (samples, rate) = decode_wav(&bytes.into_inner()).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(samples.len(), 2);
        let mut looping = WavCursor::new(samples.clone(), 48_000, 48_000, true, 0.0);
        // Drain 150 ms cold-start DAC preroll
        for _ in 0..(48_000 * 150 / 1000) {
            assert_eq!(looping.next(), 0.0);
        }
        assert!((looping.next() - 0.5).abs() < 1e-3);
        assert!((looping.next() + 0.5).abs() < 1e-3);
        assert!((looping.next() - 0.5).abs() < 1e-3);

        let mut oneshot = WavCursor::new(samples, 48_000, 48_000, false, 0.0);
        for _ in 0..(48_000 * 150 / 1000) {
            assert_eq!(oneshot.next(), 0.0);
        }
        let _ = oneshot.next();
        let _ = oneshot.next();
        assert_eq!(oneshot.next(), 0.0);
    }
}
