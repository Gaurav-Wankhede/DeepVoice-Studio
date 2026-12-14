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
    let (tx, rx) = RingBuffer::new((rate as usize * 3 / 10).max(16_384));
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

#[inline(always)]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

// 4-point Catmull-Rom interpolation + smooth underrun crossfade + micro-ASRC drift lock
// so separate input/output hardware crystal clocks never click, buzz, or drop blocks.
struct Reader {
    rx: Consumer<f32>,
    prime: usize,
    base_step: f64,
    phase: f64,
    window: Option<[f32; 4]>,
    fade_gain: f32,
    fade_step: f32,
    underrun_hold: f32,
    underrun_decay: f32,
}

impl Reader {
    fn new(rx: Consumer<f32>, input: u32, output: u32) -> Self {
        let out_rate = output.max(1) as f32;
        Self {
            rx,
            prime: (input as usize / 35).clamp(4, 1536),
            base_step: f64::from(input) / f64::from(output.max(1)),
            phase: 0.0,
            window: None,
            fade_gain: 0.0,
            fade_step: 1.0 / (out_rate * 0.004).max(4.0),
            underrun_hold: 0.0,
            underrun_decay: (-1.0 / (0.003 * out_rate)).exp(),
        }
    }

    fn next(&mut self) -> f32 {
        if self.window.is_none() {
            if self.rx.slots() < self.prime {
                self.underrun_hold *= self.underrun_decay;
                if self.underrun_hold.abs() < 1.0e-5 {
                    self.underrun_hold = 0.0;
                }
                return self.underrun_hold;
            }
            if let (Ok(a), Ok(b), Ok(c)) = (self.rx.pop(), self.rx.pop(), self.rx.pop()) {
                let p0 = 2.0 * a - b;
                self.window = Some([p0, a, b, c]);
                self.phase = 0.0;
                self.fade_gain = 0.0;
            } else {
                return 0.0;
            }
        }
        let Some(mut w) = self.window else {
            return 0.0;
        };
        while self.phase >= 1.0 {
            let Ok(next) = self.rx.pop() else {
                self.window = None;
                self.fade_gain = 0.0;
                self.underrun_hold *= self.underrun_decay;
                return self.underrun_hold;
            };
            w = [w[1], w[2], w[3], next];
            self.phase -= 1.0;
        }
        self.window = Some(w);
        let raw = catmull_rom(w[0], w[1], w[2], w[3], self.phase as f32).clamp(-1.0, 1.0);
        self.fade_gain = (self.fade_gain + self.fade_step).min(1.0);
        let out = self.underrun_hold * (1.0 - self.fade_gain) + raw * self.fade_gain;
        self.underrun_hold = out;

        // Micro-ASRC (±0.15%, <2.6 cents): absorb separate crystal drift silently.
        let target = self.prime as f64;
        let ratio_err = (self.rx.slots() as f64 - target) / target;
        let nudge = if ratio_err.abs() > 0.25 {
            (ratio_err * 0.0015).clamp(-0.0015, 0.0015)
        } else {
            0.0
        };
        self.phase += self.base_step * (1.0 + nudge);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolates_smoothly_and_fades_without_clicks_on_underrun() {
        let (mut tx, rx) = RingBuffer::new(1024);
        let mut reader = Reader::new(rx, 8000, 16000);
        assert_eq!(reader.next(), 0.0);
        for i in 0..300 {
            let s = 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 8000.0).sin();
            tx.push(s).unwrap();
        }
        // Drain past prime and verify smooth step-to-step playback before & during underrun.
        let mut prev = reader.next();
        let mut max_step = 0.0_f32;
        for _ in 0..700 {
            let cur = reader.next();
            max_step = max_step.max((cur - prev).abs());
            prev = cur;
        }
        assert!(
            max_step < 0.12,
            "discontinuous click detected during underrun: max_step={max_step:.4}"
        );
        // After ~25 ms of starvation decay, output must reach near zero cleanly.
        for _ in 0..400 {
            let _ = reader.next();
        }
        assert!(reader.next().abs() < 1e-4);

        // Re-priming recovers smoothly back up to -0.5.
        for _ in 0..300 {
            tx.push(-0.5).unwrap();
        }
        let mut out = 0.0;
        for _ in 0..100 {
            out = reader.next();
        }
        assert!((out + 0.5).abs() < 1e-3, "failed to recover to -0.5: {out}");
    }

    #[test]
    fn asrc_drift_lock_prevents_overflow_on_faster_input_clock() {
        let (mut tx, rx) = RingBuffer::new(8192);
        let mut reader = Reader::new(rx, 48000, 48000);
        let target = reader.prime;
        // Pre-fill at 2x prime
        for i in 0..(target * 2) {
            tx.push((i as f32 * 0.01).sin() * 0.2).unwrap();
        }
        // Simulate +0.1% faster mic clock over ~10 seconds (480k samples in, 479.5k ticks out)
        for step in 0..480 {
            for j in 0..1001 {
                let s = ((step * 1001 + j) as f32 * 0.01).sin() * 0.2;
                assert!(tx.push(s).is_ok(), "ring overflowed at step {step}");
            }
            for _ in 0..1000 {
                let _ = reader.next();
            }
        }
        assert!(
            reader.rx.slots() <= target * 2 + 256,
            "ASRC drift lock failed to regulate fill: slots={} vs target={target}",
            reader.rx.slots()
        );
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
        let idx_at = |offset: isize| -> usize {
            let i = i0 as isize + offset;
            if self.loop_audio {
                i.rem_euclid(len as isize) as usize
            } else {
                i.clamp(0, len as isize - 1) as usize
            }
        };
        let p0 = self.samples[idx_at(-1)];
        let p1 = self.samples[i0];
        let p2 = self.samples[i1];
        let p3 = self.samples[idx_at(2)];
        let frac = (self.pos - self.pos.floor()) as f32;
        self.pos += self.step;
        if self.loop_audio && self.pos >= len as f64 {
            self.pos -= len as f64;
        }
        catmull_rom(p0, p1, p2, p3, frac).clamp(-1.0, 1.0)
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
