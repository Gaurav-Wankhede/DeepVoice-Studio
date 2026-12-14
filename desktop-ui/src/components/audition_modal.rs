use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use wasm_bindgen::JsCast;

use crate::components::eq_curve::EqCurveView;
use crate::components::sdui_controls::SduiSliderGrid;
use crate::models::{AuditionItem, DspParams, StudioSchema};
use crate::tauri::{ls_set, tauri_invoke, tauri_invoke_bytes, tauri_invoke_unit};

#[derive(Serialize)]
struct PreviewTestArgs<'a> {
    params: &'a DspParams,
}

#[derive(Serialize)]
struct PreviewChainArgs<'a> {
    path: &'a str,
    params: &'a DspParams,
    start: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewProfileArgs<'a> {
    preset_id: &'a str,
}

#[derive(Serialize)]
struct ExportChainArgs<'a> {
    path: &'a str,
    params: &'a DspParams,
}

#[derive(Serialize)]
struct OpenFolderArgs<'a> {
    path: &'a str,
}

#[derive(Serialize)]
struct MicTestArgs<'a> {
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

#[derive(Serialize)]
struct UpdateDspArgs<'a> {
    params: &'a DspParams,
}

#[derive(Serialize)]
struct EmptyArgs {}

#[component]
pub fn AuditionModal(
    item: RwSignal<Option<AuditionItem>>,
    schema: Signal<Option<StudioSchema>>,
    dsp_params: RwSignal<DspParams>,
    selected_output: Signal<String>,
    selected_mic: Signal<String>,
    on_apply_params: Callback<DspParams>,
    on_status: Callback<String>,
) -> impl IntoView {
    let params = RwSignal::new(DspParams::default());
    let start_sec = RwSignal::new(0.0_f64);
    let message = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let export_path = RwSignal::new(Option::<String>::None);
    let audio_url = RwSignal::new(Option::<String>::None);
    let wav_bytes = RwSignal::new(Vec::<u8>::new());
    let gen_counter = RwSignal::new(0_u32);
    let audio_ref = NodeRef::<leptos::html::Audio>::new();

    let stop_playback = move || {
        spawn_local(async move {
            let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await;
        });
    };

    let trigger_render = move |reset_pos: bool| {
        let Some(cur_item) = item.get_untracked() else {
            return;
        };
        let mut p = params.get_untracked();
        if cur_item.reference > 0.0 {
            p.close_rms = cur_item.reference;
        }
        let next_gen = gen_counter.get_untracked().wrapping_add(1);
        gen_counter.set(next_gen);
        let st = start_sec.get_untracked();
        busy.set(true);
        message.set(String::from("Preparing in-memory preview…"));

        spawn_local(async move {
            let res = if cur_item.test {
                tauri_invoke_bytes("preview_test", &PreviewTestArgs { params: &p }).await
            } else {
                tauri_invoke_bytes(
                    "preview_chain",
                    &PreviewChainArgs {
                        path: &cur_item.path,
                        params: &p,
                        start: st,
                    },
                )
                .await
            };
            if gen_counter.get_untracked() != next_gen || item.get_untracked().is_none() {
                return;
            }
            match res {
                Ok(bytes) => {
                    let _ = tauri_invoke_unit("stop_output_wav", &EmptyArgs {}).await;
                    if let Some(old) = audio_url.get_untracked() {
                        let _ = web_sys::Url::revoke_object_url(&old);
                    }
                    let uint8 = js_sys::Uint8Array::from(bytes.as_slice());
                    let arr = js_sys::Array::of1(&uint8.buffer());
                    let opts = web_sys::BlobPropertyBag::new();
                    opts.set_type("audio/wav");
                    if let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence_and_options(&arr, &opts)
                        && let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob)
                    {
                        wav_bytes.set(bytes.clone());
                        audio_url.set(Some(url));
                        if let Some(el) = audio_ref.get() {
                            if reset_pos {
                                el.set_current_time(0.0);
                            }
                            el.set_muted(true);
                            let _ = el.play();
                        }
                        let dev = {
                            let d = selected_output.get_untracked();
                            (!d.is_empty()).then_some(d)
                        };
                        let _ = tauri_invoke_unit(
                            "play_output_wav",
                            &PlayWavArgs {
                                bytes: &bytes,
                                device_name: dev,
                                loop_audio: true,
                                start_sec: if reset_pos { 0.0 } else { st },
                            },
                        )
                        .await;
                    }
                    message.set(if cur_item.test {
                        "Loop preview".into()
                    } else {
                        "30 s preview · Original unchanged".into()
                    });
                    busy.set(false);
                }
                Err(e) => {
                    message.set(format!("Preview failed · {e}"));
                    busy.set(false);
                }
            }
        });
    };

    Effect::new(move |_| {
        if let Some(it) = item.get() {
            let mut p = dsp_params.get_untracked();
            if it.reference > 0.0 {
                p.close_rms = it.reference;
            }
            params.set(p);
            start_sec.set(0.0);
            export_path.set(None);
            trigger_render(true);
        }
    });

    let close_modal = move || {
        gen_counter.set(gen_counter.get_untracked().wrapping_add(1));
        if let Some(el) = audio_ref.get() {
            let _ = el.pause();
        }
        stop_playback();
        if let Some(old) = audio_url.get_untracked() {
            let _ = web_sys::Url::revoke_object_url(&old);
            audio_url.set(None);
        }
        if let Some(it) = item.get_untracked()
            && it.test
        {
            spawn_local(async move {
                let _ = tauri_invoke_unit("mic_test", &MicTestArgs { action: "end" }).await;
            });
        }
        item.set(None);
    };

    view! {
        <Show when=move || item.get().is_some()>
            <div class="modal-backdrop">
                <div class="modal-card">
                    <div class="player-info">
                        <h2 id="chainHeading">{move || if item.get().is_some_and(|i| i.test) { "Mic test" } else { "Voice preview" }}</h2>
                        <button class="ghost-btn" on:click=move |_| close_modal()>"Close ✕"</button>
                    </div>
                    <p>{move || {
                        item.get().map(|it| {
                            if it.test {
                                if it.reference > 0.0 {
                                    "Voice level measured · Use profile to save calibration".to_string()
                                } else {
                                    "Speak normally for 3–5 seconds to calibrate Voice Focus.".to_string()
                                }
                            } else if it.raw_backup_path.is_some() {
                                format!("{} · Original mic audio", it.filename)
                            } else {
                                format!("{} · Studio audio", it.filename)
                            }
                        }).unwrap_or_default()
                    }}</p>
                    <div class="pace-panel">
                        <select
                            class="select-input"
                            id="chainProfile"
                            aria-label="Preview profile"
                            prop:value=move || params.get().preset_id
                            on:change=move |ev| {
                                if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok()) {
                                    let preset_id = sel.value();
                                    spawn_local(async move {
                                        if let Ok(mut next) = tauri_invoke::<_, DspParams>("preview_profile", &PreviewProfileArgs { preset_id: &preset_id }).await {
                                            if let Some(it) = item.get_untracked()
                                                && it.reference > 0.0
                                            {
                                                next.close_rms = it.reference;
                                            }
                                            params.set(next);
                                            trigger_render(false);
                                        }
                                    });
                                }
                            }
                        >
                            {move || {
                                schema.get().map(|s| {
                                    s.profiles.into_iter().map(|prof| {
                                        view! {
                                            <option value=prof.id disabled=prof.disabled>{prof.label}</option>
                                        }
                                    }).collect_view()
                                })
                            }}
                        </select>
                        <label>
                            "AI cancellation "
                            <select
                                id="chainAi"
                                prop:value=move || (params.get().ai_mix * 100.0).round().to_string()
                                prop:disabled=move || params.get().bypass
                                on:change=move |ev| {
                                    if let Some(sel) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok())
                                        && let Ok(pct) = sel.value().parse::<f32>()
                                    {
                                        params.update(|p| p.ai_mix = pct / 100.0);
                                        trigger_render(false);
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
                        <Show when=move || !item.get().is_some_and(|i| i.test)>
                            <label id="chainOffset">
                                "Start at "
                                <input
                                    id="chainStart"
                                    type="number"
                                    min="0"
                                    step="1"
                                    prop:max=move || item.get().map(|i| i.duration_sec.ceil().max(1.0) as i32).unwrap_or(0).to_string()
                                    prop:value=move || start_sec.get().to_string()
                                    on:change=move |ev| {
                                        if let Some(inp) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
                                            && let Ok(v) = inp.value().parse::<f64>()
                                        {
                                            start_sec.set(v.max(0.0));
                                            trigger_render(true);
                                        }
                                    }
                                />
                                " s"
                            </label>
                        </Show>
                        <label>
                            <input
                                type="checkbox"
                                prop:checked=move || params.get().bypass
                                on:change=move |ev| {
                                    if let Some(inp) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        params.update(|p| p.bypass = inp.checked());
                                        trigger_render(false);
                                    }
                                }
                            />
                            " Bypass"
                        </label>
                    </div>
                    <audio
                        node_ref=audio_ref
                        controls=true
                        loop=true
                        prop:src=move || audio_url.get().unwrap_or_default()
                        on:play=move |_| {
                            let bytes = wav_bytes.get_untracked();
                            if !bytes.is_empty() {
                                let dev = {
                                    let d = selected_output.get_untracked();
                                    (!d.is_empty()).then_some(d)
                                };
                                spawn_local(async move {
                                    let _ = tauri_invoke_unit(
                                        "play_output_wav",
                                        &PlayWavArgs {
                                            bytes: &bytes,
                                            device_name: dev,
                                            loop_audio: true,
                                            start_sec: 0.0,
                                        },
                                    )
                                    .await;
                                });
                            }
                        }
                        on:pause=move |_| stop_playback()
                        on:ended=move |_| stop_playback()
                    ></audio>
                    <details>
                        <summary>"Tune & EQ Curve"</summary>
                        <EqCurveView params=Signal::derive(move || params.get()) />
                        {move || {
                            let sliders = Signal::derive(move || schema.get().map(|s| s.sliders).unwrap_or_default());
                            view! {
                                <SduiSliderGrid
                                    sliders=sliders
                                    params=Signal::derive(move || params.get())
                                    on_change=Callback::new(move |(field, val): (String, f32)| {
                                        params.update(|p| {
                                            p.set_field(&field, val);
                                            p.preset_id = String::from("custom");
                                            p.bypass = false;
                                        });
                                        trigger_render(false);
                                    })
                                />
                            }
                        }}
                    </details>
                    <p role="status">{move || message.get()}</p>
                    <div class="pace-panel">
                        <button
                            id="chainUse"
                            class="small-btn"
                            disabled=move || busy.get()
                            on:click=move |_| {
                                let mut p = params.get_untracked();
                                p.bypass = false;
                                let it = item.get_untracked();
                                let mic = selected_mic.get_untracked();
                                spawn_local(async move {
                                    match tauri_invoke::<_, DspParams>("update_dsp_params", &UpdateDspArgs { params: &p }).await {
                                        Ok(updated) => {
                                            if let Some(aud) = it
                                                && aud.test
                                                && aud.reference > 0.0
                                                && !mic.is_empty()
                                            {
                                                ls_set(&format!("deepvoice.focus.v1.{mic}"), &aud.reference.to_string());
                                            }
                                            on_apply_params.run(updated);
                                            on_status.run("Profile calibrated & applied".into());
                                            close_modal();
                                        }
                                        Err(e) => message.set(format!("Apply failed · {e}")),
                                    }
                                });
                            }
                        >"Use profile"</button>
                        <Show when=move || !item.get().is_some_and(|i| i.test)>
                            <button
                                class="small-btn"
                                disabled=move || busy.get()
                                on:click=move |_| {
                                    if let Some(it) = item.get_untracked() {
                                        let p = params.get_untracked();
                                        busy.set(true);
                                        message.set("Exporting WAV…".into());
                                        spawn_local(async move {
                                            match tauri_invoke::<_, String>("export_chain", &ExportChainArgs { path: &it.path, params: &p }).await {
                                                Ok(path) => {
                                                    export_path.set(Some(path));
                                                    message.set("Exported full WAV cleanly".into());
                                                }
                                                Err(e) => message.set(format!("Export failed · {e}")),
                                            }
                                            busy.set(false);
                                        });
                                    }
                                }
                            >"Export full WAV"</button>
                        </Show>
                        <Show when=move || export_path.get().is_some()>
                            <button
                                class="small-btn"
                                on:click=move |_| {
                                    if let Some(path) = export_path.get_untracked() {
                                        spawn_local(async move {
                                            let _ = tauri_invoke_unit("open_in_folder", &OpenFolderArgs { path: &path }).await;
                                        });
                                    }
                                }
                            >"Show export"</button>
                        </Show>
                    </div>
                </div>
            </div>
        </Show>
    }
}
