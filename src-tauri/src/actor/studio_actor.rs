use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::audio::engine::{
    AudioEngineHandles, CaptureSupervisorCmd, DISK_RING_FRAMES, DiskFrame, DspControlMsg,
    MeterSnapshot,
};
use crate::audio::wav_writer::{WriteStats, write_recording_blocking};
use crate::dsp::chain::DspParams;
use crate::project::{
    ChunkRecord, ProjectManifest, SingleVoiceoverRecord, create_project_in,
    default_workspace_root, delete_chunk, delete_single_voiceover, ensure_workspace_dirs,
    list_projects, load_project_manifest, load_single_voiceovers, save_project_manifest,
    save_single_voiceovers, slugify,
};

#[derive(Debug, Error)]
pub enum StudioError {
    #[error("already recording")]
    AlreadyRecording,
    #[error("not currently recording")]
    NotRecording,
    #[error("studio actor stopped")]
    ActorStopped,
    #[error("{0}")]
    Message(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RecordingTarget {
    ProjectChunk {
        project_slug: String,
        label: Option<String>,
    },
    SingleVoiceover {
        title: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RecordingResult {
    ProjectChunk {
        project: ProjectManifest,
        chunk: ChunkRecord,
    },
    SingleVoiceover {
        record: SingleVoiceoverRecord,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceState {
    pub workspace_root: String,
    pub projects: Vec<ProjectManifest>,
    pub singles: Vec<SingleVoiceoverRecord>,
    pub dsp_params: DspParams,
    pub save_raw_backup: bool,
    pub is_recording: bool,
}

enum StudioCmd {
    GetState {
        reply: oneshot::Sender<Result<WorkspaceState, StudioError>>,
    },
    GetWorkspaceRoot {
        reply: oneshot::Sender<PathBuf>,
    },
    SetWorkspaceRoot {
        root: PathBuf,
        reply: oneshot::Sender<Result<WorkspaceState, StudioError>>,
    },
    SetSaveRawBackup {
        enabled: bool,
        reply: oneshot::Sender<()>,
    },
    UpdateDspParams {
        params: DspParams,
        reply: oneshot::Sender<DspParams>,
    },
    SwitchInputDevice {
        device_name: Option<String>,
        reply: oneshot::Sender<Result<(String, u32), StudioError>>,
    },
    CreateProject {
        name: String,
        folder: Option<String>,
        reply: oneshot::Sender<Result<ProjectManifest, StudioError>>,
    },
    DeleteChunk {
        project_slug: String,
        chunk_id: String,
        reply: oneshot::Sender<Result<ProjectManifest, StudioError>>,
    },
    DeleteSingle {
        record_id: String,
        reply: oneshot::Sender<Result<Vec<SingleVoiceoverRecord>, StudioError>>,
    },
    StartRecording {
        target: RecordingTarget,
        reply: oneshot::Sender<Result<String, StudioError>>,
    },
    StopRecording {
        reply: oneshot::Sender<Result<RecordingResult, StudioError>>,
    },
}

struct ActiveCapture {
    target: RecordingTarget,
    record_id: String,
    chunk_index: u32,
    label_or_title: String,
    filename: String,
    processed_path: PathBuf,
    raw_backup_path: Option<PathBuf>,
    sample_rate: u32,
    preset: crate::dsp::chain::PresetId,
    capture_drops_at_start: u64,
    disk_drops_at_start: u64,
    writer_task: JoinHandle<Result<WriteStats, String>>,
}

enum SessionState {
    Idle,
    // Boxed: the idle variant must stay small, the capture state is large.
    Recording(Box<ActiveCapture>),
}

/// Public cloneable handle to the single-owner Tokio `StudioActor`.
/// Zero locks across `.await`; dropping all clones shuts down the actor gracefully.
#[derive(Clone)]
pub struct StudioHandle {
    tx: mpsc::Sender<StudioCmd>,
    meter_rx: watch::Receiver<MeterSnapshot>,
}

impl StudioHandle {
    pub fn spawn(audio: AudioEngineHandles, initial_params: DspParams) -> Self {
        let (tx, rx) = mpsc::channel(32);
        let workspace_root = default_workspace_root();
        let init_error = ensure_workspace_dirs(&workspace_root)
            .err()
            .map(|e| format!("Workspace unavailable ({}): {e}", workspace_root.display()));

        let meter_rx = audio.meter_rx.clone();
        let actor = StudioActor {
            rx,
            workspace_root,
            dsp_params: initial_params.sanitized(),
            save_raw_backup: true,
            state: SessionState::Idle,
            init_error,
            dsp_ctrl_tx: audio.dsp_ctrl_tx,
            capture_cmd_tx: audio.capture_cmd_tx,
            preset_input: audio.preset_input,
            capture_drops: Arc::clone(&audio.capture_drops),
            disk_drops: Arc::clone(&audio.disk_drops),
        };

        tauri::async_runtime::spawn(run_studio_actor(actor));
        Self { tx, meter_rx }
    }

    pub fn subscribe_meters(&self) -> watch::Receiver<MeterSnapshot> {
        self.meter_rx.clone()
    }

    pub async fn get_state(&self) -> Result<WorkspaceState, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::GetState { reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    /// Cheap snapshot of the current workspace folder (used to confine IPC file
    /// access to the user's workspace).
    pub async fn workspace_root(&self) -> Result<PathBuf, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::GetWorkspaceRoot { reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)
    }

    pub async fn set_workspace_root(&self, root: &Path) -> Result<WorkspaceState, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::SetWorkspaceRoot {
                root: root.to_path_buf(),
                reply,
            })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn set_save_raw_backup(&self, enabled: bool) -> Result<(), StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::SetSaveRawBackup { enabled, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)
    }

    pub async fn update_dsp_params(&self, params: DspParams) -> Result<DspParams, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::UpdateDspParams { params, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)
    }

    pub async fn switch_input_device(
        &self,
        device_name: Option<String>,
    ) -> Result<(String, u32), StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::SwitchInputDevice { device_name, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn create_project(
        &self,
        name: String,
        folder: Option<String>,
    ) -> Result<ProjectManifest, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::CreateProject { name, folder, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn delete_chunk(
        &self,
        project_slug: String,
        chunk_id: String,
    ) -> Result<ProjectManifest, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::DeleteChunk {
                project_slug,
                chunk_id,
                reply,
            })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn delete_single(
        &self,
        record_id: String,
    ) -> Result<Vec<SingleVoiceoverRecord>, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::DeleteSingle { record_id, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn start_recording(&self, target: RecordingTarget) -> Result<String, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::StartRecording { target, reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }

    pub async fn stop_recording(&self) -> Result<RecordingResult, StudioError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(StudioCmd::StopRecording { reply })
            .await
            .map_err(|_| StudioError::ActorStopped)?;
        rx.await.map_err(|_| StudioError::ActorStopped)?
    }
}

struct StudioActor {
    rx: mpsc::Receiver<StudioCmd>,
    workspace_root: PathBuf,
    dsp_params: DspParams,
    save_raw_backup: bool,
    state: SessionState,
    init_error: Option<String>,
    dsp_ctrl_tx: std_mpsc::SyncSender<DspControlMsg>,
    capture_cmd_tx: std_mpsc::SyncSender<CaptureSupervisorCmd>,
    preset_input: triple_buffer::Input<DspParams>,
    capture_drops: Arc<AtomicU64>,
    disk_drops: Arc<AtomicU64>,
}

async fn run_studio_actor(mut actor: StudioActor) {
    while let Some(cmd) = actor.rx.recv().await {
        match cmd {
            StudioCmd::GetState { reply } => {
                let res = actor.build_workspace_state();
                send_reply(reply, res);
            }
            StudioCmd::GetWorkspaceRoot { reply } => {
                send_reply(reply, actor.workspace_root.clone());
            }
            StudioCmd::SetWorkspaceRoot { root, reply } => {
                let res = actor.handle_set_workspace_root(root);
                send_reply(reply, res);
            }
            StudioCmd::SetSaveRawBackup { enabled, reply } => {
                actor.save_raw_backup = enabled;
                send_reply(reply, ());
            }
            StudioCmd::UpdateDspParams { params, reply } => {
                let params = params.sanitized();
                actor.dsp_params = params;
                actor.preset_input.write(params);
                send_reply(reply, params);
            }
            StudioCmd::SwitchInputDevice { device_name, reply } => {
                let res = actor.handle_switch_device(device_name).await;
                send_reply(reply, res);
            }
            StudioCmd::CreateProject {
                name,
                folder,
                reply,
            } => {
                let custom = folder
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from);
                let res = create_project_in(&actor.workspace_root, &name, custom.as_deref())
                    .map_err(StudioError::Message);
                send_reply(reply, res);
            }
            StudioCmd::DeleteChunk {
                project_slug,
                chunk_id,
                reply,
            } => {
                let res = delete_chunk(&actor.workspace_root, &project_slug, &chunk_id)
                    .map_err(StudioError::Message);
                send_reply(reply, res);
            }
            StudioCmd::DeleteSingle { record_id, reply } => {
                let res = delete_single_voiceover(&actor.workspace_root, &record_id)
                    .map_err(StudioError::Message);
                send_reply(reply, res);
            }
            StudioCmd::StartRecording { target, reply } => {
                let res = actor.handle_start(target).await;
                send_reply(reply, res);
            }
            StudioCmd::StopRecording { reply } => {
                let res = actor.handle_stop().await;
                send_reply(reply, res);
            }
        }
    }

    // Graceful cleanup if handles drop while recording: a take is finalized,
    // never left as an unfinalized WAV fragment.
    if let Err(err) = actor.handle_stop().await
        && !matches!(err, StudioError::NotRecording)
    {
        eprintln!("[studio] cleanup on shutdown failed: {err}");
    }
    if actor
        .capture_cmd_tx
        .send(CaptureSupervisorCmd::Shutdown)
        .is_err()
    {
        eprintln!("[studio] capture supervisor already stopped");
    }
    if actor.dsp_ctrl_tx.send(DspControlMsg::Shutdown).is_err() {
        eprintln!("[studio] DSP thread already stopped");
    }
}

/// A closed oneshot receiver only means the IPC caller was cancelled.
fn send_reply<T>(reply: oneshot::Sender<T>, value: T) {
    if reply.send(value).is_err() {
        /* requester cancelled: nothing to recover, no state to roll back */
    }
}

impl StudioActor {
    fn build_workspace_state(&self) -> Result<WorkspaceState, StudioError> {
        if let Some(err) = &self.init_error {
            return Err(StudioError::Message(err.clone()));
        }
        let projects = list_projects(&self.workspace_root).map_err(StudioError::Message)?;
        let singles = load_single_voiceovers(&self.workspace_root).map_err(StudioError::Message)?;
        Ok(WorkspaceState {
            workspace_root: self.workspace_root.to_string_lossy().to_string(),
            projects,
            singles,
            dsp_params: self.dsp_params,
            save_raw_backup: self.save_raw_backup,
            is_recording: matches!(self.state, SessionState::Recording(_)),
        })
    }

    fn handle_set_workspace_root(&mut self, root: PathBuf) -> Result<WorkspaceState, StudioError> {
        if matches!(self.state, SessionState::Recording(_)) {
            return Err(StudioError::Message(
                "Stop recording before changing the workspace folder.".to_string(),
            ));
        }
        ensure_workspace_dirs(&root).map_err(StudioError::Message)?;
        self.workspace_root = root;
        self.init_error = None;
        self.build_workspace_state()
    }

    async fn handle_switch_device(
        &self,
        device_name: Option<String>,
    ) -> Result<(String, u32), StudioError> {
        if matches!(self.state, SessionState::Recording(_)) {
            return Err(StudioError::Message(
                "Stop recording before switching microphone.".to_string(),
            ));
        }
        let tx = self.capture_cmd_tx.clone();
        tokio::task::spawn_blocking(move || {
            let (reply_tx, reply_rx) = std_mpsc::sync_channel(1);
            tx.send(CaptureSupervisorCmd::SwitchDevice {
                device_name,
                reply: reply_tx,
            })
            .map_err(|_| "Audio capture supervisor offline".to_string())?;
            reply_rx
                .recv()
                .map_err(|_| "Audio device switch cancelled".to_string())?
        })
        .await
        .map_err(|e| StudioError::Message(e.to_string()))?
        .map_err(StudioError::Message)
    }

    async fn handle_start(&mut self, target: RecordingTarget) -> Result<String, StudioError> {
        if matches!(self.state, SessionState::Recording(_)) {
            return Err(StudioError::AlreadyRecording);
        }
        if let Some(err) = &self.init_error {
            return Err(StudioError::Message(err.clone()));
        }

        let (_, singles_dir) =
            ensure_workspace_dirs(&self.workspace_root).map_err(StudioError::Message)?;

        let (chunk_index, label_or_title, folder, base_stem) = match &target {
            RecordingTarget::ProjectChunk {
                project_slug,
                label,
            } => {
                let manifest = load_project_manifest(&self.workspace_root, project_slug)
                    .map_err(StudioError::Message)?;
                let idx = manifest.next_chunk_index;
                let clean_label = label.as_deref().map(str::trim).unwrap_or("");
                let stem = if clean_label.is_empty() {
                    format!("chunk_{idx:03}")
                } else {
                    format!("chunk_{idx:03}_{}", slugify(clean_label))
                };
                let display = if clean_label.is_empty() {
                    format!("Chunk {idx:03}")
                } else {
                    clean_label.to_string()
                };
                (idx, display, PathBuf::from(&manifest.folder_path), stem)
            }
            RecordingTarget::SingleVoiceover { title } => {
                let clean_title = title.as_deref().map(str::trim).unwrap_or("");
                // Millisecond resolution: two takes in the same second must
                // never share a stem (the old code truncated the previous take).
                let stamp = Utc::now().format("%Y%m%d_%H%M%S_%3f");
                let stem = if clean_title.is_empty() {
                    format!("vo_{stamp}")
                } else {
                    format!("{}_{stamp}", slugify(clean_title))
                };
                let display = if clean_title.is_empty() {
                    format!("Voiceover {stamp}")
                } else {
                    clean_title.to_string()
                };
                (0, display, singles_dir.clone(), stem)
            }
        };

        // Belt and braces: filesystem-level collision check on both the
        // processed and the raw backup file.
        let stem = unique_stem(&folder, &base_stem).map_err(StudioError::Message)?;
        let filename = format!("{stem}.wav");
        let processed_path = folder.join(&filename);
        let raw_backup_path = self
            .save_raw_backup
            .then(|| folder.join(format!("{stem}_raw.wav")));

        // Bounded lock-free ring (~341 ms @ 48 kHz) between DSP thread and blocking WAV writer
        let (disk_prod, disk_cons) = rtrb::RingBuffer::<DiskFrame>::new(DISK_RING_FRAMES);

        let dsp_tx = self.dsp_ctrl_tx.clone();
        // Two nested results: the blocking task itself, then the DSP handshake.
        let sample_rate: u32 = tokio::task::spawn_blocking(move || {
            let (sr_tx, sr_rx) = std_mpsc::sync_channel(1);
            dsp_tx
                .send(DspControlMsg::StartDiskCapture {
                    producer: disk_prod,
                    sample_rate_reply: sr_tx,
                })
                .map_err(|_| "DSP thread unavailable".to_string())?;
            sr_rx
                .recv()
                .map_err(|_| "DSP thread did not confirm sample rate".to_string())?
        })
        .await
        .map_err(|e| StudioError::Message(format!("DSP handshake task failed: {e}")))?
        .map_err(StudioError::Message)?;

        let proc_clone = processed_path.clone();
        let raw_clone = raw_backup_path.clone();
        let writer_task = tokio::task::spawn_blocking(move || {
            write_recording_blocking(&proc_clone, raw_clone.as_deref(), sample_rate, disk_cons)
        });

        let active_filename = filename.clone();
        self.state = SessionState::Recording(Box::new(ActiveCapture {
            target,
            record_id: next_record_id(),
            chunk_index,
            label_or_title,
            filename,
            processed_path,
            raw_backup_path,
            sample_rate,
            preset: self.dsp_params.preset_id,
            capture_drops_at_start: self.capture_drops.load(Ordering::Relaxed),
            disk_drops_at_start: self.disk_drops.load(Ordering::Relaxed),
            writer_task,
        }));

        Ok(active_filename)
    }

    async fn handle_stop(&mut self) -> Result<RecordingResult, StudioError> {
        let prev = std::mem::replace(&mut self.state, SessionState::Idle);
        let SessionState::Recording(session) = prev else {
            return Err(StudioError::NotRecording);
        };
        let ActiveCapture {
            target,
            record_id,
            chunk_index,
            label_or_title,
            filename,
            processed_path,
            raw_backup_path,
            sample_rate,
            preset,
            capture_drops_at_start,
            disk_drops_at_start,
            writer_task,
        } = *session;

        // Instruct DSP thread to drop its disk ring Producer so writer drains & finalizes WAV cleanly
        if self
            .dsp_ctrl_tx
            .send(DspControlMsg::StopDiskCapture)
            .is_err()
        {
            eprintln!("[studio] DSP thread unavailable while stopping capture");
        }

        let stats = match writer_task.await {
            Ok(Ok(stats)) => stats,
            Ok(Err(err)) => {
                remove_take_files(&processed_path, raw_backup_path.as_deref());
                return Err(StudioError::Message(err));
            }
            Err(join_err) => {
                remove_take_files(&processed_path, raw_backup_path.as_deref());
                return Err(StudioError::Message(format!(
                    "WAV writer panicked: {join_err}"
                )));
            }
        };

        let dropped_frames = self
            .disk_drops
            .load(Ordering::Relaxed)
            .saturating_sub(disk_drops_at_start)
            + self
                .capture_drops
                .load(Ordering::Relaxed)
                .saturating_sub(capture_drops_at_start);
        if dropped_frames > 0 {
            eprintln!(
                "[studio] {} frames ({:.1} ms) were dropped during {}",
                dropped_frames,
                dropped_frames as f64 * 1_000.0 / sample_rate.max(1) as f64,
                filename
            );
        }

        let now = Utc::now().to_rfc3339();
        let stored_path = processed_path.to_string_lossy().to_string();
        let stored_raw = raw_backup_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());

        match target {
            RecordingTarget::ProjectChunk { project_slug, .. } => {
                let mut manifest = load_project_manifest(&self.workspace_root, &project_slug)
                    .map_err(StudioError::Message)?;
                let chunk = ChunkRecord {
                    id: record_id,
                    index: chunk_index,
                    label: label_or_title,
                    filename,
                    path: stored_path,
                    raw_backup_path: stored_raw,
                    master: None,
                    sample_rate,
                    bit_depth: 24,
                    duration_sec: stats.duration_sec,
                    peak_dbfs: stats.peak_dbfs,
                    dropped_frames,
                    preset,
                    created_at: now.clone(),
                };
                manifest.chunks.push(chunk.clone());
                manifest.next_chunk_index =
                    manifest.next_chunk_index.max(chunk_index.saturating_add(1));
                manifest.updated_at = now;
                if let Err(err) = save_project_manifest(&self.workspace_root, &manifest) {
                    // Never leave an orphan WAV that no manifest points at.
                    remove_take_files(&processed_path, raw_backup_path.as_deref());
                    return Err(StudioError::Message(err));
                }
                Ok(RecordingResult::ProjectChunk {
                    project: manifest,
                    chunk,
                })
            }
            RecordingTarget::SingleVoiceover { .. } => {
                let record = SingleVoiceoverRecord {
                    id: record_id,
                    title: label_or_title,
                    filename,
                    path: stored_path,
                    raw_backup_path: stored_raw,
                    master: None,
                    sample_rate,
                    bit_depth: 24,
                    duration_sec: stats.duration_sec,
                    peak_dbfs: stats.peak_dbfs,
                    dropped_frames,
                    preset,
                    created_at: now,
                };
                let mut records =
                    load_single_voiceovers(&self.workspace_root).map_err(StudioError::Message)?;
                records.insert(0, record.clone());
                if let Err(err) = save_single_voiceovers(&self.workspace_root, &records) {
                    remove_take_files(&processed_path, raw_backup_path.as_deref());
                    return Err(StudioError::Message(err));
                }
                Ok(RecordingResult::SingleVoiceover { record })
            }
        }
    }
}

static RECORD_SEQ: AtomicU32 = AtomicU32::new(0);

/// Millisecond timestamp + process-local sequence: two takes can never share
/// an id, even when stopped within the same millisecond.
fn next_record_id() -> String {
    let ms = Utc::now().timestamp_millis();
    let seq = RECORD_SEQ.fetch_add(1, Ordering::Relaxed) % 1_000;
    format!("rec-{ms:013}-{seq:03}")
}

/// Finds a stem whose processed *and* raw backup paths are both free, so a new
/// take can never truncate an existing recording.
fn unique_stem(folder: &Path, base: &str) -> Result<String, String> {
    for attempt in 0..10_000u32 {
        let stem = if attempt == 0 {
            base.to_string()
        } else {
            format!("{base}-{attempt}")
        };
        let processed = folder.join(format!("{stem}.wav"));
        let raw = folder.join(format!("{stem}_raw.wav"));
        let (master, analysis) = crate::mastering::paths(&processed);
        if !processed.exists() && !raw.exists() && !master.exists() && !analysis.exists() {
            return Ok(stem);
        }
    }
    Err("Could not allocate a unique file name for this take.".to_string())
}

fn remove_take_files(processed: &Path, raw: Option<&Path>) {
    for path in std::iter::once(processed).chain(raw) {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("[studio] failed to remove {}: {err}", path.display()),
        }
    }
}
