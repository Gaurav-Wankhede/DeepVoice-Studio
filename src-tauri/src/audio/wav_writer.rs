use std::path::Path;
use std::thread;
use std::time::Duration;

use super::engine::DiskFrame;

/// Previews are capped so a very long take cannot pin hundreds of megabytes
/// in RAM and push them through the webview IPC bridge.
const PREVIEW_MAX_SECONDS: u64 = 15 * 60;
/// Hard ceiling on the 16-bit preview buffer (~96 MB of PCM).
const PREVIEW_MAX_BYTES: u64 = 96 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
pub struct WriteStats {
    pub duration_sec: f64,
    pub peak_dbfs: f32,
}

/// Synchronous 24-bit PCM WAV writer executed strictly on `tokio::task::spawn_blocking`.
/// Drains the lock-free `rtrb::Consumer<DiskFrame>` until the DSP thread drops its `Producer`
/// and every buffered sample is flushed cleanly to disk.
pub fn write_recording_blocking(
    processed_path: &Path,
    raw_backup_path: Option<&Path>,
    sample_rate: u32,
    mut consumer: rtrb::Consumer<DiskFrame>,
) -> Result<WriteStats, String> {
    if sample_rate == 0 {
        return Err("Invalid sample rate: 0".to_string());
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };

    let mut proc_writer = hound::WavWriter::create(processed_path, spec)
        .map_err(|e| format!("Failed to create WAV file: {e}"))?;

    let mut raw_writer = match raw_backup_path {
        Some(p) => Some(
            hound::WavWriter::create(p, spec)
                .map_err(|e| format!("Failed to create raw backup WAV file: {e}"))?,
        ),
        None => None,
    };

    const SCALE_24BIT: f32 = 8_388_607.0;
    let mut sample_count: u64 = 0;
    let mut peak: f32 = 0.0;
    let mut write_error: Option<String> = None;

    'drain: loop {
        let available = consumer.slots();
        if available > 0 {
            let chunk = match consumer.read_chunk(available) {
                Ok(chunk) => chunk,
                Err(_) => {
                    // Should not happen with slots() > 0, but never busy-spin.
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
            };
            let (s1, s2) = chunk.as_slices();
            for frame in s1.iter().chain(s2.iter()) {
                let p = frame.processed.clamp(-1.0, 1.0);
                peak = peak.max(p.abs());
                let q_proc = (p * SCALE_24BIT).round() as i32;
                if let Err(e) = proc_writer.write_sample(q_proc) {
                    write_error = Some(format!("WAV write error: {e}"));
                    break 'drain;
                }

                if let Some(rw) = raw_writer.as_mut() {
                    let r = frame.raw.clamp(-1.0, 1.0);
                    let q_raw = (r * SCALE_24BIT).round() as i32;
                    if let Err(e) = rw.write_sample(q_raw) {
                        write_error = Some(format!("Raw WAV write error: {e}"));
                        break 'drain;
                    }
                }
                sample_count += 1;
            }
            chunk.commit_all();
            continue;
        }

        if consumer.is_abandoned() {
            break;
        }
        thread::sleep(Duration::from_millis(4));
    }

    // Always finalize: even a failed take must leave a *valid* WAV header
    // instead of an unfinalized, unplayable fragment.
    let proc_finalized = proc_writer
        .finalize()
        .map_err(|e| format!("WAV finalize error: {e}"));
    let raw_finalized = match raw_writer {
        Some(rw) => rw
            .finalize()
            .map_err(|e| format!("Raw WAV finalize error: {e}")),
        None => Ok(()),
    };

    if let Some(err) = write_error {
        return Err(err);
    }
    proc_finalized?;
    raw_finalized?;

    let duration_sec = sample_count as f64 / sample_rate as f64;
    let peak_dbfs = 20.0 * peak.max(1.0e-5).log10();

    Ok(WriteStats {
        duration_sec,
        peak_dbfs,
    })
}

/// Converts a WAV file on disk into an in-memory 16-bit PCM WAV buffer
/// for guaranteed playback compatibility across all native OS webviews (WebView2 / WebKit).
///
/// Handles both integer (8/16/24/32-bit) and IEEE-float sources, caps the
/// preview length and scales by the true full-scale value instead of shifting,
/// so 8-bit files are not rendered ~48 dB too quiet.
pub fn read_wav_as_16bit_preview(path: &Path) -> Result<Vec<u8>, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("Cannot open WAV: {e}"))?;
    let in_spec = reader.spec();
    if in_spec.channels == 0 || in_spec.sample_rate == 0 {
        return Err("Invalid WAV header (0 channels or sample rate)".to_string());
    }

    let out_spec = hound::WavSpec {
        channels: in_spec.channels,
        sample_rate: in_spec.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let max_frames = u64::from(in_spec.sample_rate) * PREVIEW_MAX_SECONDS;
    let max_samples = max_frames
        .saturating_mul(u64::from(in_spec.channels))
        .min(PREVIEW_MAX_BYTES / 2) as usize;

    let mut cursor = std::io::Cursor::new(Vec::<u8>::with_capacity(
        max_samples.saturating_mul(2) + 128,
    ));
    {
        let mut writer = hound::WavWriter::new(&mut cursor, out_spec).map_err(|e| e.to_string())?;
        let mut written = 0usize;

        match in_spec.sample_format {
            hound::SampleFormat::Int => {
                let bits = in_spec.bits_per_sample.clamp(1, 32);
                let full_scale = 2.0_f32.powi(i32::from(bits) - 1);
                for sample in reader.samples::<i32>().take(max_samples) {
                    let s = sample.map_err(|e| format!("WAV decode error: {e}"))?;
                    let normalized = (s as f32 / full_scale).clamp(-1.0, 1.0);
                    writer
                        .write_sample((normalized * f32::from(i16::MAX)).round() as i16)
                        .map_err(|e| format!("WAV encode error: {e}"))?;
                    written += 1;
                }
            }
            hound::SampleFormat::Float => {
                for sample in reader.samples::<f32>().take(max_samples) {
                    let s = sample.map_err(|e| format!("WAV decode error: {e}"))?;
                    let normalized = s.clamp(-1.0, 1.0);
                    writer
                        .write_sample((normalized * f32::from(i16::MAX)).round() as i16)
                        .map_err(|e| format!("WAV encode error: {e}"))?;
                    written += 1;
                }
            }
        }

        writer.finalize().map_err(|e| e.to_string())?;
        if written == max_samples {
            eprintln!(
                "[wav] preview truncated to {PREVIEW_MAX_SECONDS}s for {}",
                path.display()
            );
        }
    }
    Ok(cursor.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dvs-wav-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn writer_round_trips_24_bit_audio() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("take.wav");
        let (mut prod, cons) = rtrb::RingBuffer::<DiskFrame>::new(64);
        for i in 0..48 {
            prod.push(DiskFrame {
                processed: (i as f32 / 48.0) * 0.5,
                raw: 0.25,
            })
            .expect("push");
        }
        drop(prod);

        let stats = write_recording_blocking(&path, None, 48_000, cons).expect("write");
        assert_eq!(stats.duration_sec, 48.0 / 48_000.0);
        assert!(stats.peak_dbfs < 0.0 && stats.peak_dbfs > -20.0);

        let preview = read_wav_as_16bit_preview(&path).expect("preview");
        let mut reader = hound::WavReader::new(std::io::Cursor::new(preview)).expect("wav");
        assert_eq!(reader.spec().bits_per_sample, 16);
        let count = reader.samples::<i16>().count();
        assert_eq!(count, 48);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn float_source_is_supported() {
        let dir = temp_dir("float");
        let path = dir.join("float.wav");
        {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let mut w = hound::WavWriter::create(&path, spec).expect("create");
            for s in [0.0_f32, 0.5, -0.5, 1.0] {
                w.write_sample(s).expect("write");
            }
            w.finalize().expect("finalize");
        }
        let preview = read_wav_as_16bit_preview(&path).expect("preview");
        let mut reader = hound::WavReader::new(std::io::Cursor::new(preview)).expect("wav");
        let samples: Vec<i16> = reader.samples::<i16>().filter_map(Result::ok).collect();
        assert_eq!(samples.len(), 4);
        assert!(samples[3] >= 32_766, "full scale must stay full scale");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn zero_sample_rate_is_rejected() {
        let dir = temp_dir("zero");
        let path = dir.join("bad.wav");
        let (_prod, cons) = rtrb::RingBuffer::<DiskFrame>::new(8);
        assert!(write_recording_blocking(&path, None, 0, cons).is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
