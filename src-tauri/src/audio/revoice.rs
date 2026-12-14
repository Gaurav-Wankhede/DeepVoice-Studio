//! Render the same live chain from a saved take. Preview is a memory cursor.
//! Only an explicit export writes a file, outside the recording directories.
use crate::dsp::{chain::DspParams, speech::Speech};
use std::{
    error::Error,
    io::{Cursor, Seek, Write},
    path::Path,
};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn render<W: Write + Seek>(
    path: &Path,
    params: DspParams,
    start: f64,
    preview: bool,
    dest: W,
) -> Result<()> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    if spec.channels != 1 || spec.bits_per_sample != 24 || !(8000..=384000).contains(&rate) {
        return Err("Select a mono 24-bit studio recording".into());
    }
    let first = (start.max(0.) * rate as f64) as u32;
    if first >= reader.duration() {
        return Err("Choose a point before the end of the take".into());
    }
    let offset = first.saturating_sub(rate);
    let available = reader.duration() - first;
    let mut left = if preview {
        available.min(30 * rate)
    } else {
        available
    } as usize;
    reader.seek(offset)?;
    let mut chain = Speech::new(rate, params.sanitized())?;
    let mut block = vec![0.; chain.output.len()];
    let mut skip = chain.latency() + (first - offset) as usize;
    let mut writer = hound::WavWriter::new(
        dest,
        hound::WavSpec {
            channels: if preview { spec.channels } else { 2 },
            bits_per_sample: if preview { 16 } else { 24 },
            ..spec
        },
    )?;
    let mut input = reader.samples::<i32>();
    while left > 0 {
        for x in &mut block {
            *x = input.next().transpose()?.unwrap_or(0) as f32 / 8388608.;
        }
        chain.process(&block, params.sanitized())?;
        let from = skip.min(block.len());
        skip -= from;
        let n = (block.len() - from).min(left);
        for &x in &chain.output[from..from + n] {
            let value = x.clamp(-1., 1.);
            if preview {
                writer.write_sample((value * 32767.).round() as i16)?;
            } else {
                let sample = (value * 8388607.).round() as i32;
                writer.write_sample(sample)?;
                writer.write_sample(sample)?;
            }
        }
        left -= n;
    }
    writer.finalize()?;
    Ok(())
}

pub fn preview(path: &Path, params: DspParams, start: f64) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    render(path, params, start, true, &mut bytes)?;
    Ok(bytes.into_inner())
}

pub fn export(root: &Path, path: &Path, params: DspParams) -> Result<String> {
    let folder = root.join("VoiceExports");
    std::fs::create_dir_all(&folder)?;
    if !folder.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err("Invalid export folder".into());
    }
    let name = format!(
        "{}_{:?}_{}.wav",
        path.file_stem().unwrap_or_default().to_string_lossy(),
        params.preset_id,
        chrono::Utc::now().format("%Y%m%d_%H%M%S_%3f")
    );
    let target = folder.join(name);
    let mut file = tempfile::NamedTempFile::new_in(&folder)?;
    render(
        path,
        params,
        0.,
        false,
        std::io::BufWriter::new(file.as_file_mut()),
    )?;
    file.persist_noclobber(&target)?;
    Ok(target.to_string_lossy().into_owned())
}

pub fn test_preview(samples: &[f32], rate: u32, params: DspParams) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let p = params.sanitized();
    let mut chain = Speech::new(rate, p).unwrap();
    let mut block = vec![0.; chain.output.len()];
    let mut offset = 0;
    let mut skip = chain.latency();
    let mut left = samples.len();
    while left > 0 {
        let n = block.len().min(samples.len() - offset);
        block[..n].copy_from_slice(&samples[offset..offset + n]);
        block[n..].fill(0.);
        offset += n;
        chain.process(&block, p).unwrap();
        let from = skip.min(block.len());
        skip -= from;
        let count = (block.len() - from).min(left);
        for &x in &chain.output[from..from + count] {
            writer.write_sample((x.clamp(-1., 1.) * 32767.) as i16)?;
        }
        left -= count;
    }
    writer.finalize()?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::chain::PresetId;
    #[test]
    fn mic_test_preserves_duration_and_reprocesses_original() {
        let clip: Vec<_> = (0..44101).map(|i| 0.05 * (i as f32 * 0.03).sin()).collect();
        let mut params = DspParams::from_preset(PresetId::Clarity);
        let wet = test_preview(&clip, 44100, params).unwrap();
        params.bypass = true;
        let dry = test_preview(&clip, 44100, params).unwrap();
        assert!(wet != dry);
        let mut wav = hound::WavReader::new(Cursor::new(dry)).unwrap();
        assert_eq!(wav.duration() as usize, clip.len());
        assert!(
            wav.samples::<i16>()
                .zip(clip)
                .all(|(sample, raw)| sample.unwrap() == (raw * 32767.) as i16)
        );
    }

    #[test]
    fn exported_voice_is_stereo_with_matching_left_and_right() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("mono.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44100,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&source, spec).unwrap();
        for i in 0..4410 {
            writer
                .write_sample(((i as f32 * 0.07).sin() * 2_000_000.) as i32)
                .unwrap();
        }
        writer.finalize().unwrap();
        let path = export(
            dir.path(),
            &source,
            DspParams::from_preset(PresetId::Clarity),
        )
        .unwrap();
        let mut rendered = hound::WavReader::open(path).unwrap();
        assert_eq!(rendered.spec().channels, 2);
        let samples: Vec<i32> = rendered.samples::<i32>().map(|x| x.unwrap()).collect();
        assert_eq!(samples.len(), 8820);
        assert!(
            samples
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| frame[0] == frame[1])
        );
    }

    #[test]
    fn production_preview_handles_voice_air_room_noise_and_mic_taps() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("mixed-input.wav");
        std::fs::write(
            &source,
            include_bytes!("testdata/voice_noise_edge_cases.wav"),
        )
        .unwrap();
        let input: Vec<f64> = hound::WavReader::open(&source)
            .unwrap()
            .samples::<i32>()
            .map(|x| x.unwrap() as f64 / 8_388_608.0)
            .collect();
        let rendered = preview(&source, DspParams::from_preset(PresetId::Clarity), 0.0).unwrap();
        let output: Vec<f64> = hound::WavReader::new(Cursor::new(rendered))
            .unwrap()
            .samples::<i16>()
            .map(|x| x.unwrap() as f64 / 32768.0)
            .collect();
        let rms = |samples: &[f64], start: f64, end: f64| {
            let a = (start * 44100.0) as usize;
            let b = (end * 44100.0) as usize;
            (samples[a..b].iter().map(|x| x * x).sum::<f64>() / (b - a) as f64).sqrt()
        };
        for (name, start, end) in [
            ("foreground", 0.3, 1.1),
            ("speech plus layered tap", 3.98, 4.06),
            ("background voice", 5.1, 5.8),
            ("air burst", 6.25, 7.15),
            ("room noise", 7.3, 7.9),
        ] {
            let before = rms(&input, start, end);
            let after = rms(&output, start, end);
            println!(
                "{name}: {:.1} dB",
                20.0 * (after / before.max(1e-12)).log10()
            );
            let change_db = 20.0 * (after / before.max(1e-12)).log10();
            match name {
                "foreground" => assert!(
                    (-6.0..=6.0).contains(&change_db),
                    "foreground level changed by {change_db:.1} dB"
                ),
                "background voice" => assert!(
                    change_db < -20.0,
                    "background voice was only reduced by {change_db:.1} dB"
                ),
                "air burst" | "room noise" => assert!(
                    change_db < -12.0,
                    "{name} was only reduced by {change_db:.1} dB"
                ),
                _ => {} // The tap overlaps loud speech; isolated impact is tested below.
            }
        }
    }

    #[test]
    fn production_preview_suppresses_close_mic_turbulent_air_blast() {
        let rate = 48_000u32;
        let mut seed = 98765u32;
        let mut lp = 0.0f32;
        let mut sub_lp = 0.0f32;
        // Simulate realistic close-mic blowing air: mix of 900 Hz LP turbulence + sub-150 Hz wind
        let air: Vec<f32> = (0..rate as usize)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let white = seed as i32 as f32 / i32::MAX as f32;
                lp += 0.11 * (white - lp);
                sub_lp += 0.02 * (white - sub_lp);
                (lp * 0.35 + sub_lp * 0.45).clamp(-0.9, 0.9)
            })
            .collect();
        let wav = test_preview(&air, rate, DspParams::from_preset(PresetId::CleanStudio)).unwrap();
        let out: Vec<f32> = hound::WavReader::new(Cursor::new(wav))
            .unwrap()
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();
        let in_rms = (air[2400..].iter().map(|x| x * x).sum::<f32>() / (air.len() - 2400) as f32).sqrt();
        let out_rms = (out[2400..].iter().map(|x| x * x).sum::<f32>() / (out.len() - 2400) as f32).sqrt();
        let drop_db = 20.0 * (out_rms / in_rms.max(1e-6)).log10();
        assert!(
            drop_db < -18.0,
            "close-mic turbulent air blast only dropped {drop_db:.1} dB (expected < -18 dB)"
        );
    }

    #[test]
    fn test_preview_retains_gentle_sentence_opener_before_loud_speech() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("edge_cases.wav");
        std::fs::write(&source, include_bytes!("testdata/voice_noise_edge_cases.wav")).unwrap();
        let reader = hound::WavReader::open(&source).unwrap();
        let rate = reader.spec().sample_rate;
        let real: Vec<f32> = reader
            .into_samples::<i32>()
            .map(|x| x.unwrap() as f32 / 8_388_608.0)
            .collect();
        let fg = &real[(0.3 * rate as f32) as usize..(1.1 * rate as f32) as usize];

        // 300 ms quiet floor -> 400 ms gentle real-human sentence opener (0.18x ~ -15 dB)
        // -> 800 ms full stressed real-human speech (1.0x)
        let mut samples = vec![0.0004f32; rate as usize * 3 / 10];
        let opener_len = rate as usize * 4 / 10;
        samples.extend(fg.iter().take(opener_len).map(|&s| s * 0.18));
        samples.extend_from_slice(fg);

        let mut params = DspParams::from_preset(PresetId::CleanStudio);
        params.close_rms = crate::dsp::focus::reference(&samples, rate).unwrap_or(0.0);
        let wav = test_preview(&samples, rate, params).unwrap();
        let out: Vec<f32> = hound::WavReader::new(Cursor::new(wav))
            .unwrap()
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();

        let opener_start = rate as usize * 30 / 100;
        let opener_end = rate as usize * 68 / 100;
        let rms_slice = |xs: &[f32]| (xs.iter().map(|x| x * x).sum::<f32>() / xs.len() as f32).sqrt();
        let raw_opener = rms_slice(&samples[opener_start..opener_end]);
        let proc_opener = rms_slice(&out[opener_start..opener_end]);
        let change_db = 20.0 * (proc_opener / raw_opener.max(1e-6)).log10();
        assert!(
            change_db > -6.0,
            "gentle opener ('I am') dropped by {change_db:.1} dB (expected > -6.0 dB)"
        );
    }

    #[test]
    fn production_chain_reduces_a_mic_impact_without_cutting_the_voice() {
        let rate = 48_000usize;
        let mut clean = vec![0.0f32; rate * 2];
        for (i, sample) in clean.iter_mut().enumerate() {
            *sample = 0.08 * (std::f32::consts::TAU * 180.0 * i as f32 / rate as f32).sin();
        }
        let mut struck = clean.clone();
        let start = rate * 9 / 10;
        for i in 0..rate / 100 {
            let envelope = (-(i as f32) / 110.0).exp();
            struck[start + i] +=
                0.85 * envelope * (std::f32::consts::TAU * 3_200.0 * i as f32 / rate as f32).sin();
        }
        let params = DspParams::from_preset(PresetId::Clarity);
        let clean = test_preview(&clean, rate as u32, params).unwrap();
        let struck = test_preview(&struck, rate as u32, params).unwrap();
        let decode = |wav: Vec<u8>| {
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|sample| sample.unwrap() as f32 / 32768.0)
                .collect::<Vec<_>>()
        };
        let clean = decode(clean);
        let struck = decode(struck);
        let begin = start + rate * 2 / 1000;
        let end = start + rate * 18 / 1000;
        let energy = |samples: &[f32]| {
            (samples[begin..end].iter().map(|x| x * x).sum::<f32>() / (end - begin) as f32).sqrt()
        };
        let baseline = energy(&clean);
        let residual = energy(
            &struck
                .iter()
                .zip(&clean)
                .map(|(with_impact, voice)| with_impact - voice)
                .collect::<Vec<_>>(),
        );
        let voice_retention = energy(&struck) / baseline.max(1e-6);
        println!("impact residual={residual:.3}, voice retention={voice_retention:.3}");
        assert!(
            residual < 0.35,
            "mic impact leaked: residual ratio {residual:.3}"
        );
        assert!(
            voice_retention > 0.65,
            "voice was cut with impact: {voice_retention:.3}"
        );
    }

    #[test]
    fn production_preview_suppresses_a_loud_low_frequency_air_blast() {
        let rate = 48_000usize;
        let mut seed = 0x4d59_5df4u32;
        let mut low_pass = 0.0f32;
        let mut airflow = Vec::with_capacity(rate * 2);
        for _ in 0..rate * 2 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = seed as i32 as f32 / i32::MAX as f32;
            low_pass += 0.055 * (white - low_pass);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let hiss = seed as i32 as f32 / i32::MAX as f32;
            airflow.push((0.72 * low_pass + 0.22 * hiss).clamp(-0.95, 0.95));
        }
        let mut unfiltered = DspParams::from_preset(PresetId::CleanStudio);
        unfiltered.ai_mix = 0.0;
        unfiltered.noise_reduction = 0.0;
        unfiltered.breath_suppression = 0.0;
        unfiltered.hpf_hz = 180.0;
        unfiltered.gate_enabled = false;
        unfiltered.earphone = 0.0;
        unfiltered.voice_focus = 0.0;
        let filtered = DspParams {
            breath_suppression: 0.96,
            ..unfiltered
        };
        let render = |params| {
            let wav = test_preview(&airflow, rate as u32, params).unwrap();
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.0)
                .collect::<Vec<_>>()
        };
        let baseline = render(unfiltered);
        let samples = render(filtered);
        let begin = rate / 2;
        let end = rate * 3 / 2;
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let input_rms = rms(&baseline[begin..end]);
        let output_rms = rms(&samples[begin..end]);
        let attenuation_db = 20.0 * (output_rms / input_rms).log10();
        println!("close airflow attenuation: {attenuation_db:.1} dB");
        assert!(
            attenuation_db < -18.0,
            "production preview only reduced close airflow by {attenuation_db:.1} dB"
        );
    }

    #[test]
    fn production_preview_suppresses_air_blast_from_onset_0ms() {
        let rate = 48_000usize;
        let mut signal = Vec::with_capacity(rate);
        // 0.0..0.5s: voiced speech
        for i in 0..rate / 2 {
            let t = i as f32 / rate as f32;
            signal.push(
                0.15 * ((t * std::f32::consts::TAU * 175.0).sin()
                    + 0.4 * (t * std::f32::consts::TAU * 520.0).sin()),
            );
        }
        // 0.5..1.0s: immediate blowing air blast at t = 0.5s (onset = 0 ms)
        let mut seed = 0x4d59_5df4u32;
        let mut low_pass = 0.0f32;
        for _ in 0..rate / 2 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = seed as i32 as f32 / i32::MAX as f32;
            low_pass += 0.055 * (white - low_pass);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let hiss = seed as i32 as f32 / i32::MAX as f32;
            signal.push((0.72 * low_pass + 0.22 * hiss).clamp(-0.95, 0.95));
        }

        let decode = |params: DspParams| {
            let wav = test_preview(&signal, rate as u32, params).unwrap();
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.0)
                .collect::<Vec<_>>()
        };
        let bypass = decode(DspParams {
            bypass: true,
            ..DspParams::from_preset(PresetId::CleanStudio)
        });
        for (label, params) in [
            ("clean_studio_ai98", DspParams::from_preset(PresetId::CleanStudio)),
            (
                "clean_studio_ai80",
                DspParams {
                    ai_mix: 0.80,
                    ..DspParams::from_preset(PresetId::CleanStudio)
                },
            ),
            (
                "airflow_cleanup_only",
                DspParams {
                    ai_mix: 0.0,
                    gate_enabled: false,
                    ..DspParams::from_preset(PresetId::CleanStudio)
                },
            ),
        ] {
            let processed = decode(params);
            let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();

            let onset_start = rate / 2;
            let onset_20ms = onset_start + rate * 20 / 1000;
            let onset_50ms = onset_start + rate * 50 / 1000;
            let atten_20ms_db = 20.0
                * (rms(&processed[onset_start..onset_20ms])
                    / rms(&bypass[onset_start..onset_20ms]).max(1e-9))
                .log10();
            let atten_50ms_db = 20.0
                * (rms(&processed[onset_start..onset_50ms])
                    / rms(&bypass[onset_start..onset_50ms]).max(1e-9))
                .log10();
            println!(
                "{label}: 0..20ms onset airflow attenuation={atten_20ms_db:.1} dB, 0..50ms={atten_50ms_db:.1} dB"
            );
            assert!(
                atten_20ms_db < -12.0,
                "{label}: 0..20ms blowing air leaked into recording: {atten_20ms_db:.1} dB (expected < -12.0 dB)"
            );
            assert!(
                atten_50ms_db < -15.0,
                "{label}: 0..50ms blowing air leaked into recording: {atten_50ms_db:.1} dB (expected < -15.0 dB)"
            );
        }
    }

    #[test]
    fn production_preview_suppresses_postfix_blown_air_after_words() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("edge_cases.wav");
        std::fs::write(&source, include_bytes!("testdata/voice_noise_edge_cases.wav")).unwrap();
        let reader = hound::WavReader::open(&source).unwrap();
        let rate = reader.spec().sample_rate as usize;
        let real: Vec<f32> = reader
            .into_samples::<i32>()
            .map(|x| x.unwrap() as f32 / 8_388_608.0)
            .collect();
        let speech_seg = &real[rate * 3 / 10..rate * 11 / 10];
        let speech_end = speech_seg.len();
        let mut signal = speech_seg.to_vec();

        // 0.60s realistic postfix blown-air exhale right after words (soft-to-medium breath rush).
        let mut seed = 0x71a2_9c3bu32;
        let mut lp_breath = 0.0f32;
        let mut bp_prev = 0.0f32;
        let air_len = rate * 60 / 100;
        for _ in 0..air_len {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = seed as i32 as f32 / i32::MAX as f32;
            lp_breath += 0.14 * (white - lp_breath);
            let mid_puff = lp_breath - bp_prev * 0.65;
            bp_prev = lp_breath;
            signal.push((0.09 * mid_puff + 0.025 * white).clamp(-0.9, 0.9));
        }

        let decode = |params: DspParams| {
            let wav = test_preview(&signal, rate as u32, params).unwrap();
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.0)
                .collect::<Vec<_>>()
        };
        let bypass = decode(DspParams {
            bypass: true,
            ..DspParams::from_preset(PresetId::CleanStudio)
        });
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();

        let air_check_start = speech_end + rate * 4 / 100; // after 40 ms final consonant allowance
        let air_check_end = speech_end + air_len - rate * 4 / 100;
        let mut results = Vec::new();
        for (label, preset) in [
            ("clean_studio", PresetId::CleanStudio),
            ("radio_studio", PresetId::RadioStudio),
            ("deep_voice", PresetId::DeepVoice),
        ] {
            let processed = decode(DspParams::from_preset(preset));
            let voice_retention = rms(&processed[rate / 10..speech_end - rate / 20])
                / rms(&bypass[rate / 10..speech_end - rate / 20]).max(1e-9);
            let postfix_early_db = 20.0
                * (rms(&processed[air_check_start..speech_end + air_len / 2])
                    / rms(&bypass[air_check_start..speech_end + air_len / 2]).max(1e-9))
                .log10();
            let postfix_late_db = 20.0
                * (rms(&processed[speech_end + air_len / 2..air_check_end])
                    / rms(&bypass[speech_end + air_len / 2..air_check_end]).max(1e-9))
                .log10();
            let postfix_atten_db = 20.0
                * (rms(&processed[air_check_start..air_check_end])
                    / rms(&bypass[air_check_start..air_check_end]).max(1e-9))
                .log10();
            println!("{label}: voice_retention={voice_retention:.3}, postfix_air_atten={postfix_atten_db:.1} dB (early={postfix_early_db:.1}, late={postfix_late_db:.1})");
            results.push((label, voice_retention, postfix_early_db, postfix_atten_db));
        }
        for (label, voice_retention, postfix_early_db, postfix_atten_db) in results {
            assert!(
                voice_retention > 0.45,
                "{label}: active speech hurt: retention={voice_retention:.3}"
            );
            assert!(
                postfix_early_db < -14.0,
                "{label}: early postfix blown air leaked after words: {postfix_early_db:.1} dB (expected < -14.0 dB)"
            );
            assert!(
                postfix_atten_db < -14.0,
                "{label}: postfix blown air leaked after words: {postfix_atten_db:.1} dB (expected < -14.0 dB)"
            );
        }
    }

    #[test]
    fn voice_profile_preview_has_measurable_tone_differences() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("tts-voice-noise.wav");
        std::fs::write(
            &source,
            include_bytes!("testdata/voice_noise_edge_cases.wav"),
        )
        .unwrap();
        let rate = 44100usize;
        let render = |preset_id| {
            let wav = preview(&source, DspParams::from_preset(preset_id), 0.0).unwrap();
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.0)
                .collect::<Vec<_>>()
        };
        let flat = render(PresetId::Flat);
        let begin = (0.3 * rate as f64) as usize;
        let end = (1.1 * rate as f64) as usize;
        let level = |x: &[f32]| {
            (x[begin..end].iter().map(|v| v * v).sum::<f32>() / (end - begin) as f32).sqrt()
        };
        let reference = level(&flat).max(1e-6);
        let mut rendered_profiles = Vec::new();
        for preset in [
            PresetId::DeepVoice,
            PresetId::BroadcastHigh,
            PresetId::BroadcastLow,
            PresetId::ClarityHigh,
            PresetId::ClarityLow,
            PresetId::CleanStudio,
            PresetId::LessNasal,
            PresetId::WalkieTalkie,
        ] {
            let rendered = render(preset);
            println!(
                "{preset:?}: speech RMS {:.1} dBFS",
                20.0 * level(&rendered).max(1e-9).log10()
            );
            let delta = rendered[begin..end]
                .iter()
                .zip(&flat[begin..end])
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt()
                / (rate as f32).sqrt()
                / reference;
            println!("{preset:?}: RMS delta from flat {delta:.3}");
            assert!(
                delta > 0.025,
                "{preset:?} is effectively indistinguishable from Flat"
            );
            rendered_profiles.push((preset, rendered));
        }
        for (high, low) in [
            (PresetId::BroadcastHigh, PresetId::BroadcastLow),
            (PresetId::ClarityHigh, PresetId::ClarityLow),
        ] {
            let a = &rendered_profiles
                .iter()
                .find(|(id, _)| *id == high)
                .unwrap()
                .1;
            let b = &rendered_profiles
                .iter()
                .find(|(id, _)| *id == low)
                .unwrap()
                .1;
            let delta = a[begin..end]
                .iter()
                .zip(&b[begin..end])
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f32>()
                .sqrt()
                / ((end - begin) as f32).sqrt()
                / reference;
            println!("{high:?} vs {low:?}: RMS delta {delta:.3}");
            assert!(delta > 0.05, "{high:?} and {low:?} curves are too similar");
        }
    }
    #[test]
    #[ignore = "provide a local studio WAV with speech in DEEPVOICE_RAW"]
    fn focus_on_quieter_copy_of_same_take() {
        let mut wav = hound::WavReader::open(std::env::var("DEEPVOICE_RAW").unwrap()).unwrap();
        let rate = wav.spec().sample_rate;
        let samples: Vec<f32> = wav
            .samples::<i32>()
            .map(|x| x.unwrap() as f32 / 8388608.)
            .collect();
        let reference = crate::dsp::focus::reference(&samples, rate).unwrap();
        println!("Reference {:.1} dBFS", 20. * reference.log10());
        for id in [
            PresetId::Clarity,
            PresetId::DeepVoice,
            PresetId::SoftNarration,
        ] {
            let db = |scale: f32, focus: f32| {
                let p = DspParams {
                    close_rms: reference,
                    voice_focus: focus,
                    ..DspParams::from_preset(id)
                };
                let mut chain = Speech::new(rate, p).unwrap();
                let mut energy = 0.;
                let mut block = vec![0.; chain.raw.len()];
                for xs in samples.chunks_exact(block.len()) {
                    for (v, x) in block.iter_mut().zip(xs) {
                        *v = x * scale;
                    }
                    chain.process(&block, p).unwrap();
                    energy += chain.output.iter().map(|x| x * x).sum::<f32>();
                }
                10. * (energy / samples.len() as f32).max(1e-18).log10()
            };
            let delta = |scale| db(scale, 0.78) - db(scale, 0.);
            let normal = delta(1.);
            let softer = delta(0.65);
            let distant = delta(0.18);
            println!(
                "{id:?} added change normal {normal:.2} dB, softer {softer:.2} dB, quiet copy {distant:.2} dB"
            );
            assert!(normal > -2. && softer > -3. && distant < -6.);
        }
    }

    #[test]
    #[ignore = "provide a local studio WAV with DEEPVOICE_RAW"]
    fn existing_raw_in_memory() {
        let file = std::path::PathBuf::from(std::env::var("DEEPVOICE_RAW").unwrap());
        let original = std::fs::read(&file).unwrap();
        let len = hound::WavReader::open(&file).unwrap().duration();
        let a = preview(&file, DspParams::from_preset(PresetId::Clarity), 0.).unwrap();
        let b = preview(&file, DspParams::from_preset(PresetId::DeepVoice), 0.).unwrap();
        assert!(a != b);
        let wav = hound::WavReader::new(Cursor::new(a)).unwrap();
        assert_eq!(wav.duration(), len.min(wav.spec().sample_rate * 30));
        assert_eq!(original, std::fs::read(&file).unwrap());
    }

    #[test]
    fn live_recording_and_revoice_export_are_equivalent() {
        for rate in [44_100_u32, 48_000] {
            let params = DspParams::from_preset(PresetId::CleanStudio);
            let mut speech = Speech::new(rate, params).unwrap();
            let block_len = speech.output.len();
            let total_blocks = 120usize;
            let total_samples = total_blocks * block_len;
            let input: Vec<f32> = (0..total_samples)
                .map(|i| {
                    let t = i as f32 / rate as f32;
                    let env = if (20..90).contains(&(i / block_len)) {
                        0.18
                    } else {
                        0.0
                    };
                    env * ((t * std::f32::consts::TAU * 185.0).sin()
                        + 0.4 * (t * std::f32::consts::TAU * 520.0).sin())
                })
                .collect();

            // Simulate exact live recording path in engine.rs (skip = speech.latency(), zero-pad drain).
            let mut skip = speech.latency();
            let mut pending = 0usize;
            let mut live_proc = Vec::with_capacity(total_samples);
            let mut live_raw = Vec::with_capacity(total_samples);
            for frame in input.chunks_exact(block_len) {
                speech.process(frame, params).unwrap();
                pending += block_len;
                let start = skip.min(block_len);
                skip -= start;
                let count = pending.min(block_len - start);
                live_proc.extend_from_slice(&speech.output[start..start + count]);
                live_raw.extend_from_slice(&speech.raw[start..start + count]);
                pending -= count;
            }
            let zero = vec![0.0_f32; block_len];
            while pending > 0 {
                speech.process(&zero, params).unwrap();
                let start = skip.min(block_len);
                skip -= start;
                let count = pending.min(block_len - start);
                live_proc.extend_from_slice(&speech.output[start..start + count]);
                live_raw.extend_from_slice(&speech.raw[start..start + count]);
                pending -= count;
            }
            assert_eq!(live_proc.len(), total_samples);
            assert_eq!(live_raw.len(), total_samples);

            let dir = tempfile::tempdir().unwrap();
            let raw_path = dir.path().join("take_raw.wav");
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 24,
                sample_format: hound::SampleFormat::Int,
            };
            {
                let mut writer = hound::WavWriter::create(&raw_path, spec).unwrap();
                for &s in &live_raw {
                    let q = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    writer.write_sample(q).unwrap();
                }
                writer.finalize().unwrap();
            }

            let exported_path = export(dir.path(), &raw_path, params).unwrap();
            let mut exp_reader = hound::WavReader::open(&exported_path).unwrap();
            assert_eq!(exp_reader.spec().channels, 2);
            let exp_mono: Vec<f32> = exp_reader
                .samples::<i32>()
                .step_by(2)
                .map(|s| s.unwrap() as f32 / 8_388_608.0)
                .collect();
            assert_eq!(exp_mono.len(), live_proc.len());

            let diff_rms = (live_proc
                .iter()
                .zip(&exp_mono)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f32>()
                / live_proc.len() as f32)
                .sqrt();
            let live_rms =
                (live_proc.iter().map(|a| a * a).sum::<f32>() / live_proc.len() as f32).sqrt();
            assert!(
                diff_rms < live_rms * 0.02,
                "rate={rate} Hz: live recording vs revoice::export diverged: diff_rms={diff_rms:.6}, live_rms={live_rms:.6}"
            );
        }
    }

    #[test]
    fn test_preview_retains_starting_word_at_cold_start_0ms() {
        let rate = 48_000_u32;
        let fixture = crate::dsp::speech::tests::real_speech_fixture_pub();
        let speech = crate::dsp::speech::tests::resample_fixture_pub(
            &fixture,
            fixture.len() * rate as usize / 8_000,
        );
        // Start immediately on an active spoken word at sample 0 (cold start).
        let start_idx = speech
            .as_chunks::<480>()
            .0
            .iter()
            .position(|c| (c.iter().map(|x| x * x).sum::<f32>() / 480.0).sqrt() >= 0.05)
            .unwrap()
            * 480;
        let clip: Vec<f32> = speech[start_idx..].iter().copied().take(48_000).collect();

        let decode = |params: DspParams| {
            let wav = test_preview(&clip, rate, params).unwrap();
            hound::WavReader::new(Cursor::new(wav))
                .unwrap()
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32_768.0)
                .collect::<Vec<_>>()
        };
        let bypass = decode(DspParams {
            bypass: true,
            ..DspParams::from_preset(PresetId::CleanStudio)
        });
        let mut p = DspParams::from_preset(PresetId::CleanStudio);
        p.close_rms = 0.12;
        let processed = decode(p);

        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let n50 = 48_000 * 50 / 1000;
        let n100 = 48_000 * 100 / 1000;
        let drop_50ms_db = 20.0 * (rms(&bypass[..n50]) / rms(&processed[..n50]).max(1e-9)).log10();
        let drop_100ms_db = 20.0 * (rms(&bypass[..n100]) / rms(&processed[..n100]).max(1e-9)).log10();
        println!("cold-start Test Mic drop: 0..50ms={drop_50ms_db:.1} dB, 0..100ms={drop_100ms_db:.1} dB");
        assert!(
            drop_50ms_db < 8.0,
            "cold-start 0..50ms starting word suppressed by {drop_50ms_db:.1} dB"
        );
        assert!(
            drop_100ms_db < 6.0,
            "cold-start 0..100ms starting word suppressed by {drop_100ms_db:.1} dB"
        );
    }
}
