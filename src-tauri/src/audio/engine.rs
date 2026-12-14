use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::dsp::{chain::DspParams, speech::Speech};

/// Frames buffered between the real-time DSP thread and the blocking WAV
/// writer (~341 ms @ 48 kHz).
pub const DISK_RING_FRAMES: usize = 16_384;
/// Frames buffered between the cpal callback and the DSP thread (~341 ms).
const CAPTURE_RING_FRAMES: usize = 16_384;

#[derive(Debug, Clone, Copy)]
pub struct DiskFrame {
    pub processed: f32,
    pub raw: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeterSnapshot {
    pub input_dbfs: f32,
    pub voice_probability: f32,
    pub suppressed: bool,
    pub peak_dbfs: f32,
    pub rms_dbfs: f32,
    pub gain_reduction_db: f32,
    pub gate_open: bool,
    pub sample_rate: u32,
    pub device_name: String,
    pub is_recording: bool,
    pub elapsed_sec: f64,
    /// Frames discarded because a consumer could not keep up (0 in a healthy
    /// session; non-zero means the recording has dropouts).
    #[serde(default)]
    pub dropped_frames: u64,
    pub waveform: Vec<f32>,
    pub mic_test: Option<(bool, f32)>,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            input_dbfs: -96.,
            suppressed: false,
            voice_probability: 0.,
            peak_dbfs: -96.0,
            rms_dbfs: -96.0,
            gain_reduction_db: 0.0,
            gate_open: false,
            sample_rate: 48_000,
            device_name: "Detecting...".to_string(),
            is_recording: false,
            elapsed_sec: 0.0,
            dropped_frames: 0,
            mic_test: None,
            waveform: vec![0.0; 44],
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestAction {
    Start,
    Listen,
    End,
}
pub type TestClip = (Vec<f32>, u32);
type TestReply = tokio::sync::oneshot::Sender<Result<Option<TestClip>, String>>;

pub enum DspControlMsg {
    Recent(
        Vec<f32>,
        tokio::sync::oneshot::Sender<Option<(Vec<f32>, u32)>>,
    ),
    MicTest(TestAction, TestReply),
    Monitor(Option<rtrb::Producer<f32>>),
    VirtualMic(Option<rtrb::Producer<f32>>),
    StartDiskCapture {
        producer: rtrb::Producer<DiskFrame>,
        sample_rate_reply: std_mpsc::SyncSender<Result<u32, String>>,
    },
    StopDiskCapture,
    SwapInputStream {
        consumer: rtrb::Consumer<f32>,
        sample_rate: u32,
        device_name: String,
    },
    ReportDeviceStatus {
        device_name: String,
    },
    Shutdown,
}

pub enum CaptureSupervisorCmd {
    Monitor {
        enabled: bool,
        device_name: Option<String>,
        failure: super::monitor::Failure,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    VirtualMic {
        enabled: bool,
        failure: super::monitor::Failure,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    PlayWav {
        samples: Vec<f32>,
        rate: u32,
        device_name: Option<String>,
        loop_audio: bool,
        start_sec: f64,
        failure: super::monitor::Failure,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    StopWav,
    SwitchDevice {
        device_name: Option<String>,
        reply: std_mpsc::SyncSender<Result<(String, u32), String>>,
    },
    Shutdown,
}

pub struct AudioEngineHandles {
    pub dsp_ctrl_tx: std_mpsc::SyncSender<DspControlMsg>,
    pub capture_cmd_tx: std_mpsc::SyncSender<CaptureSupervisorCmd>,
    pub preset_input: triple_buffer::Input<DspParams>,
    pub meter_rx: watch::Receiver<MeterSnapshot>,
    /// Frames dropped by the cpal callback (capture ring overflow).
    pub capture_drops: Arc<AtomicU64>,
    /// Frames dropped between the DSP thread and the WAV writer.
    pub disk_drops: Arc<AtomicU64>,
}

fn collect_devices<I>(
    default_name: Option<String>,
    devices: I,
) -> Vec<InputDeviceInfo>
where
    I: Iterator<Item = cpal::Device>,
{
    devices
        .map(|dev| {
            let name = dev.to_string();
            let is_default = default_name.as_deref() == Some(name.as_str());
            InputDeviceInfo { name, is_default }
        })
        .collect()
}

pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>, String> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().map(|d| d.to_string());
    let devices = host
        .input_devices()
        .map_err(|e| format!("Failed to enumerate audio input devices: {e}"))?;
    Ok(collect_devices(default_name, devices))
}

pub fn list_output_devices() -> Result<Vec<InputDeviceInfo>, String> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().map(|d| d.to_string());
    let devices = host
        .output_devices()
        .map_err(|e| format!("Failed to enumerate audio output devices: {e}"))?;
    Ok(collect_devices(default_name, devices))
}

/// Spawns the two hard real-time audio domains on dedicated OS threads (never on Tokio workers):
/// 1. `cpal 0.18` Capture Supervisor Thread -> hot-swappable lock-free `rtrb` raw ring.
/// 2. Dedicated SIMD DSP Engine Thread -> `watch` telemetry + optional `rtrb` disk writer ring.
///
/// Returns an error (instead of panicking) when the OS refuses to create a
/// thread, so the app can report a real diagnostic on startup.
pub fn spawn_audio_engine(initial_params: DspParams) -> Result<AudioEngineHandles, String> {
    let (preset_input, mut preset_output) = triple_buffer::triple_buffer(&initial_params);
    let (meter_tx, meter_rx) = watch::channel(MeterSnapshot::default());
    let (dsp_ctrl_tx, dsp_ctrl_rx) = std_mpsc::sync_channel::<DspControlMsg>(16);
    let (capture_cmd_tx, capture_cmd_rx) = std_mpsc::sync_channel::<CaptureSupervisorCmd>(8);
    let capture_drops = Arc::new(AtomicU64::new(0));
    let disk_drops = Arc::new(AtomicU64::new(0));

    // 1. Dedicated OS Thread: Real-time SIMD DSP Processor
    let dsp_capture_drops = Arc::clone(&capture_drops);
    let dsp_disk_drops = Arc::clone(&disk_drops);
    thread::Builder::new()
        .name("deepvoice-dsp".into())
        .spawn(move || {
            let mut sample_rate: Option<u32> = None;
            let mut device_name = String::from("Initializing microphone...");
            let mut speech = match Speech::new(48_000, initial_params) {
                Ok(speech) => speech,
                Err(error) => {
                    eprintln!("[dsp] failed to initialise the resampler: {error}");
                    return;
                }
            };
            let mut test = super::audition::Audition::default();
            let mut testing = false;
            let mut skip = 0;
            let mut pending = 0;
            let mut stopping = false;
            let mut raw_cons: Option<rtrb::Consumer<f32>> = None;
            let mut monitor = None;
            let mut virtual_mic = None;
            let mut disk_prod: Option<rtrb::Producer<DiskFrame>> = None;
            let mut recent = std::collections::VecDeque::<f32>::new();
            let mut pre_roll_raw = std::collections::VecDeque::<f32>::new();
            let mut pre_roll_dsp = std::collections::VecDeque::<DiskFrame>::new();
            let mut pre_roll_cap: usize = 48_000 * 12 / 100;
            let mut recorded_samples: u64 = 0;
            let mut capture_drops_at_start: u64 = 0;
            let mut meters_connected = true;

            let mut raw_block = vec![0.0_f32; 480];
            let mut waveform = vec![0.0_f32; 44];
            let mut peak_input = 0.0_f32;
            let mut confidence = 0.0_f32;
            let mut last_meter_push = Instant::now();

            loop {
                while let Ok(msg) = dsp_ctrl_rx.try_recv() {
                    match msg {
                        DspControlMsg::Recent(mut buffer, reply) => {
                            let snapshot = sample_rate
                                .filter(|_| disk_prod.is_some() && !recent.is_empty())
                                .map(|sr| {
                                    let (first, second) = recent.as_slices();
                                    buffer.extend_from_slice(first);
                                    buffer.extend_from_slice(second);
                                    (buffer, sr)
                                });
                            let _ = reply.send(snapshot);
                        }
                        DspControlMsg::Monitor(tx) => monitor = tx,
                        DspControlMsg::VirtualMic(tx) => virtual_mic = tx,
                        DspControlMsg::MicTest(action, reply) => {
                            let result = match action {
                                TestAction::End => {
                                    testing = false;
                                    test.clear();
                                    Ok(None)
                                }
                                _ if disk_prod.is_some() => Err("Stop recording first".into()),
                                _ if sample_rate.is_none() => {
                                    Err("Microphone offline. Reconnect the input.".into())
                                }
                                TestAction::Start => {
                                    test.prepare(raw_block.len());
                                    if !pre_roll_raw.is_empty() {
                                        let (a, b) = pre_roll_raw.as_slices();
                                        test.apply(a);
                                        test.apply(b);
                                    }
                                    testing = true;
                                    Ok(None)
                                }
                                TestAction::Listen => {
                                    test.finish(sample_rate.unwrap_or_default()).map(|clip| {
                                        testing = false;
                                        Some(clip)
                                    })
                                }
                            };
                            let _ = reply.send(result);
                        }
                        DspControlMsg::StartDiskCapture {
                            producer,
                            sample_rate_reply,
                        } => {
                            // Never start a take before the real device rate is
                            // known: writing at the 48 kHz placeholder would
                            // produce a file with the wrong duration/pitch.
                            let reply = match sample_rate {
                                Some(_) if testing => {
                                    Err("End the mic test before recording".into())
                                }
                                Some(sr) => {
                                    skip = 0;
                                    pending = 0;
                                    stopping = false;
                                    recent.clear();
                                    recorded_samples = 0;
                                    let mut prod = producer;
                                    while let Some(frame) = pre_roll_dsp.pop_front() {
                                        if recent.len() == recent.capacity() {
                                            recent.pop_front();
                                        }
                                        recent.push_back(frame.processed);
                                        if prod.push(frame).is_ok() {
                                            recorded_samples += 1;
                                        }
                                    }
                                    // Replacing a stuck producer drops it, which lets the
                                    // previous writer drain and finalize.
                                    disk_prod = Some(prod);
                                    capture_drops_at_start =
                                        dsp_capture_drops.load(Ordering::Relaxed);
                                    dsp_disk_drops.store(0, Ordering::Relaxed);
                                    Ok(sr)
                                }
                                None => Err(
                                    "The microphone is still initialising. Try again in a moment."
                                        .to_string(),
                                ),
                            };
                            if sample_rate_reply.send(reply).is_err() {
                                eprintln!(
                                    "[dsp] capture request cancelled before sample-rate handshake"
                                );
                                // The requester vanished: never keep recording into a
                                // ring nobody drains.
                                disk_prod = None;
                            }
                        }
                        DspControlMsg::StopDiskCapture => {
                            // Flush the audio currently inside Speech's latency delay line.
                            if disk_prod.is_some() && !stopping {
                                pending += speech.latency();
                                stopping = true;
                            }
                            if pending == 0 {
                                disk_prod = None;
                                stopping = false;
                            }
                        }
                        DspControlMsg::SwapInputStream {
                            consumer,
                            sample_rate: new_sr,
                            device_name: new_name,
                        } => {
                            raw_cons = Some(consumer);
                            device_name = new_name;
                            if !(8000..=384000).contains(&new_sr) {
                                raw_cons = None;
                                sample_rate = None;
                                continue;
                            }
                            speech = match Speech::new(new_sr, *preset_output.read()) {
                                Ok(next) => next,
                                Err(error) => {
                                    eprintln!("[dsp] failed to configure {new_sr} Hz: {error}");
                                    raw_cons = None;
                                    sample_rate = None;
                                    continue;
                                }
                            };
                            raw_block.resize(speech.output.len(), 0.0);
                            test.prepare(raw_block.len());
                            recent =
                                std::collections::VecDeque::with_capacity(new_sr as usize * 12);
                            pre_roll_cap = new_sr as usize * 12 / 100;
                            pre_roll_raw = std::collections::VecDeque::with_capacity(pre_roll_cap);
                            pre_roll_dsp = std::collections::VecDeque::with_capacity(pre_roll_cap);
                            testing = false;
                            sample_rate = Some(new_sr);
                        }
                        DspControlMsg::ReportDeviceStatus {
                            device_name: status,
                        } => {
                            device_name = status;
                        }
                        DspControlMsg::Shutdown => return,
                    }
                }

                // A dead writer must not keep us "recording" while discarding audio.
                if disk_prod.as_ref().is_some_and(|p| p.is_abandoned()) {
                    stopping = false;
                    eprintln!("[dsp] WAV writer vanished; disk capture stopped");
                    disk_prod = None;
                }

                let Some(cons) = raw_cons.as_mut() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };

                if stopping {
                    raw_block.fill(0.0);
                } else if cons.pop_entire_slice(&mut raw_block).is_err() {
                    thread::sleep(Duration::from_micros(600));
                    continue;
                }
                if testing {
                    test.apply(&raw_block);
                } else if pre_roll_cap > 0 {
                    let excess = (pre_roll_raw.len() + raw_block.len()).saturating_sub(pre_roll_cap);
                    pre_roll_raw.drain(..excess);
                    pre_roll_raw.extend(&raw_block);
                }
                let metrics = match speech.process(&raw_block, *preset_output.read()) {
                    Ok(metrics) => metrics,
                    Err(error) => {
                        eprintln!("[dsp] resampling failed; microphone input disabled: {error}");
                        raw_cons = None;
                        sample_rate = None;
                        continue;
                    }
                };
                if let Some(tx) = monitor.as_mut() {
                    let _ = tx.push_entire_slice(&speech.output);
                }
                if let Some(tx) = virtual_mic.as_mut() {
                    let _ = tx.push_entire_slice(&speech.output);
                }

                if disk_prod.is_none() && pre_roll_cap > 0 {
                    let excess = (pre_roll_dsp.len() + raw_block.len()).saturating_sub(pre_roll_cap);
                    pre_roll_dsp.drain(..excess);
                    for (&processed, &raw) in speech.output.iter().zip(&speech.raw) {
                        pre_roll_dsp.push_back(DiskFrame { processed, raw });
                    }
                }

                if let Some(prod) = disk_prod.as_mut() {
                    if !stopping {
                        pending += raw_block.len();
                    }
                    let start = skip.min(raw_block.len());
                    skip -= start;
                    let count = pending.min(raw_block.len() - start);
                    let excess = (recent.len() + count).saturating_sub(recent.capacity());
                    recent.drain(..excess);
                    recent.extend(&speech.output[start..start + count]);
                    for i in start..start + count {
                        let frame = DiskFrame {
                            processed: speech.output[i],
                            raw: speech.raw[i],
                        };
                        if prod.push(frame).is_ok() {
                            recorded_samples += 1;
                        } else {
                            dsp_disk_drops.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    pending -= count;
                    if stopping && pending == 0 {
                        disk_prod = None;
                        stopping = false;
                    }
                }

                peak_input = raw_block
                    .iter()
                    .fold(peak_input, |peak, x| peak.max(x.abs()));
                confidence = speech.probability.max(confidence * 0.975);
                if last_meter_push.elapsed() >= Duration::from_millis(33) {
                    last_meter_push = Instant::now();
                    let input_dbfs = 20.0 * peak_input.max(0.00001).log10();
                    peak_input = 0.;
                    let norm_bar = ((metrics.peak_dbfs + 65.) / 55.).clamp(0., 1.);
                    waveform.remove(0);
                    waveform.push(norm_bar);

                    let effective_rate = sample_rate.unwrap_or(48_000);
                    let recording = disk_prod.is_some();
                    let dropped_frames = if recording {
                        dsp_capture_drops
                            .load(Ordering::Relaxed)
                            .saturating_sub(capture_drops_at_start)
                            + dsp_disk_drops.load(Ordering::Relaxed)
                    } else {
                        0
                    };

                    let snapshot = MeterSnapshot {
                        input_dbfs,
                        suppressed: speech.suppressed,
                        voice_probability: confidence,
                        peak_dbfs: metrics.peak_dbfs,
                        rms_dbfs: metrics.rms_dbfs,
                        gain_reduction_db: metrics.gain_reduction_db,
                        gate_open: metrics.gate_open,
                        sample_rate: effective_rate,
                        device_name: device_name.clone(),
                        is_recording: recording,
                        elapsed_sec: if recording {
                            recorded_samples as f64 / f64::from(effective_rate.max(1))
                        } else {
                            0.0
                        },
                        dropped_frames,
                        waveform: waveform.clone(),
                        mic_test: testing.then(|| test.status(effective_rate)),
                    };
                    // `send` only fails when no receiver is left (app shutting
                    // down); the DSP thread keeps capturing regardless.
                    if meters_connected && meter_tx.send(snapshot).is_err() {
                        eprintln!("[dsp] meter channel closed; telemetry disabled");
                        meters_connected = false;
                    }
                }
            }
        })
        .map_err(|e| format!("Failed to spawn the real-time DSP thread: {e}"))?;

    // 2. Dedicated OS Thread: cpal 0.18 Audio Capture Supervisor (supports seamless mic hot-swap)
    let dsp_swap_tx = dsp_ctrl_tx.clone();
    let sup_capture_drops = Arc::clone(&capture_drops);
    thread::Builder::new()
        .name("deepvoice-cpal-supervisor".into())
        .spawn(move || {
            let mut monitor_stream = None;
            let mut virtual_mic_guard = None;
            let mut wav_stream = None;
            // Commit a device change only after the first input callback.
            // A failed switch must leave the working microphone connected.
            let connect = |requested: Option<&str>| -> Result<_, String> {
                let (stream, consumer, name, sr) =
                    open_input_stream(requested, Arc::clone(&sup_capture_drops))?;
                if !(8000..=384000).contains(&sr) {
                    return Err(format!("Unsupported microphone rate {sr} Hz"));
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                while consumer.slots() == 0 {
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "{name} returned no audio. Check microphone access and reconnect."
                        ));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                eprintln!("[audio] Input callbacks active: {name} at {sr} Hz");
                send_dsp_status(
                    &dsp_swap_tx,
                    DspControlMsg::SwapInputStream {
                        consumer,
                        sample_rate: sr,
                        device_name: name.clone(),
                    },
                );
                Ok((stream, name, sr))
            };
            let mut active = connect(None).map_err(|e| eprintln!("[audio] {e}")).ok();
            let mut preferred: Option<String> = None;

            while let Ok(cmd) = capture_cmd_rx.recv() {
                match cmd {
                    CaptureSupervisorCmd::Monitor {
                        enabled,
                        device_name,
                        failure,
                        reply,
                    } => {
                        drop(monitor_stream.take());
                        send_dsp_status(&dsp_swap_tx, DspControlMsg::Monitor(None));
                        let result = if enabled {
                            if active.is_none() {
                                match connect(preferred.as_deref()) {
                                    Ok(input) => active = Some(input),
                                    Err(e) => {
                                        let _ = reply.send(Err(e));
                                        continue;
                                    }
                                }
                            }
                            active
                                .as_ref()
                                .map(|input| input.2)
                                .ok_or_else(|| "Microphone unavailable".to_string())
                                .and_then(|rate| {
                                    super::monitor::open(rate, device_name.as_deref(), failure)
                                })
                                .map(|(stream, tx, name)| {
                                    monitor_stream = Some(stream);
                                    send_dsp_status(&dsp_swap_tx, DspControlMsg::Monitor(Some(tx)));
                                    name
                                })
                        } else {
                            Ok(String::new())
                        };
                        if reply.send(result).is_err() {
                            drop(monitor_stream.take());
                        }
                    }
                    CaptureSupervisorCmd::SwitchDevice { device_name, reply } => {
                        let result = connect(device_name.as_deref()).map(|input| {
                            drop(monitor_stream.take());
                            send_dsp_status(&dsp_swap_tx, DspControlMsg::Monitor(None));
                            let selected = (input.1.clone(), input.2);
                            preferred = device_name;
                            active = Some(input);
                            selected
                        });
                        let _ = reply.send(result);
                    }
                    CaptureSupervisorCmd::VirtualMic {
                        enabled,
                        failure,
                        reply,
                    } => {
                        drop(virtual_mic_guard.take());
                        send_dsp_status(&dsp_swap_tx, DspControlMsg::VirtualMic(None));
                        let result = if enabled {
                            if active.is_none() {
                                match connect(preferred.as_deref()) {
                                    Ok(input) => active = Some(input),
                                    Err(e) => {
                                        let _ = reply.send(Err(e));
                                        continue;
                                    }
                                }
                            }
                            active
                                .as_ref()
                                .map(|input| input.2)
                                .ok_or_else(|| "Microphone unavailable".to_string())
                                .and_then(|rate| super::virtual_mic::open(rate, failure))
                                .map(|(guard, tx, name)| {
                                    virtual_mic_guard = Some(guard);
                                    send_dsp_status(
                                        &dsp_swap_tx,
                                        DspControlMsg::VirtualMic(Some(tx)),
                                    );
                                    name
                                })
                        } else {
                            Ok(String::new())
                        };
                        if reply.send(result).is_err() {
                            drop(virtual_mic_guard.take());
                        }
                    }
                    CaptureSupervisorCmd::PlayWav {
                        samples,
                        rate,
                        device_name,
                        loop_audio,
                        start_sec,
                        failure,
                        reply,
                    } => {
                        drop(wav_stream.take());
                        let result = super::monitor::open_wav_playback(
                            samples,
                            rate,
                            device_name.as_deref(),
                            loop_audio,
                            start_sec,
                            failure,
                        )
                        .map(|stream| {
                            wav_stream = Some(stream);
                        });
                        if reply.send(result).is_err() {
                            drop(wav_stream.take());
                        }
                    }
                    CaptureSupervisorCmd::StopWav => {
                        drop(wav_stream.take());
                    }
                    CaptureSupervisorCmd::Shutdown => {
                        drop(wav_stream.take());
                        drop(monitor_stream.take());
                        drop(virtual_mic_guard.take());
                        drop(active.take());
                        break;
                    }
                }
            }
        })
        .map_err(|e| format!("Failed to spawn the audio capture supervisor thread: {e}"))?;

    Ok(AudioEngineHandles {
        dsp_ctrl_tx,
        capture_cmd_tx,
        preset_input,
        meter_rx,
        capture_drops,
        disk_drops,
    })
}

/// Posts a control message to the DSP thread. A closed channel means the DSP
/// thread has already shut down (app exit); the supervisor is about to end too.
fn send_dsp_status(tx: &std_mpsc::SyncSender<DspControlMsg>, msg: DspControlMsg) {
    if tx.send(msg).is_err() {
        eprintln!("[cpal] DSP control channel closed");
    }
}

fn open_input_stream(
    requested_name: Option<&str>,
    capture_drops: Arc<AtomicU64>,
) -> Result<(cpal::Stream, rtrb::Consumer<f32>, String, u32), String> {
    let host = cpal::default_host();

    let device = if let Some(target) = requested_name {
        host.input_devices()
            .map_err(|e| format!("Device list error: {e}"))?
            .find(|d| d.to_string() == target)
    } else {
        host.default_input_device()
    };

    let Some(device) = device else {
        return Err("No input microphone found".to_string());
    };

    let dev_name = device.to_string();
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Unsupported default config: {e}"))?;

    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let sample_rate: u32 = config.sample_rate;

    let (prod, cons) = rtrb::RingBuffer::<f32>::new(CAPTURE_RING_FRAMES);

    let stream = match sample_format {
        SampleFormat::F32 => {
            build_input_stream::<f32>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::F64 => {
            build_input_stream::<f64>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::I8 => {
            build_input_stream::<i8>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::I16 => {
            build_input_stream::<i16>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::I24 => {
            build_input_stream::<cpal::I24>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::I32 => {
            build_input_stream::<i32>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::I64 => {
            build_input_stream::<i64>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::U8 => {
            build_input_stream::<u8>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::U16 => {
            build_input_stream::<u16>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::U24 => {
            build_input_stream::<cpal::U24>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::U32 => {
            build_input_stream::<u32>(&device, config, channels, prod, capture_drops)
        }
        SampleFormat::U64 => {
            build_input_stream::<u64>(&device, config, channels, prod, capture_drops)
        }
        dsd => return Err(format!("Unsupported sample format: {dsd:?}")),
    }
    .map_err(|e| format!("Build input stream failed: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Failed to start audio capture stream: {e}"))?;

    Ok((stream, cons, dev_name, sample_rate))
}

/// Builds a typed cpal input stream for any PCM sample format the host offers,
/// so a 24-bit USB interface is no longer reported as "Unsupported".
fn build_input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    mut producer: rtrb::Producer<f32>,
    drops: Arc<AtomicU64>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + Copy + Send + 'static,
    f32: FromSample<T>,
{
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            push_mono_downmix(&mut producer, data, channels, &drops);
        },
        |err| eprintln!("[cpal input error] {err}"),
        None,
    )
}

/// Real-time callback body: downmix to mono and push into the lock-free ring.
/// Never blocks and never allocates; an overflow is counted, not hidden.
#[inline(always)]
fn push_mono_downmix<T>(
    prod: &mut rtrb::Producer<f32>,
    data: &[T],
    channels: usize,
    drops: &AtomicU64,
) where
    T: Copy,
    f32: FromSample<T>,
{
    if prod.is_abandoned() {
        return;
    }
    let ch = channels.max(1);
    if ch == 1 {
        for (i, &s) in data.iter().enumerate() {
            if prod.push(f32::from_sample(s)).is_err() {
                // Ring full: every remaining sample of this callback is lost.
                drops.fetch_add((data.len() - i) as u64, Ordering::Relaxed);
                return;
            }
        }
    } else {
        let inv = 1.0 / ch as f32;
        let frames = data.len() / ch;
        for (i, frame) in data.chunks_exact(ch).enumerate() {
            let mut sum = 0.0_f32;
            for &s in frame {
                sum += f32::from_sample(s);
            }
            if prod.push(sum * inv).is_err() {
                drops.fetch_add((frames - i) as u64, Ordering::Relaxed);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_averages_stereo_frames() {
        let (mut prod, mut cons) = rtrb::RingBuffer::<f32>::new(16);
        let drops = AtomicU64::new(0);
        push_mono_downmix(&mut prod, &[1.0_f32, -1.0, 0.5, 0.5], 2, &drops);
        assert_eq!(cons.pop().ok(), Some(0.0));
        assert_eq!(cons.pop().ok(), Some(0.5));
        assert_eq!(drops.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn overflow_is_counted_not_silent() {
        let (mut prod, _cons) = rtrb::RingBuffer::<f32>::new(2);
        let drops = AtomicU64::new(0);
        push_mono_downmix(&mut prod, &[1.0_f32, 1.0, 1.0, 1.0], 1, &drops);
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn integer_formats_convert_to_normalized_f32() {
        let (mut prod, mut cons) = rtrb::RingBuffer::<f32>::new(4);
        let drops = AtomicU64::new(0);
        push_mono_downmix(&mut prod, &[0_i16, i16::MAX], 1, &drops);
        assert_eq!(cons.pop().expect("zero sample"), 0.0);
        let full_scale = cons.pop().expect("full-scale sample");
        assert!((full_scale - 1.0).abs() < 1.0e-4, "got {full_scale}");
    }

    #[test]
    fn stereo_overflow_counts_every_lost_frame() {
        let (mut prod, _cons) = rtrb::RingBuffer::<f32>::new(2);
        let drops = AtomicU64::new(0);
        // 3 stereo frames into a 2-slot ring: the last frame is lost.
        push_mono_downmix(&mut prod, &[0.1_f32, 0.1, 0.2, 0.2, 0.3, 0.3], 2, &drops);
        assert_eq!(drops.load(Ordering::Relaxed), 1);
    }
}
