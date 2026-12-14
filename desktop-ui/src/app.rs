use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use wasm_bindgen::JsCast;

use crate::components::audition_modal::AuditionModal;
use crate::components::eq_curve::EqCurveView;
use crate::components::sdui_controls::SduiSliderGrid;
use crate::components::share_modal::ShareModal;
use crate::models::{
    AuditionItem, DspParams, FinishedTake, InputDeviceInfo, MeterSnapshot, PlaybackItem,
    ProjectManifest, RecordingResult, RecordingTarget, SingleVoiceoverRecord, StudioSchema,
    WorkspaceState, format_duration, format_timer,
};
use crate::tauri::{
    ls_get, ls_set, tauri_invoke, tauri_invoke_bytes, tauri_invoke_unit, tauri_listen,
};

#[derive(Serialize)]
struct EmptyArgs {}

#[derive(Serialize)]
struct DispatchArgs<T: Serialize> {
    cmd: &'static str,
    args: T,
}

#[derive(Serialize)]
struct SelectProfileArgs<'a> {
    preset_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    close_rms: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ai_mix: Option<f32>,
}

#[derive(Serialize)]
struct AiMixArgs {
    ai_mix: f32,
}

#[derive(Serialize)]
struct SmartVolArgs<'a> {
    smart_volume: &'a str,
}

#[derive(Serialize)]
struct FieldArgs<'a> {
    field: &'a str,
    value: f32,
}

#[derive(Serialize)]
struct UpdateDspArgs<'a> {
    params: &'a DspParams,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceArg {
    device_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetMonitorArgs {
    enabled: bool,
    device_name: Option<String>,
}

#[derive(Serialize)]
struct EnabledArg {
    enabled: bool,
}

#[derive(Serialize)]
struct CreateProjectArgs {
    name: String,
    folder: Option<String>,
}

#[derive(Serialize)]
struct RootArg<'a> {
    root: &'a str,
}

#[derive(Serialize)]
struct PathArg<'a> {
    path: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteChunkArgs<'a> {
    project_slug: &'a str,
    chunk_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteSingleArgs<'a> {
    record_id: &'a str,
}

#[derive(Serialize)]
struct StartRecArgs {
    target: RecordingTarget,
}

#[derive(Serialize)]
struct MasterOptions {
    channel: String,
    markers: Vec<f64>,
    auto_cut: bool,
    pace: bool,
}

#[derive(Serialize)]
struct StopRecArgs {
    options: Option<MasterOptions>,
}

#[derive(Serialize)]
struct MicTestAction<'a> {
    action: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlayWavArgs<'a> {
    bytes: &'a [u8],
    device_name: Option<String>,
    loop_audio: bool,
    start_sec: f64,
}

fn draw_waveform(canvas_ref: &NodeRef<leptos::html::Canvas>, wave: &[f32], recording: bool) {
    let Some(canvas) = canvas_ref.get() else {
        return;
    };
    let Ok(Some(ctx_obj)) = canvas.get_context("2d") else {
        return;
    };
    let Ok(ctx) = ctx_obj.dyn_into::<web_sys::CanvasRenderingContext2d>() else {
        return;
    };
    let w = canvas.width() as f64;
    let h = canvas.height() as f64;
    ctx.clear_rect(0.0, 0.0, w, h);
    ctx.set_stroke_style_str(if recording { "#ff6677" } else { "#8cf2d4" });
    ctx.set_line_width(3.0);
    ctx.set_line_cap("round");
    let count = wave.len().max(1);
    let step = w / count as f64;
    for i in 0..count {
        let amp = wave.get(i).copied().unwrap_or(0.0).min(1.0) as f64;
        let bar = (amp * h * 0.9).max(3.0);
        let x = i as f64 * step + step * 0.5;
        ctx.begin_path();
        ctx.move_to(x, (h - bar) * 0.5);
        ctx.line_to(x, (h + bar) * 0.5);
        ctx.stroke();
    }
}

#[component]
pub fn App() -> impl IntoView {
    let schema = RwSignal::new(Option::<StudioSchema>::None);
    let mode = RwSignal::new(String::from("projects"));
    let workspace_root = RwSignal::new(String::new());
    let workspace_input = RwSignal::new(String::new());
    let projects = RwSignal::new(Vec::<ProjectManifest>::new());
    let singles = RwSignal::new(Vec::<SingleVoiceoverRecord>::new());
    let active_slug = RwSignal::new(Option::<String>::None);
    let dsp_params = RwSignal::new(DspParams::default());
    let save_raw_backup = RwSignal::new(true);

    let input_devices = RwSignal::new(Vec::<InputDeviceInfo>::new());
    let output_devices = RwSignal::new(Vec::<InputDeviceInfo>::new());
    let selected_mic = RwSignal::new(String::new());
    let selected_out = RwSignal::new(String::new());
    let actual_mic_name = RwSignal::new(String::new());
    let actual_sr = RwSignal::new(48_000_u32);

    let is_recording = RwSignal::new(false);
    let recording_busy = RwSignal::new(false);
    let testing = RwSignal::new(false);
    let test_busy = RwSignal::new(false);
    let monitoring = RwSignal::new(false);
    let virtual_mic_on = RwSignal::new(false);
    let tune_open = RwSignal::new(false);
    let share_open = RwSignal::new(false);
    let new_project_open = RwSignal::new(false);

    let new_project_name = RwSignal::new(String::new());
    let new_project_folder = RwSignal::new(String::new());
    let take_title = RwSignal::new(String::new());
    let pace_channel = RwSignal::new(String::from("clarity"));
    let auto_cut = RwSignal::new(true);
    let auto_pace = RwSignal::new(true);
    let markers = RwSignal::new(Vec::<f64>::new());
    let elapsed_sec = RwSignal::new(0.0_f64);

    let meter = RwSignal::new(MeterSnapshot::default());
    let status_message = RwSignal::new(String::new());
    let test_status = RwSignal::new(String::new());
    let monitor_route = RwSignal::new(String::new());
    let virtual_mic_route = RwSignal::new(String::new());
    let pace_readout = RwSignal::new(String::new());

    let audition_item = RwSignal::new(Option::<AuditionItem>::None);
    let playback_item = RwSignal::new(Option::<PlaybackItem>::None);
    let playback_raw = RwSignal::new(false);
    let playback_url = RwSignal::new(Option::<String>::None);
    let playback_bytes = RwSignal::new(Vec::<u8>::new());
    let custom_profile = RwSignal::new(Option::<DspParams>::None);

    let wave_canvas = NodeRef::<leptos::html::Canvas>::new();
    let preview_audio = NodeRef::<leptos::html::Audio>::new();

    let persist_profile = move |p: &DspParams| {
        if p.preset_id == "custom" {
            custom_profile.set(Some(p.clone()));
            if let Ok(json) = serde_json::to_string(p) {
                ls_set("deepvoice.custom.v1", &json);
            }
        }
        ls_set("deepvoice.profile", &p.preset_id);
        ls_set("deepvoice.ai", &p.ai_mix.to_string());
    };

    let close_player = move || {
        if let Some(el) = preview_audio.get() {
            let _ = el.pause();
        }
        spawn_local(async move {
            let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await;
        });
        if let Some(old) = playback_url.get_untracked() {
            let _ = web_sys::Url::revoke_object_url(&old);
            playback_url.set(None);
        }
        playback_bytes.set(Vec::new());
        playback_item.set(None);
    };

    let load_player_wav = move |path: String| {
        spawn_local(async move {
            match tauri_invoke_bytes("get_wav_preview", &PathArg { path: &path }).await {
                Ok(bytes) => {
                    let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await;
                    if let Some(old) = playback_url.get_untracked() {
                        let _ = web_sys::Url::revoke_object_url(&old);
                    }
                    let uint8 = js_sys::Uint8Array::from(bytes.as_slice());
                    let arr = js_sys::Array::of1(&uint8.buffer());
                    let opts = web_sys::BlobPropertyBag::new();
                    opts.set_type("audio/wav");
                    if let Ok(blob) =
                        web_sys::Blob::new_with_u8_array_sequence_and_options(&arr, &opts)
                        && let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob)
                    {
                        playback_bytes.set(bytes.clone());
                        playback_url.set(Some(url));
                        if let Some(el) = preview_audio.get() {
                            el.set_muted(true);
                            let _ = el.play();
                        }
                        let dev = {
                            let d = selected_out.get_untracked();
                            (!d.is_empty()).then_some(d)
                        };
                        let _ = tauri_invoke_unit(
                            "play_output_wav",
                            &PlayWavArgs {
                                bytes: &bytes,
                                device_name: dev,
                                loop_audio: false,
                                start_sec: 0.0,
                            },
                        )
                        .await;
                    }
                }
                Err(e) => status_message.set(format!("Preview error · {e}")),
            }
        });
    };

    let open_playback = move |item: PlaybackItem| {
        playback_raw.set(false);
        let p = item.processed_path.clone();
        playback_item.set(Some(item));
        load_player_wav(p);
    };

    let refresh_devices = move || {
        spawn_local(async move {
            if let Ok(ins) =
                tauri_invoke::<_, Vec<InputDeviceInfo>>("get_input_devices", &EmptyArgs {}).await
            {
                let chosen = ins
                    .iter()
                    .find(|d| d.name == selected_mic.get_untracked())
                    .or_else(|| ins.iter().find(|d| d.is_default))
                    .or_else(|| ins.first())
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                selected_mic.set(chosen);
                input_devices.set(ins);
            }
            if let Ok(outs) =
                tauri_invoke::<_, Vec<InputDeviceInfo>>("get_output_devices", &EmptyArgs {}).await
            {
                let saved_out = ls_get("deepvoice.out.v1").unwrap_or_default();
                let chosen = outs
                    .iter()
                    .find(|d| d.name == saved_out)
                    .or_else(|| outs.iter().find(|d| d.is_default))
                    .or_else(|| outs.first())
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                selected_out.set(chosen);
                output_devices.set(outs);
            }
        });
    };

    let connect_mic = move |requested: Option<String>| {
        spawn_local(async move {
            let req = requested.filter(|s| !s.is_empty());
            match tauri_invoke::<_, (String, u32)>(
                "select_input_device",
                &DeviceArg {
                    device_name: req.clone(),
                },
            )
            .await
            {
                Ok((name, sr)) => {
                    actual_mic_name.set(name.clone());
                    actual_sr.set(sr);
                    selected_mic.set(name.clone());
                    ls_set("deepvoice.mic.v1", &name);
                    if let Some(cal) = ls_get(&format!("deepvoice.focus.v1.{name}"))
                        .and_then(|s| s.parse::<f32>().ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        dsp_params.update(|p| p.close_rms = cal);
                        let p = dsp_params.get_untracked();
                        if let Ok(updated) =
                            tauri_invoke::<_, DspParams>("update_dsp_params", &UpdateDspArgs { params: &p }).await
                        {
                            dsp_params.set(updated);
                        }
                    }
                    status_message.set(format!("Input ready: {name} ({sr} Hz)"));
                }
                Err(e) => status_message.set(format!("Input error · {e}")),
            }
        });
    };

    let select_profile = move |preset_id: String, initial_ai: Option<f32>| {
        if preset_id == "custom" {
            if let Some(mut cp) = custom_profile.get_untracked() {
                let mic = selected_mic.get_untracked();
                if let Some(cal) = ls_get(&format!("deepvoice.focus.v1.{mic}"))
                    .and_then(|s| s.parse::<f32>().ok())
                {
                    cp.close_rms = cal;
                }
                if let Some(ai) = initial_ai {
                    cp.ai_mix = ai;
                }
                spawn_local(async move {
                    if let Ok(updated) =
                        tauri_invoke::<_, DspParams>("update_dsp_params", &UpdateDspArgs { params: &cp }).await
                    {
                        dsp_params.set(updated.clone());
                        persist_profile(&updated);
                    }
                });
            }
            return;
        }
        let mic = selected_mic.get_untracked();
        let cal = ls_get(&format!("deepvoice.focus.v1.{mic}"))
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0);
        spawn_local(async move {
            match tauri_invoke::<_, DspParams>(
                "dispatch_sdui_action",
                &DispatchArgs {
                    cmd: "select_profile",
                    args: SelectProfileArgs {
                        preset_id: &preset_id,
                        close_rms: cal,
                        ai_mix: initial_ai,
                    },
                },
            )
            .await
            {
                Ok(updated) => {
                    dsp_params.set(updated.clone());
                    persist_profile(&updated);
                    status_message.set("Profile applied · live monitor and next take".into());
                }
                Err(e) => status_message.set(format!("Profile error · {e}")),
            }
        });
    };

    // Bootstrap SDUI Schema, Workspace, Devices, and Tauri Event Listeners
    Effect::new(move |_| {
        spawn_local(async move {
            if let Ok(s) = tauri_invoke::<_, StudioSchema>("get_studio_schema", &EmptyArgs {}).await
            {
                schema.set(Some(s));
            }
            if let Ok(ws) =
                tauri_invoke::<_, WorkspaceState>("get_workspace_state", &EmptyArgs {}).await
            {
                workspace_root.set(ws.workspace_root.clone());
                workspace_input.set(ws.workspace_root);
                if let Some(first) = ws.projects.first() {
                    active_slug.set(Some(first.slug.clone()));
                    mode.set(String::from("projects"));
                } else if !ws.singles.is_empty() {
                    mode.set(String::from("single"));
                }
                projects.set(ws.projects);
                singles.set(ws.singles);
                dsp_params.set(ws.dsp_params);
                save_raw_backup.set(ws.save_raw_backup);
                is_recording.set(ws.is_recording);
            }
            if let Some(raw_custom) = ls_get("deepvoice.custom.v1")
                && let Ok(mut parsed) = serde_json::from_str::<DspParams>(&raw_custom)
            {
                parsed.preset_id = String::from("custom");
                parsed.bypass = false;
                custom_profile.set(Some(parsed));
            }
            refresh_devices();
            let saved_mic = ls_get("deepvoice.mic.v1");
            if let Some(m) = saved_mic {
                connect_mic(Some(m));
            }
            if let Some(saved_prof) = ls_get("deepvoice.profile") {
                select_profile(saved_prof, None);
            }
            if let Some(p) = ls_get("deepvoice.pace")
                && (p == "clarity" || p == "deep_voice" || p == "off")
            {
                pace_channel.set(p);
            }
            let _ = tauri_invoke_unit("mic_test", &MicTestAction { action: "end" }).await;

            let _ = tauri_listen::<MeterSnapshot, _>("meter-update", move |m| {
                actual_mic_name.set(m.device_name.clone());
                actual_sr.set(m.sample_rate);
                is_recording.set(m.is_recording);
                if m.is_recording {
                    elapsed_sec.set(m.elapsed_sec);
                }
                if let Some((_done, sec)) = m.mic_test {
                    test_status.set(format!("Speaking… {sec:.1} s · click Listen when done"));
                }
                draw_waveform(&wave_canvas, &m.waveform, m.is_recording);
                meter.set(m);
            })
            .await;

            let _ = tauri_listen::<String, _>("monitor-error", move |err| {
                monitoring.set(false);
                monitor_route.set(String::new());
                status_message.set(format!("Monitor stopped · {err}"));
            })
            .await;

            let _ = tauri_listen::<String, _>("virtual-mic-error", move |err| {
                virtual_mic_on.set(false);
                virtual_mic_route.set(String::new());
                status_message.set(format!("Virtual Mic stopped · {err}"));
            })
            .await;

            let _ = tauri_listen::<(), _>("workspace-updated", move |_| {
                spawn_local(async move {
                    if let Ok(ws) =
                        tauri_invoke::<_, WorkspaceState>("get_workspace_state", &EmptyArgs {}).await
                    {
                        projects.set(ws.projects);
                        singles.set(ws.singles);
                    }
                });
            })
            .await;
        });
    });

    let toggle_recording = move || {
        if recording_busy.get_untracked() || audition_item.get_untracked().is_some() || testing.get_untracked() {
            return;
        }
        recording_busy.set(true);
        if is_recording.get_untracked() {
            let chan = pace_channel.get_untracked();
            let opts = if chan == "off" {
                None
            } else {
                Some(MasterOptions {
                    channel: chan,
                    markers: markers.get_untracked(),
                    auto_cut: auto_cut.get_untracked(),
                    pace: auto_pace.get_untracked(),
                })
            };
            status_message.set(if opts.is_some() {
                "Saving studio take and preparing master…".into()
            } else {
                "Saving WAV…".into()
            });
            spawn_local(async move {
                match tauri_invoke::<_, FinishedTake>("stop_recording", &StopRecArgs { options: opts }).await {
                    Ok(fin) => {
                        is_recording.set(false);
                        take_title.set(String::new());
                        markers.set(Vec::new());
                        elapsed_sec.set(0.0);
                        match fin.take {
                            RecordingResult::ProjectChunk { project, chunk } => {
                                let slug = project.slug.clone();
                                projects.update(|list| {
                                    if let Some(slot) = list.iter_mut().find(|p| p.slug == slug) {
                                        *slot = project;
                                    }
                                });
                                status_message.set(format!(
                                    "Saved {} ({})",
                                    chunk.filename,
                                    format_duration(chunk.duration_sec)
                                ));
                            }
                            RecordingResult::SingleVoiceover { record } => {
                                status_message.set(format!(
                                    "Saved {} ({})",
                                    record.filename,
                                    format_duration(record.duration_sec)
                                ));
                                singles.update(|list| list.insert(0, record));
                            }
                        }
                        if let Some(w) = fin.warning {
                            status_message.set(format!("Studio saved · Master notice · {w}"));
                        }
                    }
                    Err(e) => {
                        is_recording.set(false);
                        status_message.set(format!("Stop error: {e}"));
                    }
                }
                recording_busy.set(false);
            });
        } else {
            let target = if mode.get_untracked() == "projects" {
                let Some(slug) = active_slug.get_untracked() else {
                    status_message.set("Create or select a project first.".into());
                    recording_busy.set(false);
                    return;
                };
                RecordingTarget::ProjectChunk {
                    project_slug: slug,
                    label: (!take_title.get_untracked().trim().is_empty())
                        .then(|| take_title.get_untracked().trim().to_string()),
                }
            } else {
                RecordingTarget::SingleVoiceover {
                    title: (!take_title.get_untracked().trim().is_empty())
                        .then(|| take_title.get_untracked().trim().to_string()),
                }
            };
            close_player();
            markers.set(Vec::new());
            pace_readout.set(String::new());
            spawn_local(async move {
                match tauri_invoke::<_, String>("start_recording", &StartRecArgs { target }).await {
                    Ok(name) => {
                        is_recording.set(true);
                        status_message.set(format!("Recording {name}"));
                    }
                    Err(e) => status_message.set(format!("Record error: {e}")),
                }
                recording_busy.set(false);
            });
        }
    };

    let toggle_test = move |action: &'static str| {
        if test_busy.get_untracked() || is_recording.get_untracked() {
            return;
        }
        test_busy.set(true);
        if action == "start" {
            close_player();
            if monitoring.get_untracked() {
                monitoring.set(false);
                monitor_route.set(String::new());
                spawn_local(async move {
                    let _ = tauri_invoke::<_, String>(
                        "set_monitor",
                        &SetMonitorArgs {
                            enabled: false,
                            device_name: None,
                        },
                    )
                    .await;
                });
            }
        }
        spawn_local(async move {
            match tauri_invoke::<_, Option<(f64, Option<f32>)>>("mic_test", &MicTestAction { action }).await {
                Ok(res) => {
                    testing.set(action == "start");
                    if action == "end" {
                        test_status.set(String::new());
                    }
                    if action == "listen" {
                        test_status.set(String::new());
                        if let Some((duration, reference)) = res {
                            audition_item.set(Some(AuditionItem {
                                test: true,
                                path: String::new(),
                                filename: String::from("Mic test"),
                                duration_sec: duration,
                                reference: reference.unwrap_or(0.0),
                                raw_backup_path: None,
                            }));
                        } else {
                            status_message.set("No samples received. Reconnect the mic.".into());
                        }
                    }
                }
                Err(e) => status_message.set(format!("Mic test · {e}")),
            }
            test_busy.set(false);
        });
    };

    let toggle_bypass = move || {
        spawn_local(async move {
            if let Ok(updated) = tauri_invoke::<_, DspParams>(
                "dispatch_sdui_action",
                &DispatchArgs {
                    cmd: "toggle_bypass",
                    args: EmptyArgs {},
                },
            )
            .await
            {
                dsp_params.set(updated);
            }
        });
    };

    let _ = window_event_listener(leptos::ev::keydown, move |ev: web_sys::KeyboardEvent| {
        if audition_item.get_untracked().is_some()
            || share_open.get_untracked()
            || ev.repeat()
            || ev.ctrl_key()
            || ev.meta_key()
            || ev.alt_key()
        {
            return;
        }
        let tag = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .map(|el| el.tag_name())
            .unwrap_or_default();
        if is_recording.get_untracked()
            && ev.code() == "KeyR"
            && tag != "INPUT"
            && tag != "TEXTAREA"
        {
            ev.prevent_default();
            markers.update(|m| m.push(elapsed_sec.get_untracked()));
            return;
        }
        if matches!(
            tag.as_str(),
            "AUDIO" | "BUTTON" | "INPUT" | "TEXTAREA" | "SELECT"
        ) {
            return;
        }
        if ev.code() == "Space" {
            ev.prevent_default();
            toggle_recording();
        } else if ev.key().eq_ignore_ascii_case("b") {
            toggle_bypass();
        }
    });

    let active_project = move || {
        let slug = active_slug.get()?;
        projects.get().into_iter().find(|p| p.slug == slug)
    };

    view! {
        <header class="topbar">
            <div class="brand">
                <svg width="30" height="30" viewBox="0 0 30 30" fill="none" aria-hidden="true">
                    <rect width="30" height="30" rx="9" fill="#8cf2d4"/>
                    <path d="M6 13v4m4-8v12m5-16v20m5-14v8m4-6v4" stroke="#0f2925" stroke-width="2.4" stroke-linecap="round"/>
                </svg>
                "DeepVoice " <span>"Studio"</span>
            </div>
            <div class="mode-switch">
                <button
                    id="tabSingle"
                    class:active=move || mode.get() == "single"
                    on:click=move |_| {
                        close_player();
                        mode.set(String::from("single"));
                    }
                >"Single"</button>
                <button
                    id="tabProjects"
                    class:active=move || mode.get() == "projects"
                    on:click=move |_| {
                        close_player();
                        mode.set(String::from("projects"));
                    }
                >"Project"</button>
            </div>
            <button id="shareOpenBtn" class="share-open" title="Create a secure phone link through Cloudflare" on:click=move |_| share_open.set(true)>"Phone QR"</button>
            <div class="mic-tools">
                <select
                    id="micSelect"
                    title="Input device (Microphone)"
                    prop:value=move || selected_mic.get()
                    on:change=move |ev| {
                        if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                            connect_mic(Some(sel.value()));
                        }
                    }
                >
                    {move || {
                        input_devices.get().into_iter().map(|d| {
                            let label = if d.is_default { format!("{} (Default)", d.name) } else { d.name.clone() };
                            view! { <option value=d.name>{label}</option> }
                        }).collect_view()
                    }}
                </select>
                <select
                    id="outSelect"
                    title="Output device (Monitor)"
                    prop:value=move || selected_out.get()
                    on:change=move |ev| {
                        if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                            let v = sel.value();
                            selected_out.set(v.clone());
                            ls_set("deepvoice.out.v1", &v);
                            if monitoring.get_untracked() {
                                let dev = (!v.is_empty()).then_some(v);
                                spawn_local(async move {
                                    let _ = tauri_invoke::<_, String>("set_monitor", &SetMonitorArgs { enabled: true, device_name: dev }).await;
                                });
                            }
                        }
                    }
                >
                    {move || {
                        output_devices.get().into_iter().map(|d| {
                            let label = if d.is_default { format!("{} (Default)", d.name) } else { d.name.clone() };
                            view! { <option value=d.name>{label}</option> }
                        }).collect_view()
                    }}
                </select>
                <button id="retryMic" title="Refresh and reconnect audio devices" on:click=move |_| {
                    refresh_devices();
                    connect_mic(Some(selected_mic.get_untracked()));
                }>"↻"</button>
            </div>
        </header>

        <main class="studio-main">
            <aside class="sidebar">
                <Show when=move || mode.get() == "projects">
                    <div id="projectsSidebar" class="sidebar-panel">
                        <div class="panel-header">
                            <span class="panel-title">"Projects"</span>
                            <button class="small-btn" on:click=move |_| new_project_open.update(|v| *v = !*v)>"+ New"</button>
                        </div>
                        <Show when=move || new_project_open.get()>
                            <div class="new-project-box">
                                <div class="new-project-row">
                                    <input
                                        type="text"
                                        placeholder="e.g. ep04-gpu-crisis"
                                        prop:value=move || new_project_name.get()
                                        on:input=move |ev| {
                                            if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                                new_project_name.set(i.value());
                                            }
                                        }
                                    />
                                    <button class="primary-small-btn" on:click=move |_| {
                                        let name = new_project_name.get_untracked().trim().to_string();
                                        if name.is_empty() { return; }
                                        let folder = {
                                            let f = new_project_folder.get_untracked().trim().to_string();
                                            (!f.is_empty()).then_some(f)
                                        };
                                        spawn_local(async move {
                                            match tauri_invoke::<_, ProjectManifest>("create_project", &CreateProjectArgs { name, folder }).await {
                                                Ok(proj) => {
                                                    let slug = proj.slug.clone();
                                                    status_message.set(format!("Created project: {}", proj.name));
                                                    projects.update(|list| list.insert(0, proj));
                                                    active_slug.set(Some(slug));
                                                    new_project_name.set(String::new());
                                                    new_project_folder.set(String::new());
                                                    new_project_open.set(false);
                                                }
                                                Err(e) => status_message.set(format!("Create project failed: {e}")),
                                            }
                                        });
                                    }>"Create"</button>
                                </div>
                                <div class="new-project-row">
                                    <input
                                        type="text"
                                        readonly=true
                                        placeholder="Default workspace folder"
                                        prop:value=move || new_project_folder.get()
                                    />
                                    <button type="button" on:click=move |_| {
                                        spawn_local(async move {
                                            if let Ok(Some(f)) = tauri_invoke::<_, Option<String>>("pick_folder", &EmptyArgs {}).await {
                                                new_project_folder.set(f);
                                            }
                                        });
                                    }>"Folder…"</button>
                                    <Show when=move || !new_project_folder.get().is_empty()>
                                        <button type="button" on:click=move |_| new_project_folder.set(String::new())>"×"</button>
                                    </Show>
                                </div>
                            </div>
                        </Show>
                        <div class="list-scroll">
                            {move || {
                                let cur = active_slug.get();
                                projects.get().into_iter().map(|p| {
                                    let is_act = cur.as_deref() == Some(&p.slug);
                                    let slug = p.slug.clone();
                                    view! {
                                        <div
                                            class="project-item"
                                            class:active=is_act
                                            on:click=move |_| {
                                                close_player();
                                                active_slug.set(Some(slug.clone()));
                                            }
                                        >
                                            <div class="item-title">{p.name}</div>
                                            <div class="item-meta">{format!("{} recordings", p.chunks.len())}</div>
                                        </div>
                                    }
                                }).collect_view()
                            }}
                        </div>
                    </div>
                </Show>

                <Show when=move || mode.get() == "single">
                    <div id="singleSidebar" class="sidebar-panel">
                        <div class="panel-header"><span class="panel-title">"Recent"</span></div>
                        <div class="list-scroll">
                            {move || {
                                singles.get().into_iter().map(|s| {
                                    let pb = PlaybackItem {
                                        title: s.title.clone(),
                                        processed_path: s.path.clone(),
                                        raw_backup_path: s.raw_backup_path.clone(),
                                    };
                                    view! {
                                        <div class="single-item" on:click=move |_| open_playback(pb.clone())>
                                            <div class="item-title">{s.title}</div>
                                            <div class="item-meta">{format_duration(s.duration_sec)}</div>
                                        </div>
                                    }
                                }).collect_view()
                            }}
                        </div>
                    </div>
                </Show>

                <div class="side-tools">
                    <button on:click=move |_| {
                        let path = workspace_root.get_untracked();
                        spawn_local(async move {
                            let _ = tauri_invoke_unit("open_in_folder", &PathArg { path: &path }).await;
                        });
                    }>"Open workspace ↗"</button>
                    <details>
                        <summary>"Settings"</summary>
                        <label>
                            <input
                                type="checkbox"
                                prop:checked=move || save_raw_backup.get()
                                on:change=move |ev| {
                                    if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        let enabled = i.checked();
                                        save_raw_backup.set(enabled);
                                        spawn_local(async move {
                                            let _ = tauri_invoke_unit("set_save_raw_backup", &EnabledArg { enabled }).await;
                                        });
                                    }
                                }
                            />
                            " Keep raw audio"
                        </label>
                        <div class="row">
                            <input
                                type="text"
                                title="Workspace folder"
                                prop:value=move || workspace_input.get()
                                on:input=move |ev| {
                                    if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        workspace_input.set(i.value());
                                    }
                                }
                            />
                            <button type="button" on:click=move |_| {
                                spawn_local(async move {
                                    if let Ok(Some(f)) = tauri_invoke::<_, Option<String>>("pick_folder", &EmptyArgs {}).await {
                                        workspace_input.set(f);
                                    }
                                });
                            }>"Browse…"</button>
                            <button on:click=move |_| {
                                let root = workspace_input.get_untracked().trim().to_string();
                                if root.is_empty() { return; }
                                spawn_local(async move {
                                    match tauri_invoke::<_, WorkspaceState>("set_workspace_root", &RootArg { root: &root }).await {
                                        Ok(ws) => {
                                            close_player();
                                            workspace_root.set(ws.workspace_root.clone());
                                            workspace_input.set(ws.workspace_root.clone());
                                            active_slug.set(ws.projects.first().map(|p| p.slug.clone()));
                                            projects.set(ws.projects);
                                            singles.set(ws.singles);
                                            status_message.set(format!("Workspace set -> {}", ws.workspace_root));
                                        }
                                        Err(e) => status_message.set(format!("Workspace error: {e}")),
                                    }
                                });
                            }>"Set"</button>
                        </div>
                        <span id="srBadge">{move || format!("{} Hz · 24-bit WAV", actual_sr.get())}</span>
                    </details>
                </div>
            </aside>

            <section class="deck-area">
                <div class="profile-bar">
                    <label>
                        "Voice profile "
                        <select
                            id="presetSelect"
                            class="select-input"
                            prop:value=move || dsp_params.get().preset_id
                            on:change=move |ev| {
                                if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                                    select_profile(sel.value(), None);
                                }
                            }
                        >
                            {move || {
                                schema.get().map(|s| {
                                    s.profiles.into_iter().map(|prof| {
                                        let disabled = prof.disabled && custom_profile.get().is_none();
                                        view! { <option value=prof.id disabled=disabled>{prof.label}</option> }
                                    }).collect_view()
                                })
                            }}
                        </select>
                    </label>
                    <label>
                        "AI cancellation "
                        <select
                            id="slAi"
                            prop:value=move || (dsp_params.get().ai_mix * 100.0).round().to_string()
                            prop:disabled=move || dsp_params.get().bypass
                            on:change=move |ev| {
                                if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok())
                                    && let Ok(pct) = sel.value().parse::<f32>()
                                {
                                    let ai_mix = pct / 100.0;
                                    spawn_local(async move {
                                        if let Ok(updated) = tauri_invoke::<_, DspParams>(
                                            "dispatch_sdui_action",
                                            &DispatchArgs { cmd: "set_ai_mix", args: AiMixArgs { ai_mix } },
                                        ).await {
                                            dsp_params.set(updated.clone());
                                            persist_profile(&updated);
                                        }
                                    });
                                }
                            }
                        >
                            {move || {
                                schema.get().map(|s| {
                                    s.ai_levels.into_iter().map(|lvl| {
                                        view! { <option value=lvl.value.to_string()>{lvl.label}</option> }
                                    }).collect_view()
                                })
                            }}
                        </select>
                    </label>
                    <label title="ASM Smart Volume target loudness">
                        "Smart Volume "
                        <select
                            id="smartVolumeSelect"
                            prop:value=move || dsp_params.get().smart_volume
                            prop:disabled=move || dsp_params.get().bypass
                            on:change=move |ev| {
                                if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                                    let v = sel.value();
                                    spawn_local(async move {
                                        if let Ok(updated) = tauri_invoke::<_, DspParams>(
                                            "dispatch_sdui_action",
                                            &DispatchArgs { cmd: "set_smart_volume", args: SmartVolArgs { smart_volume: &v } },
                                        ).await {
                                            dsp_params.set(updated.clone());
                                            persist_profile(&updated);
                                        }
                                    });
                                }
                            }
                        >
                            {move || {
                                schema.get().map(|s| {
                                    s.smart_volume_modes.into_iter().map(|m| {
                                        view! { <option value=m.id>{m.label}</option> }
                                    }).collect_view()
                                })
                            }}
                        </select>
                    </label>
                    <label>
                        "Pace "
                        <select
                            id="channel"
                            prop:value=move || pace_channel.get()
                            on:change=move |ev| {
                                if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                                    let v = sel.value();
                                    ls_set("deepvoice.pace", &v);
                                    pace_channel.set(v);
                                }
                            }
                        >
                            <option value="clarity">"150 WPM"</option>
                            <option value="deep_voice">"130 WPM"</option>
                            <option value="off">"Studio only"</option>
                        </select>
                    </label>
                    <button on:click=move |_| tune_open.update(|v| *v = !*v)>
                        {move || if tune_open.get() { "Tune ▴" } else { "Tune ▾" }}
                    </button>
                </div>

                <Show when=move || tune_open.get()>
                    <div class="tune-drawer">
                        <EqCurveView params=Signal::derive(move || dsp_params.get()) />
                        {move || {
                            let sliders = Signal::derive(move || schema.get().map(|s| s.sliders).unwrap_or_default());
                            view! {
                                <SduiSliderGrid
                                    sliders=sliders
                                    params=Signal::derive(move || dsp_params.get())
                                    on_change=Callback::new(move |(field, value): (String, f32)| {
                                        dsp_params.update(|p| {
                                            p.set_field(&field, value);
                                            p.preset_id = String::from("custom");
                                            p.bypass = false;
                                        });
                                        spawn_local(async move {
                                            if let Ok(updated) = tauri_invoke::<_, DspParams>(
                                                "dispatch_sdui_action",
                                                &DispatchArgs { cmd: "set_dsp_field", args: FieldArgs { field: &field, value } },
                                            ).await {
                                                dsp_params.set(updated.clone());
                                                persist_profile(&updated);
                                            }
                                        });
                                    })
                                />
                            }
                        }}
                        <div class="row stats" id="focusHint">
                            {move || {
                                let c = dsp_params.get().close_rms;
                                if c > 0.0 {
                                    format!("Voice Focus calibrated · {} dBFS. Lower Focus if words fade.", (20.0 * c.log10()).round())
                                } else {
                                    "Voice Focus adapts automatically. Test Mic learns your speaking level.".into()
                                }
                            }}
                        </div>
                        <div class="row settings-row">
                            <label><input type="checkbox" prop:checked=move || auto_cut.get() on:change=move |ev| {
                                if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) { auto_cut.set(i.checked()); }
                            }/>" Edit retakes"</label>
                            <label><input type="checkbox" prop:checked=move || auto_pace.get() on:change=move |ev| {
                                if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) { auto_pace.set(i.checked()); }
                            }/>" Auto pace"</label>
                            <button
                                id="bypassBtn"
                                class:bypassed=move || dsp_params.get().bypass
                                on:click=move |_| toggle_bypass()
                            >
                                {move || if dsp_params.get().bypass { "DSP: BYPASS" } else { "DSP: ON" }}
                            </button>
                        </div>
                        <div class="row stats">
                            <span>{move || {
                                let p = dsp_params.get();
                                if p.bypass { "Bypass" } else if p.ai_mix > 0.0 { "AI on" } else if meter.get().gate_open { "Gate open" } else { "Gate closed" }
                            }}</span>
                            <span>{move || format!("GR {:.1} dB", meter.get().gain_reduction_db)}</span>
                            <span>{move || format!("Peak {:.1} dBFS", meter.get().peak_dbfs)}</span>
                        </div>
                    </div>
                </Show>

                <section class="recorder-card">
                    <div class="row input-row">
                        <span id="liveDot" class="online" class:recording=move || is_recording.get()></span>
                        <span id="inputStatus">{move || {
                            let d = actual_mic_name.get();
                            if d.is_empty() { "Connecting…".into() } else { format!("{d} · {} Hz", actual_sr.get()) }
                        }}</span>
                        <span id="inputLevel">{move || format!("Mic {:.0} dBFS", meter.get().input_dbfs)}</span>
                        <span id="outputLevel">{move || format!("Out {:.0} dBFS", meter.get().peak_dbfs)}</span>
                        <span id="paceReadout">{move || pace_readout.get()}</span>
                        <span id="timerDisplay">{move || format_timer(elapsed_sec.get())}</span>
                    </div>
                    <canvas node_ref=wave_canvas id="waveCanvas" width="1200" height="128" aria-label="Processed output waveform"></canvas>
                    <div class="vu-track"><div id="vuFill" style:width=move || {
                        let pct = ((meter.get().peak_dbfs + 60.0) / 60.0 * 100.0).clamp(0.0, 100.0);
                        format!("{pct:.1}%")
                    }></div></div>
                    <div class="row take-row">
                        <span id="targetKicker">{move || if mode.get() == "projects" { "Project:" } else { "Single" }}</span>
                        <strong id="targetTitle">{move || if mode.get() == "projects" { active_project().map(|p| p.name).unwrap_or_default() } else { "Quick Take".into() }}</strong>
                        <input
                            id="takeLabelInput"
                            placeholder="Title (optional)"
                            prop:value=move || take_title.get()
                            on:input=move |ev| {
                                if let Some(i) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                    take_title.set(i.value());
                                }
                            }
                        />
                    </div>
                    <div class="row actions">
                        <button
                            id="testBtn"
                            disabled=move || test_busy.get() || is_recording.get()
                            on:click=move |_| toggle_test(if testing.get_untracked() { "listen" } else { "start" })
                        >{move || if testing.get() { "Listen" } else { "Test Mic" }}</button>
                        <Show when=move || testing.get()>
                            <button id="endTest" on:click=move |_| toggle_test("end")>"Cancel"</button>
                        </Show>
                        <button
                            id="monitorBtn"
                            aria-pressed=move || monitoring.get().to_string()
                            on:click=move |_| {
                                let next = !monitoring.get_untracked();
                                let dev = next.then(|| {
                                    let d = selected_out.get_untracked();
                                    (!d.is_empty()).then_some(d)
                                }).flatten();
                                spawn_local(async move {
                                    match tauri_invoke::<_, String>("set_monitor", &SetMonitorArgs { enabled: next, device_name: dev }).await {
                                        Ok(name) => {
                                            monitoring.set(next);
                                            monitor_route.set(if next { format!("Monitor -> {name}") } else { String::new() });
                                        }
                                        Err(e) => {
                                            monitoring.set(false);
                                            status_message.set(format!("Monitor · {e}"));
                                        }
                                    }
                                });
                            }
                        >
                            <span>"Live Monitor"</span><i></i>
                        </button>
                        <button
                            id="virtualMicBtn"
                            aria-pressed=move || virtual_mic_on.get().to_string()
                            on:click=move |_| {
                                let next = !virtual_mic_on.get_untracked();
                                spawn_local(async move {
                                    match tauri_invoke::<_, String>("set_virtual_mic", &EnabledArg { enabled: next }).await {
                                        Ok(name) => {
                                            virtual_mic_on.set(next);
                                            virtual_mic_route.set(if next { format!("Virtual Mic -> {name}") } else { String::new() });
                                        }
                                        Err(e) => {
                                            virtual_mic_on.set(false);
                                            status_message.set(format!("Virtual Mic · {e}"));
                                        }
                                    }
                                });
                            }
                        >
                            <span>"Virtual Mic"</span><i></i>
                        </button>
                        <button
                            id="recordBtn"
                            class:recording=move || is_recording.get()
                            disabled=move || recording_busy.get() || testing.get()
                            on:click=move |_| toggle_recording()
                        >
                            <span class="rec-circle"></span>
                            <span>{move || if is_recording.get() { "Stop" } else { "Record" }}</span>
                        </button>
                    </div>
                    <Show when=move || is_recording.get()>
                        <div class="row" id="restartBar">
                            <button on:click=move |_| markers.update(|m| m.push(elapsed_sec.get_untracked()))>"Retake · R"</button>
                            <button disabled=move || markers.get().is_empty() on:click=move |_| markers.update(|m| { m.pop(); })>"Undo"</button>
                            <span>{move || {
                                let c = markers.get().len();
                                if c > 0 { format!("{c} retake marks") } else { String::new() }
                            }}</span>
                        </div>
                    </Show>
                    <div class="feedback" role="status">
                        <span id="testStatus">{move || test_status.get()}</span>
                        <span id="monitorRoute">{move || monitor_route.get()}</span>
                        <span id="virtualMicRoute">{move || virtual_mic_route.get()}</span>
                        <span id="statusMessage">{move || status_message.get()}</span>
                    </div>
                </section>

                <Show when=move || playback_item.get().is_some()>
                    <div id="player" class="player">
                        <div class="player-info">
                            <strong id="previewLabel">{move || playback_item.get().map(|i| i.title).unwrap_or_default()}</strong>
                            <Show when=move || playback_item.get().is_some_and(|i| i.raw_backup_path.is_some())>
                                <button class="small-btn" on:click=move |_| {
                                    if let Some(pb) = playback_item.get_untracked() {
                                        let use_raw = !playback_raw.get_untracked();
                                        playback_raw.set(use_raw);
                                        let p = if use_raw { pb.raw_backup_path.unwrap_or(pb.processed_path) } else { pb.processed_path };
                                        load_player_wav(p);
                                    }
                                }>{move || if playback_raw.get() { "Switch to studio" } else { "Switch to raw" }}</button>
                            </Show>
                            <button class="small-btn" on:click=move |_| close_player()>"✕"</button>
                        </div>
                        <audio
                            node_ref=preview_audio
                            controls=true
                            prop:src=move || playback_url.get().unwrap_or_default()
                            on:pause=move |_| spawn_local(async move { let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await; })
                            on:ended=move |_| spawn_local(async move { let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await; })
                        ></audio>
                    </div>
                </Show>

                <section class="chunks-section">
                    <div class="panel-header">
                        <span>{move || if mode.get() == "projects" { "Recordings" } else { "Single Voiceovers" }}</span>
                        <button on:click=move |_| {
                            let path = if mode.get_untracked() == "projects" {
                                active_project().map(|p| p.folder_path).unwrap_or_else(|| workspace_root.get_untracked())
                            } else {
                                format!("{}/SingleVoiceovers", workspace_root.get_untracked())
                            };
                            spawn_local(async move {
                                let _ = tauri_invoke_unit("open_in_folder", &PathArg { path: &path }).await;
                            });
                        }>"Folder ↗"</button>
                    </div>
                    <div id="chunksList">
                        {move || {
                            if mode.get() == "projects" {
                                let Some(proj) = active_project() else {
                                    return view! { <p class="empty-state">"Create or select a project to view recordings."</p> }.into_any();
                                };
                                if proj.chunks.is_empty() {
                                    return view! { <p class="empty-state">"No recordings yet. Press Record to capture a studio take."</p> }.into_any();
                                }
                                let p_slug = proj.slug.clone();
                                proj.chunks.into_iter().rev().map(|c| {
                                    let pb = PlaybackItem {
                                        title: c.label.clone(),
                                        processed_path: c.path.clone(),
                                        raw_backup_path: c.raw_backup_path.clone(),
                                    };
                                    let aud = AuditionItem {
                                        test: false,
                                        path: c.raw_backup_path.clone().unwrap_or_else(|| c.path.clone()),
                                        filename: c.filename.clone(),
                                        duration_sec: c.duration_sec,
                                        reference: 0.0,
                                        raw_backup_path: c.raw_backup_path.clone(),
                                    };
                                    let dir_path = c.path.clone();
                                    let del_slug = p_slug.clone();
                                    let del_id = c.id.clone();
                                    view! {
                                        <div class="chunk-row">
                                            <div class="chunk-info">
                                                <div class="chunk-name">{c.label}</div>
                                                <div class="chunk-sub">{format!("{} · {} · Peak {:.1} dBFS", c.filename, format_duration(c.duration_sec), c.peak_dbfs)}</div>
                                            </div>
                                            <div class="chunk-actions">
                                                <button on:click=move |_| open_playback(pb.clone())>"Play"</button>
                                                <button class="chain-btn" on:click=move |_| audition_item.set(Some(aud.clone()))>"Studio…"</button>
                                                <button on:click=move |_| {
                                                    let p = dir_path.clone();
                                                    spawn_local(async move { let _ = tauri_invoke_unit("open_in_folder", &PathArg { path: &p }).await; });
                                                }>"Folder"</button>
                                                <button class="danger-btn" on:click=move |_| {
                                                    let s = del_slug.clone();
                                                    let id = del_id.clone();
                                                    spawn_local(async move {
                                                        if let Ok(updated) = tauri_invoke::<_, ProjectManifest>("delete_chunk", &DeleteChunkArgs { project_slug: &s, chunk_id: &id }).await {
                                                            projects.update(|list| {
                                                                if let Some(slot) = list.iter_mut().find(|p| p.slug == s) { *slot = updated; }
                                                            });
                                                        }
                                                    });
                                                }>"Delete"</button>
                                            </div>
                                        </div>
                                    }
                                }).collect_view().into_any()
                            } else {
                                let list = singles.get();
                                if list.is_empty() {
                                    return view! { <p class="empty-state">"No voiceovers yet."</p> }.into_any();
                                }
                                list.into_iter().map(|s| {
                                    let pb = PlaybackItem {
                                        title: s.title.clone(),
                                        processed_path: s.path.clone(),
                                        raw_backup_path: s.raw_backup_path.clone(),
                                    };
                                    let aud = AuditionItem {
                                        test: false,
                                        path: s.raw_backup_path.clone().unwrap_or_else(|| s.path.clone()),
                                        filename: s.filename.clone(),
                                        duration_sec: s.duration_sec,
                                        reference: 0.0,
                                        raw_backup_path: s.raw_backup_path.clone(),
                                    };
                                    let dir_path = s.path.clone();
                                    let del_id = s.id.clone();
                                    view! {
                                        <div class="chunk-row">
                                            <div class="chunk-info">
                                                <div class="chunk-name">{s.title}</div>
                                                <div class="chunk-sub">{format!("{} · {} · Peak {:.1} dBFS", s.filename, format_duration(s.duration_sec), s.peak_dbfs)}</div>
                                            </div>
                                            <div class="chunk-actions">
                                                <button on:click=move |_| open_playback(pb.clone())>"Play"</button>
                                                <button class="chain-btn" on:click=move |_| audition_item.set(Some(aud.clone()))>"Studio…"</button>
                                                <button on:click=move |_| {
                                                    let p = dir_path.clone();
                                                    spawn_local(async move { let _ = tauri_invoke_unit("open_in_folder", &PathArg { path: &p }).await; });
                                                }>"Folder"</button>
                                                <button class="danger-btn" on:click=move |_| {
                                                    let id = del_id.clone();
                                                    spawn_local(async move {
                                                        if let Ok(updated) = tauri_invoke::<_, Vec<SingleVoiceoverRecord>>("delete_single_voiceover", &DeleteSingleArgs { record_id: &id }).await {
                                                            singles.set(updated);
                                                        }
                                                    });
                                                }>"Delete"</button>
                                            </div>
                                        </div>
                                    }
                                }).collect_view().into_any()
                            }
                        }}
                    </div>
                </section>
            </section>
        </main>

        <AuditionModal
            item=audition_item
            schema=Signal::derive(move || schema.get())
            dsp_params=dsp_params
            selected_output=Signal::derive(move || selected_out.get())
            selected_mic=Signal::derive(move || selected_mic.get())
            on_apply_params=Callback::new(move |p: DspParams| {
                dsp_params.set(p.clone());
                persist_profile(&p);
            })
            on_status=Callback::new(move |msg: String| status_message.set(msg))
        />

        <ShareModal open=share_open />
    }
}
