//! Non-destructive speech editing. Only edit quiet boundaries of a saved WAV.
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[serde(alias = "decode")]
    Clarity,
    #[serde(alias = "blueprint")]
    DeepVoice,
}
impl Channel {
    fn target(self) -> f64 {
        match self {
            Self::Clarity => 150.,
            Self::DeepVoice => 130.,
        }
    }
    fn pause(self) -> usize {
        match self {
            Self::Clarity => 450,
            Self::DeepVoice => 700,
        }
    }
}

#[derive(Deserialize)]
pub struct Options {
    pub channel: Channel,
    pub markers: Vec<f64>,
    pub auto_cut: bool,
    pub pace: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub channel: Channel,
    pub target: f64,
    pub duration: f64,
    pub wpm: Option<f64>,
    pub cuts: usize,
    pub review: Vec<String>,
    pub path: String,
}
#[derive(Deserialize, Serialize, Debug)]
struct Offset {
    from: usize,
    to: usize,
}
#[derive(Deserialize, Serialize, Debug)]
struct Word {
    offsets: Offset,
    text: String,
}
impl Word {
    fn middle(&self) -> usize {
        (self.offsets.from + self.offsets.to) / 2
    }
}
#[derive(Deserialize)]
struct Transcript {
    transcription: Vec<Word>,
}

fn run(cmd: &mut Command) -> Result<()> {
    let result = cmd.output()?;
    if !result.status.success() {
        return Err(format!(
            "{} failed: {}",
            cmd.get_program().to_string_lossy(),
            String::from_utf8_lossy(&result.stderr)
                .chars()
                .take(240)
                .collect::<String>()
        )
        .into());
    }
    Ok(())
}
fn ffmpeg(source: &Path) -> Command {
    let mut cmd = Command::new("/opt/homebrew/bin/ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-i"]).arg(source);
    cmd
}

fn recognize(source: &Path, dir: &Path) -> Result<Vec<Word>> {
    let model = dirs::home_dir()
        .ok_or("No home directory")?
        .join(".cache/whisper-cpp/ggml-base.en.bin");
    if !model.is_file() {
        return Err("Local English speech model missing".into());
    }
    let wav = dir.join("speech.wav");
    ffmpeg_to_mono(source, &wav)?;
    run(Command::new("/opt/homebrew/bin/whisper-cli")
        .arg("-m")
        .arg(model)
        .arg("-f")
        .arg(wav)
        .args(["-np", "-ml", "1", "-sow", "-oj", "-of"])
        .arg(dir.join("words")))?;
    let mut t: Transcript = serde_json::from_slice(&fs::read(dir.join("words.json"))?)?;
    t.transcription.retain_mut(|w| {
        w.text = w
            .text
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '\'')
            .collect();
        w.text.chars().any(char::is_alphanumeric)
    });
    Ok(t.transcription)
}
fn ffmpeg_to_mono(source: &Path, dest: &Path) -> Result<()> {
    run(ffmpeg(source)
        .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
        .arg(dest))
}

pub fn live(samples: Vec<f32>, rate: u32) -> Result<f64> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("recent.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for &x in &samples {
        wav.write_sample((x * 32767.) as i16)?;
    }
    wav.finalize()?;
    let words = recognize(&path, dir.path())?;
    Ok(words.len() as f64 * 60. * rate as f64 / samples.len().max(1) as f64)
}

#[derive(Debug, Default)]
struct Phrase {
    start: usize,
    end: usize,
    words: Vec<String>,
    drop: bool,
    voiced_frames: usize,
    tonal_frames: usize,
    filler: bool,
}
#[derive(Debug, Serialize)]
struct Cut {
    from_ms: usize,
    to_ms: usize,
    reason: &'static str,
}

// Find phrases at the original sample rate. A lone click must not become a line.
fn phrases(path: &Path) -> Result<(Vec<Phrase>, usize)> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.bits_per_sample != 24 {
        return Err("Expected studio mono WAV".into());
    }
    let rate = spec.sample_rate as usize;
    let millis = reader.duration() as usize * 1000 / rate;
    let mut parts: Vec<Phrase> = Vec::new();
    let mut sum = 0.;
    let mut edge = 0.;
    let mut prev = 0.;
    let step = (rate / 100).max(1);
    for (i, s) in reader.samples::<i32>().enumerate() {
        let x = s? as f64 / 8388608.;
        sum += x * x;
        edge += (x - prev) * (x - prev);
        prev = x;
        if (i + 1) % step != 0 {
            continue;
        }
        let end = (i + 1) * 1000 / rate;
        if sum / step as f64 > 0.000025 {
            if let Some(last) = parts.last_mut()
                && end - last.end < 460
            {
                last.end = end;
            } else {
                parts.push(Phrase {
                    start: end.saturating_sub(10),
                    end,
                    ..Default::default()
                });
            }
            if let Some(p) = parts.last_mut() {
                p.voiced_frames += 1;
                // RMS frequency of a sustained low tone. Only remove isolated
                // untranscribed hum, never a word just because its pitch is low.
                let hz = (edge / sum).sqrt() * rate as f64 / std::f64::consts::TAU;
                if (65.0..255.0).contains(&hz) {
                    p.tonal_frames += 1;
                }
            }
        }
        sum = 0.;
        edge = 0.;
    }
    parts.retain(|p| p.end - p.start >= 120);
    Ok((parts, millis))
}

fn plan(
    parts: &mut [Phrase],
    words: &[Word],
    options: &Options,
    review: &mut Vec<String>,
) -> Vec<Cut> {
    // Timestamp estimates select candidates only. Actual cuts use the quiet gaps.
    for w in words {
        let i = parts
            .windows(2)
            .position(|p| w.middle() < (p[0].end + p[1].start) / 2)
            .unwrap_or(parts.len().saturating_sub(1));
        if let Some(p) = parts.get_mut(i) {
            p.words.push(w.text.clone());
        }
    }
    for &seconds in &options.markers {
        let ms = (seconds * 1000.) as usize;
        if let Some(i) = parts.windows(2).position(|p| {
            p[0].end - p[0].start <= 15000
                && ms.saturating_add(120) >= p[0].end
                && ms <= p[1].start
                && p[1].start - p[0].end >= 460
        }) {
            parts[i].drop = true;
        } else {
            review.push(format!("No clean restart at {seconds:.1}s. Kept audio."));
        }
    }
    for i in 1..parts.len() {
        let (before, after) = parts.split_at_mut(i);
        let a = &mut before[i - 1];
        let b = &after[0];
        if a.drop || !options.auto_cut || b.start - a.end > 5000 {
            continue;
        }
        let shared = a
            .words
            .iter()
            .zip(&b.words)
            .take_while(|(x, y)| x == y)
            .count();
        // Only a complete repeated prefix, not two sentences sharing an opener.
        if shared >= 4
            && shared == a.words.len()
            && b.words.len() > shared
            && a.end - a.start < 12000
        {
            a.drop = true;
        } else if shared >= 2 {
            review.push(format!(
                "Possible restart at {:.1}s. Kept audio.",
                a.start as f64 / 1000.
            ));
        }
    }
    if options.auto_cut && parts.len() > 1 {
        for p in parts.iter_mut() {
            let dur = p.end - p.start;
            let filler = !p.words.is_empty()
                && p.words.len() <= 2
                && p.words.iter().all(|w| {
                    matches!(
                        w.as_str(),
                        "uh" | "umm" | "um" | "uhh" | "erm" | "hm" | "hmm" | "hmmm" | "mmm" | "mm"
                    ) || (w.contains('m')
                        && w.chars().all(|c| matches!(c, 'h' | 'm' | 'r'))
                        && w.len() >= 3)
                });
            let hum = p.words.is_empty()
                && p.voiced_frames > 25
                && p.tonal_frames * 10 >= p.voiced_frames * 9;
            if !p.drop && dur <= 1600 && (filler || hum) {
                p.filler = true;
                p.drop = true;
            }
        }
        if parts.iter().all(|p| p.drop) {
            review.push("Uncertain speech. Kept the complete take.".into());
            for p in parts.iter_mut() {
                p.drop = false;
            }
        }
    }
    let mut cuts = Vec::new();
    let mut last: Option<usize> = None;
    for (i, p) in parts.iter().enumerate().filter(|(_, p)| !p.drop) {
        let dropped = last.map_or(i > 0, |j| i > j + 1);
        let prev = last.map_or(0, |j| parts[j].end);
        let gap = p.start - prev;
        if dropped {
            // Leave room tone on both sides without retaining the rejected phrase.
            let first = &parts[last.map_or(0, |j| j + 1)];
            let front = if last.is_none() {
                0
            } else {
                (first.start - prev)
                    .saturating_sub(100)
                    .min(options.channel.pause() / 2)
            };
            let back = (p.start - parts[i - 1].end)
                .saturating_sub(100)
                .min(options.channel.pause() - front);
            cuts.push(Cut {
                from_ms: prev + front,
                to_ms: p.start - back,
                reason: if first.filler { "filler" } else { "retake" },
            });
        } else if options.pace
            && last.is_some()
            && gap > options.channel.pause() + 300
            && gap < 2500
        {
            let keep = options.channel.pause() / 2;
            cuts.push(Cut {
                from_ms: prev + keep,
                to_ms: p.start - keep,
                reason: "pause",
            });
        }
        last = Some(i);
    }
    if let Some(j) = last
        && j + 1 < parts.len()
    {
        cuts.push(Cut {
            from_ms: parts[j].end + 150,
            to_ms: parts.last().unwrap().end + 50,
            reason: "filler",
        });
    }
    cuts
}

fn splice(source: &Path, target: &Path, cuts: &[Cut]) -> Result<()> {
    let mut reader = hound::WavReader::open(source)?;
    let spec = reader.spec();
    let mut writer = hound::WavWriter::create(target, spec)?;
    let rate = spec.sample_rate as usize;
    let fade = (rate / 100).max(1);
    let mut remaining = cuts.iter().peekable();
    let mut resume = None;
    for (i, s) in reader.samples::<i32>().enumerate() {
        let x = s?;
        if let Some(c) = remaining.peek()
            && i >= c.to_ms * rate / 1000
        {
            resume = Some(c.to_ms * rate / 1000);
            remaining.next();
        }
        let mut gain = resume.map_or(1., |at| ((i - at) as f32 / fade as f32).min(1.));
        if let Some(c) = remaining.peek() {
            let start = c.from_ms * rate / 1000;
            if i >= start {
                continue;
            }
            gain = gain.min((start - i) as f32 / fade as f32);
        }
        writer.write_sample((x as f32 * gain) as i32)?;
    }
    writer.finalize()?;
    Ok(())
}

pub fn paths(studio: &Path) -> (PathBuf, PathBuf) {
    let stem = studio.file_stem().unwrap_or_default().to_string_lossy();
    (
        studio.with_file_name(format!("{stem}_mastered.wav")),
        studio.with_file_name(format!("{stem}_analysis.json")),
    )
}

pub fn master(source: &Path, id: String, options: Options) -> Result<Summary> {
    let (out, analysis) = paths(source);
    if out.exists() || analysis.exists() {
        return Err("Master filename already in use".into());
    }
    let dir = tempfile::tempdir_in(source.parent().ok_or("No take folder")?)?;
    let (mut parts, duration) = phrases(source)?;
    if parts.is_empty() {
        return Err("No clear voice detected. Studio WAV retained.".into());
    }
    let mut review = Vec::new();
    let words = match recognize(source, dir.path()) {
        Ok(words) if !words.is_empty() => words,
        _ => {
            review.push(
                "Speech recognition unavailable. Check marked edits. Tempo unchanged.".into(),
            );
            Vec::new()
        }
    };
    let mut cuts = plan(&mut parts, &words, &options, &mut review);
    for cut in &mut cuts {
        cut.to_ms = cut.to_ms.min(duration);
    }
    let edits = cuts.iter().filter(|c| c.reason != "pause").count();
    let count = parts
        .iter()
        .filter(|p| !p.drop)
        .map(|p| p.words.len())
        .sum::<usize>();
    let seconds =
        (duration - cuts.iter().map(|c| c.to_ms - c.from_ms).sum::<usize>()) as f64 / 1000.;
    let target = options.channel.target();
    let ratio = count as f64 * 60. / seconds / target;
    let mut tempo = 1.;
    if options.pace {
        if count >= 8 && seconds >= 3. && (0.45..=2.).contains(&ratio) {
            tempo = (1. / ratio).clamp(0.90, 1.10);
            if (tempo - 1.).abs() < 0.025 {
                tempo = 1.;
            }
        } else {
            review.push("Too few reliable words to adjust tempo.".into());
        }
    }
    let edited = dir.path().join("edited.wav");
    splice(source, &edited, &cuts)?;
    let final_path = dir.path().join("master.wav");
    if tempo != 1. {
        run(ffmpeg(&edited)
            .args(["-af", &format!("atempo={tempo:.6}"), "-c:a", "pcm_s24le"])
            .arg(&final_path))?;
    } else {
        fs::rename(edited, &final_path)?;
    }
    let reader = hound::WavReader::open(&final_path)?;
    let duration = reader.duration() as f64 / reader.spec().sample_rate as f64;
    if duration <= 0. {
        return Err("Empty master".into());
    }
    let wpm = (count > 0).then_some(count as f64 * 60. / duration);
    if options.pace && wpm.is_some_and(|rate| (rate - target).abs() > 10.) {
        review.push("Outside target pace. Limited tempo change to 10%.".into());
    }
    let summary = Summary {
        id,
        channel: options.channel,
        target,
        duration,
        wpm,
        cuts: edits,
        review,
        path: out.to_string_lossy().into_owned(),
    };
    let report = dir.path().join("analysis.json");
    fs::write(
        &report,
        serde_json::to_vec_pretty(
            &serde_json::json!({"summary":summary,"tempo":tempo,"edits":cuts,"original_words":words,"markers_seconds":options.markers}),
        )?,
    )?;
    publish(&final_path, &out)?;
    if let Err(e) = publish(&report, &analysis) {
        let _ = fs::remove_file(&out);
        return Err(e.into());
    }
    Ok(summary)
}

pub fn saved(path: &str, id: &str) -> Option<Summary> {
    #[derive(Deserialize)]
    struct Report {
        summary: Summary,
    }
    let (out, report) = paths(Path::new(path));
    if !out.is_file() {
        return None;
    }
    let mut info =
        serde_json::from_reader::<_, Report>(std::io::BufReader::new(fs::File::open(report).ok()?))
            .ok()?
            .summary;
    if info.id != id {
        return None;
    }
    info.path = out.to_string_lossy().into_owned();
    Some(info)
}

fn publish(src: &Path, dst: &Path) -> std::io::Result<()> {
    let mut input = fs::File::open(src)?;
    let mut output = fs::File::create_new(dst)?;
    if let Err(e) = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all()) {
        drop(output);
        let _ = fs::remove_file(dst);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn phrase(start: usize, text: &str) -> Phrase {
        Phrase {
            start,
            end: start + 1000,
            words: text.split_whitespace().map(str::to_owned).collect(),
            ..Default::default()
        }
    }
    fn opts() -> Options {
        Options {
            channel: Channel::Clarity,
            markers: vec![],
            auto_cut: true,
            pace: false,
        }
    }
    #[test]
    fn repeated_fragment_removed_but_parallel_phrases_survive() {
        let mut parts = [
            phrase(0, "we measured the speed"),
            phrase(2000, "we measured the speed twice"),
            phrase(4000, "we measured the height"),
        ];
        let mut notes = vec![];
        let cuts = plan(&mut parts, &[], &opts(), &mut notes);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].from_ms, 0);
        assert!(cuts[0].to_ms < 2000);
        assert_eq!(notes.len(), 1);
    }
    #[test]
    fn marker_needs_a_gap_and_a_replacement() {
        let mut parts = [
            phrase(0, "keep"),
            phrase(2000, "wrong"),
            phrase(4000, "correct"),
        ];
        let mut options = opts();
        options.markers = vec![3.4, 4.7];
        let mut notes = vec![];
        let cuts = plan(&mut parts, &[], &options, &mut notes);
        assert_eq!(notes.len(), 1);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].from_ms, 1225);
        assert_eq!(cuts[0].to_ms, 3775);
    }
    #[test]
    fn isolated_filler_only() {
        let mut parts = [
            phrase(0, "first"),
            phrase(2000, "hrmm"),
            phrase(4000, "um this is speech"),
        ];
        let cuts = plan(&mut parts, &[], &opts(), &mut vec![]);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].reason, "filler");
        assert!(!parts[2].drop);
    }
    #[test]
    #[ignore = "requires local Whisper model, FFmpeg and DEEPVOICE_TEST_WAV"]
    fn local_master_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("test.wav");
        let mut input =
            hound::WavReader::open(std::env::var("DEEPVOICE_TEST_WAV").unwrap()).unwrap();
        let mut output = hound::WavWriter::create(
            &source,
            hound::WavSpec {
                bits_per_sample: 24,
                ..input.spec()
            },
        )
        .unwrap();
        let samples: Vec<_> = input
            .samples::<i16>()
            .map(|s| i32::from(s.unwrap()) * 256)
            .collect();
        for &x in samples.iter().take(48000) {
            output.write_sample(x).unwrap();
        }
        for _ in 0..48000 {
            output.write_sample(0i32).unwrap();
        }
        for &x in &samples {
            output.write_sample(x).unwrap();
        }
        output.finalize().unwrap();
        let before = fs::read(&source).unwrap();
        let summary = master(
            &source,
            "abc".into(),
            Options {
                markers: vec![1.5],
                pace: true,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(summary.cuts, 1);
        assert!(summary.wpm.is_some());
        assert!(summary.duration < samples.len() as f64 / 48000. + 1.5);
        assert_eq!(saved(source.to_str().unwrap(), "abc").unwrap().cuts, 1);
        assert_eq!(fs::read(source).unwrap(), before);
        let reader = hound::WavReader::open(summary.path).unwrap();
        assert_eq!(reader.spec().bits_per_sample, 24);
    }
}
