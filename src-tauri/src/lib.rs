pub mod actor;
pub mod audio;
pub mod dsp;
mod mastering;
pub mod project;
pub mod sdui;
mod sharing;

use std::path::PathBuf;
use std::time::Duration;

use tauri::{Emitter, Manager, State};

use crate::actor::studio_actor::{RecordingResult, RecordingTarget, StudioHandle, WorkspaceState};
use crate::audio::engine::{
    InputDeviceInfo, list_input_devices, list_output_devices, spawn_audio_engine,
};
use crate::audio::wav_writer::read_wav_as_16bit_preview;
use crate::dsp::chain::{DspParams, PresetId};
use crate::project::{
    ProjectManifest, SingleVoiceoverRecord, open_folder_native, resolve_workspace_path,
};

use crate::audio::engine::{CaptureSupervisorCmd, DspControlMsg, TestAction};

struct AppState {
    clip: std::sync::Mutex<Option<std::sync::Arc<crate::audio::engine::TestClip>>>,
    dsp: std::sync::mpsc::SyncSender<DspControlMsg>,
    capture: std::sync::mpsc::SyncSender<CaptureSupervisorCmd>,
    studio: StudioHandle,
    share: sharing::LocalShare,
}

#[tauri::command]
async fn start_local_share(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<sharing::ShareStatus, String> {
    let root = state
        .studio
        .workspace_root()
        .await
        .map_err(|e| e.to_string())?;
    let on_upload = std::sync::Arc::new(move || {
        let _ = app.emit("workspace-updated", ());
    });
    state.share.start(&root, Some(on_upload)).await
}

#[tauri::command]
fn local_share_status(state: State<'_, AppState>) -> Result<sharing::ShareStatus, String> {
    state.share.status()
}

#[tauri::command]
fn stop_local_share(state: State<'_, AppState>) -> Result<(), String> {
    state.share.stop()
}

#[tauri::command]
fn revoke_shared_device(fingerprint: String, state: State<'_, AppState>) -> Result<bool, String> {
    state.share.revoke(&fingerprint)
}

#[tauri::command]
async fn get_workspace_state(state: State<'_, AppState>) -> Result<WorkspaceState, String> {
    state.studio.get_state().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_workspace_root(
    root: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceState, String> {
    state.share.stop()?;
    state
        .studio
        .set_workspace_root(&PathBuf::from(root))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_save_raw_backup(enabled: bool, state: State<'_, AppState>) -> Result<(), String> {
    state
        .studio
        .set_save_raw_backup(enabled)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn mic_test(
    action: TestAction,
    state: State<'_, AppState>,
) -> Result<Option<(f64, Option<f32>)>, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    state
        .dsp
        .try_send(DspControlMsg::MicTest(action, reply))
        .map_err(|e| e.to_string())?;
    let clip = result.await.map_err(|e| e.to_string())??;
    let duration = clip.as_ref().map(|(samples, rate)| {
        (
            samples.len() as f64 / f64::from(*rate),
            dsp::focus::reference(samples, *rate),
        )
    });
    *state.clip.lock().map_err(|e| e.to_string())? = clip.map(std::sync::Arc::new);
    Ok(duration)
}

#[tauri::command]
async fn preview_test(
    params: DspParams,
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let clip = state
        .clip
        .lock()
        .map_err(|e| e.to_string())?
        .clone()
        .ok_or("Record a mic test first")?;
    tokio::task::spawn_blocking(move || {
        audio::revoice::test_preview(&clip.0, clip.1, params)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_monitor(
    enabled: bool,
    device_name: Option<String>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    let failure = Box::new(move |message: String| {
        let _ = app.emit("monitor-error", message);
    });
    state
        .capture
        .try_send(CaptureSupervisorCmd::Monitor {
            enabled,
            device_name,
            failure,
            reply,
        })
        .map_err(|e| format!("Monitor control unavailable {e}"))?;
    result.await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_virtual_mic(
    enabled: bool,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    let failure = Box::new(move |message: String| {
        let _ = app.emit("virtual-mic-error", message);
    });
    state
        .capture
        .try_send(CaptureSupervisorCmd::VirtualMic {
            enabled,
            failure,
            reply,
        })
        .map_err(|e| format!("Virtual mic control unavailable {e}"))?;
    result.await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn play_output_wav(
    bytes: Vec<u8>,
    device_name: Option<String>,
    loop_audio: bool,
    start_sec: f64,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let (samples, rate) = tokio::task::spawn_blocking(move || audio::monitor::decode_wav(&bytes))
        .await
        .map_err(|e| e.to_string())??;
    let (reply, result) = tokio::sync::oneshot::channel();
    let failure = Box::new(move |message: String| {
        let _ = app.emit("monitor-error", message);
    });
    state
        .capture
        .try_send(CaptureSupervisorCmd::PlayWav {
            samples,
            rate,
            device_name,
            loop_audio,
            start_sec,
            failure,
            reply,
        })
        .map_err(|e| format!("Audio playback unavailable {e}"))?;
    result.await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stop_output_wav(state: State<'_, AppState>) -> Result<(), String> {
    state
        .capture
        .try_send(CaptureSupervisorCmd::StopWav)
        .map_err(|e| format!("Audio playback unavailable {e}"))
}

#[tauri::command]
async fn get_input_devices() -> Result<Vec<InputDeviceInfo>, String> {
    tokio::task::spawn_blocking(list_input_devices)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_output_devices() -> Result<Vec<InputDeviceInfo>, String> {
    tokio::task::spawn_blocking(list_output_devices)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn select_input_device(
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<(String, u32), String> {
    state
        .studio
        .switch_input_device(device_name)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn apply_preset(
    preset_id: PresetId,
    state: State<'_, AppState>,
) -> Result<DspParams, String> {
    let params = DspParams::from_preset(preset_id);
    state
        .studio
        .update_dsp_params(params)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_studio_schema() -> sdui::schema::StudioSchema {
    sdui::schema::build_studio_schema()
}

#[tauri::command]
fn get_eq_curve(params: DspParams, sample_rate: Option<f32>) -> Vec<dsp::sonar_eq::EqCurvePoint> {
    dsp::chain::DeepVoiceChain::preview_eq_curve(sample_rate.unwrap_or(48_000.0), &params)
}

#[tauri::command]
async fn dispatch_sdui_action(
    cmd: String,
    args: serde_json::Value,
    state: State<'_, AppState>,
) -> Result<DspParams, String> {
    sdui::dispatch::dispatch(&cmd, args, &state.studio).await
}

#[tauri::command]
async fn update_dsp_params(
    params: DspParams,
    state: State<'_, AppState>,
) -> Result<DspParams, String> {
    state
        .studio
        .update_dsp_params(params)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn create_project(
    name: String,
    folder: Option<String>,
    state: State<'_, AppState>,
) -> Result<ProjectManifest, String> {
    state
        .studio
        .create_project(name, folder)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_folder() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(|| {
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("osascript")
                .args([
                    "-e",
                    r#"POSIX path of (choose folder with prompt "Select project folder")"#,
                ])
                .output()
                .map_err(|e| format!("Folder picker unavailable: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                if err.contains("User canceled") || err.contains("-128") {
                    return Ok(None);
                }
                return Err(err.trim().to_string());
            }
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok((!path.is_empty()).then_some(path))
        }
        #[cfg(target_os = "linux")]
        {
            let out = std::process::Command::new("zenity")
                .args([
                    "--file-selection",
                    "--directory",
                    "--title=Select project folder",
                ])
                .output()
                .or_else(|_| {
                    std::process::Command::new("kdialog")
                        .args(["--getexistingdirectory", "."])
                        .output()
                })
                .map_err(|e| format!("Install zenity or kdialog to browse folders: {e}"))?;
            if !out.status.success() {
                return Ok(None);
            }
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok((!path.is_empty()).then_some(path))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Err("Folder picker is not supported on this platform".to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_chunk(
    project_slug: String,
    chunk_id: String,
    state: State<'_, AppState>,
) -> Result<ProjectManifest, String> {
    state
        .studio
        .delete_chunk(project_slug, chunk_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_single_voiceover(
    record_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<SingleVoiceoverRecord>, String> {
    state
        .studio
        .delete_single(record_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_recording(
    target: RecordingTarget,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state
        .studio
        .start_recording(target)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn live_pace(state: State<'_, AppState>) -> Result<f64, String> {
    let (reply, result) = tokio::sync::oneshot::channel();
    let capacity = state.studio.subscribe_meters().borrow().sample_rate as usize * 12;
    state
        .dsp
        .try_send(DspControlMsg::Recent(Vec::with_capacity(capacity), reply))
        .map_err(|e| e.to_string())?;
    let (samples, rate) = result
        .await
        .map_err(|e| e.to_string())?
        .ok_or("No active take")?;
    tokio::task::spawn_blocking(move || mastering::live(samples, rate).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
struct FinishedTake {
    take: RecordingResult,
    warning: Option<String>,
}

#[tauri::command]
async fn stop_recording(
    options: Option<mastering::Options>,
    state: State<'_, AppState>,
) -> Result<FinishedTake, String> {
    // The original is already finalized and indexed before running external tools.
    let mut take = state
        .studio
        .stop_recording()
        .await
        .map_err(|e| e.to_string())?;
    let mut warning = None;
    if let Some(options) = options {
        let (path, id) = match &take {
            RecordingResult::ProjectChunk { chunk, .. } => (chunk.path.clone(), chunk.id.clone()),
            RecordingResult::SingleVoiceover { record } => (record.path.clone(), record.id.clone()),
        };
        let result = tokio::task::spawn_blocking(move || {
            mastering::master(std::path::Path::new(&path), id, options).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match result {
            Ok(summary) => match &mut take {
                RecordingResult::ProjectChunk { chunk, project } => {
                    chunk.master = Some(summary);
                    if let Some(saved) = project.chunks.iter_mut().find(|c| c.id == chunk.id) {
                        saved.master = chunk.master.clone();
                    }
                }
                RecordingResult::SingleVoiceover { record } => record.master = Some(summary),
            },
            Err(err) => warning = Some(err),
        }
    }
    Ok(FinishedTake { take, warning })
}

#[tauri::command]
async fn open_in_folder(path: String, state: State<'_, AppState>) -> Result<(), String> {
    let root = state
        .studio
        .workspace_root()
        .await
        .map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let target = resolve_workspace_path(&root, &path)?;
        open_folder_native(&target)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn preview_profile(preset_id: PresetId) -> DspParams {
    DspParams::from_preset(preset_id)
}

#[tauri::command]
async fn preview_chain(
    path: String,
    params: DspParams,
    start: f64,
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let root = state
        .studio
        .workspace_root()
        .await
        .map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let file = resolve_workspace_path(&root, &path)?;
        audio::revoice::preview(&file, params, start)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn export_chain(
    path: String,
    params: DspParams,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let root = state
        .studio
        .workspace_root()
        .await
        .map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let file = resolve_workspace_path(&root, &path)?;
        audio::revoice::export(&root, &file, params).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_wav_preview(
    path: String,
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let root = state
        .studio
        .workspace_root()
        .await
        .map_err(|e| e.to_string())?;
    let bytes = tokio::task::spawn_blocking(move || {
        let target = resolve_workspace_path(&root, &path)?;
        read_wav_as_16bit_preview(&target)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let result = tauri::Builder::default()
        // Tauri 3.0 explicit webview runtime selection (remove this line if using Tauri 2.x stable)
        .runtime(tauri_runtime_wry::Wry::default())
        .setup(|app| {
            let initial_params = DspParams::default();
            let audio_handles = spawn_audio_engine(initial_params)
                .map_err(|e| format!("Audio engine failed to start: {e}"))?;
            let dsp = audio_handles.dsp_ctrl_tx.clone();
            let capture = audio_handles.capture_cmd_tx.clone();
            let studio = StudioHandle::spawn(audio_handles, initial_params);
            let mut meter_rx = studio.subscribe_meters();
            app.manage(AppState {
                studio,
                capture,
                dsp,
                clip: Default::default(),
                share: sharing::LocalShare::default(),
            });

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(33));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    ticker.tick().await;
                    match meter_rx.has_changed() {
                        Ok(true) => {
                            let snapshot = meter_rx.borrow_and_update().clone();
                            if let Err(err) = app_handle.emit("meter-update", &snapshot) {
                                // The webview is gone (app closing): stop the loop
                                // instead of spinning on a dead channel.
                                eprintln!("[app] meter emit stopped: {err}");
                                break;
                            }
                        }
                        Ok(false) => {}
                        Err(_) => {
                            // The audio engine was shut down; nothing left to emit.
                            break;
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_workspace_state,
            start_local_share,
            local_share_status,
            stop_local_share,
            revoke_shared_device,
            set_workspace_root,
            set_save_raw_backup,
            get_input_devices,
            get_output_devices,
            set_monitor,
            set_virtual_mic,
            play_output_wav,
            stop_output_wav,
            mic_test,
            preview_test,
            select_input_device,
            apply_preset,
            update_dsp_params,
            get_studio_schema,
            get_eq_curve,
            dispatch_sdui_action,
            create_project,
            pick_folder,
            delete_chunk,
            delete_single_voiceover,
            start_recording,
            stop_recording,
            live_pace,
            open_in_folder,
            get_wav_preview,
            preview_profile,
            preview_chain,
            export_chain,
        ])
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|handle, event| {
                if matches!(event, tauri::RunEvent::Exit)
                    && let Some(state) = handle.try_state::<AppState>()
                {
                    let _ = state.share.stop();
                }
            });
        });

    if let Err(err) = result {
        eprintln!("[app] DeepVoice Studio terminated with an error: {err}");
        std::process::exit(1);
    }
}
