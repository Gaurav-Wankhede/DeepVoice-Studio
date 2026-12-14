use gloo_net::http::Request;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Url};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = deepvoiceRecorder, catch)]
    async fn start() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = deepvoiceRecorder)]
    fn pause();
    #[wasm_bindgen(js_namespace = deepvoiceRecorder)]
    fn resume();
    #[wasm_bindgen(js_namespace = deepvoiceRecorder)]
    fn cancel();
    #[wasm_bindgen(js_namespace = deepvoiceRecorder, catch)]
    fn stop() -> Result<js_sys::Uint8Array, JsValue>;
    #[wasm_bindgen(js_namespace = deepvoiceRecorder)]
    fn level() -> f64;
    #[wasm_bindgen(js_namespace = deepvoiceRecorder)]
    fn elapsedSec() -> f64;
}

const PAIRING_KEY: &str = "deepvoice-pairing-v1";
const DEVICE_KEY: &str = "deepvoice-device-id-v1";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    address: String,
    device_name: String,
    fingerprint: String,
    access_token: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Voice {
    id: String,
    title: String,
    file_name: String,
    duration_sec: f64,
}

fn window() -> Result<web_sys::Window, String> {
    web_sys::window().ok_or_else(|| "This browser window is unavailable".into())
}

fn browser_origin() -> Result<String, String> {
    window()?
        .location()
        .origin()
        .map_err(|_| "Could not read the desktop Wi-Fi address".into())
}

fn stored_pairing() -> Result<Option<Connection>, String> {
    let Some(value) = window()?
        .local_storage()
        .map_err(|_| "Browser storage is unavailable".to_string())?
        .and_then(|storage| storage.get_item(PAIRING_KEY).ok().flatten())
    else {
        return Ok(None);
    };
    serde_json::from_str(&value)
        .map(Some)
        .map_err(|e| format!("Saved connection is invalid: {e}"))
}

fn save_pairing(pairing: &Connection) -> Result<(), String> {
    let storage = window()?
        .local_storage()
        .map_err(|_| "Browser storage is unavailable".to_string())?
        .ok_or("Browser storage is disabled")?;
    storage
        .set_item(
            PAIRING_KEY,
            &serde_json::to_string(pairing).map_err(|e| e.to_string())?,
        )
        .map_err(|_| "Could not save this device's connection".into())
}

fn device_id() -> Result<[u8; 32], String> {
    let storage = window()?
        .local_storage()
        .map_err(|_| "Browser storage is unavailable".to_string())?
        .ok_or("Browser storage is disabled")?;
    if let Some(encoded) = storage.get_item(DEVICE_KEY).ok().flatten() {
        if encoded.len() != 64 || !encoded.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Saved device ID is invalid".into());
        }
        let bytes = encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                let pair = std::str::from_utf8(pair).map_err(|_| "Saved device ID is invalid")?;
                u8::from_str_radix(pair, 16).map_err(|_| "Saved device ID is invalid")
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        return bytes
            .try_into()
            .map_err(|_| "Saved device ID is invalid".to_string());
    }
    let mut bytes = [0u8; 32];
    window()?
        .crypto()
        .map_err(|_| "Secure browser randomness is unavailable".to_string())?
        .get_random_values_with_u8_array(&mut bytes)
        .map_err(|_| "Could not create a secure device ID".to_string())?;
    let encoded = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    storage
        .set_item(DEVICE_KEY, &encoded)
        .map_err(|_| "Could not store this browser installation ID".to_string())?;
    Ok(bytes)
}

async fn pair(token: &str) -> Result<Connection, String> {
    let id = device_id()?;
    let device_name = "DeepVoice PWA";
    let response = Request::post(&format!("{}/api/pair", browser_origin()?))
        .json(&json!({
            "pairToken": token,
            "deviceId": id.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "deviceName": device_name,
        }))
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| format!("Could not reach the desktop on this Wi-Fi: {e}"))?;
    if !response.ok() {
        return Err(response.text().await.unwrap_or_default());
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PairResponse {
        fingerprint: String,
        access_token: String,
        device_name: String,
    }
    let paired: PairResponse = response.json().await.map_err(|e| e.to_string())?;
    let connection = Connection {
        address: browser_origin()?,
        device_name: paired.device_name,
        fingerprint: paired.fingerprint,
        access_token: paired.access_token,
    };
    save_pairing(&connection)?;
    if let Ok(location) =
        window().and_then(|window| window.location().href().map_err(|e| format!("{e:?}")))
        && let Ok(url) = Url::new(&location)
    {
        url.search_params().delete("pair");
        if let Ok(history) =
            window().and_then(|window| window.history().map_err(|e| format!("{e:?}")))
        {
            let _ =
                history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url.href()));
        }
    }
    Ok(connection)
}

async fn list_voices(connection: &Connection) -> Result<Vec<Voice>, String> {
    let response = Request::get(&format!("{}/api/voices", connection.address))
        .header(
            "Authorization",
            &format!("Bearer {}", connection.access_token),
        )
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(format!(
            "Desktop returned {}. Scan its current QR code to reconnect.",
            response.status()
        ));
    }
    response.json().await.map_err(|e| e.to_string())
}

async fn play_voice(connection: &Connection, id: &str) -> Result<String, String> {
    let response = Request::get(&format!("{}/api/voice/{id}", connection.address))
        .header(
            "Authorization",
            &format!("Bearer {}", connection.access_token),
        )
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.ok() {
        return Err(format!(
            "Desktop returned {} while loading this voiceover",
            response.status()
        ));
    }
    let bytes = response.binary().await.map_err(|e| e.to_string())?;
    let chunks = js_sys::Array::new();
    chunks.push(&js_sys::Uint8Array::from(bytes.as_slice()));
    let blob = Blob::new_with_u8_array_sequence(&chunks)
        .map_err(|e| format!("Could not prepare audio: {e:?}"))?;
    Url::create_object_url_with_blob(&blob).map_err(|e| format!("Could not open this audio: {e:?}"))
}

fn trigger_download(url: &str, filename: &str) -> Result<(), String> {
    let doc = window()?
        .document()
        .ok_or("Browser document is unavailable")?;
    let anchor = doc
        .create_element("a")
        .map_err(|e| format!("Could not create download link: {e:?}"))?;
    let _ = anchor.set_attribute("href", url);
    let _ = anchor.set_attribute("download", filename);
    let _ = anchor.set_attribute("style", "display:none");
    if let Some(body) = doc.body() {
        let _ = body.append_child(&anchor);
        if let Ok(html) = anchor.clone().dyn_into::<web_sys::HtmlElement>() {
            html.click();
        }
        let _ = body.remove_child(&anchor);
    }
    Ok(())
}

async fn upload_voice(connection: &Connection, title: &str, wav: &[u8]) -> Result<Voice, String> {
    let origin = browser_origin().unwrap_or_else(|_| connection.address.clone());
    let body = js_sys::Uint8Array::from(wav);
    let response = Request::post(&format!("{origin}/api/voice/upload"))
        .header(
            "Authorization",
            &format!("Bearer {}", connection.access_token),
        )
        .header("Content-Type", "audio/wav")
        .header("X-Voice-Title", title)
        .body(body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| format!("Upload failed: {e}"))?;
    if !response.ok() {
        let err = response.text().await.unwrap_or_default();
        return Err(if err.is_empty() {
            format!("Desktop returned {}", response.status())
        } else {
            err
        });
    }
    response.json().await.map_err(|e| e.to_string())
}

fn format_timer(sec: f64) -> String {
    let total_tenths = (sec.max(0.0) * 10.0).floor() as u64;
    let mins = total_tenths / 600;
    let secs = (total_tenths % 600) / 10;
    let tenths = total_tenths % 10;
    format!("{mins:02}:{secs:02}.{tenths}")
}

fn register_service_worker() {
    spawn_local(async move {
        let Ok(window) = window() else { return };
        let navigator: wasm_bindgen::JsValue = window.navigator().into();
        let Ok(service_worker) = js_sys::Reflect::get(&navigator, &"serviceWorker".into())
            .and_then(|value| value.dyn_into::<web_sys::ServiceWorkerContainer>())
        else {
            return;
        };
        let _ = JsFuture::from(service_worker.register("sw.js")).await;
    });
}

#[component]
fn App() -> impl IntoView {
    let (connection, set_connection) = signal(None::<Connection>);
    let (voices, set_voices) = signal(Vec::<Voice>::new());
    let (message, set_message) = signal(String::new());
    let (busy, set_busy) = signal(false);
    let (audio_src, set_audio_src) = signal(String::new());
    let (playing_id, set_playing_id) = signal(String::new());
    let (rec_state, set_rec_state) = signal("idle".to_string()); // idle | recording | paused | uploading
    let (rec_title, set_rec_title) = signal(String::new());
    let (rec_level, set_rec_level) = signal(0.0_f64);
    let (rec_elapsed, set_rec_elapsed) = signal(0.0_f64);

    if let Ok(win) = window() {
        let poll = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
            let state = rec_state.get_untracked();
            if state == "recording" || state == "paused" {
                set_rec_level.set(level());
                set_rec_elapsed.set(elapsedSec());
            }
        });
        let _ = win.set_interval_with_callback_and_timeout_and_arguments_0(
            poll.as_ref().unchecked_ref(),
            60,
        );
        poll.forget();
    }

    register_service_worker();
    spawn_local(async move {
        let query = window()
            .ok()
            .and_then(|window| window.location().search().ok());
        let token = query
            .as_deref()
            .and_then(|query| web_sys::UrlSearchParams::new_with_str(query).ok())
            .and_then(|query| query.get("pair"));
        if let Some(token) = token {
            set_busy.set(true);
            match pair(&token).await {
                Ok(saved) => {
                    set_connection.set(Some(saved.clone()));
                    match list_voices(&saved).await {
                        Ok(found) => {
                            set_voices.set(found);
                            set_message.set("Connected over local Wi-Fi. This browser installation keeps its BLAKE3 fingerprint.".into());
                        }
                        Err(error) => set_message.set(error),
                    }
                }
                Err(error) => set_message.set(error),
            }
            set_busy.set(false);
        } else {
            match stored_pairing() {
                Ok(Some(saved)) => {
                    set_connection.set(Some(saved.clone()));
                    match list_voices(&saved).await {
                        Ok(found) => set_voices.set(found),
                        Err(error) => set_message.set(error),
                    }
                }
                Ok(None) => {}
                Err(error) => set_message.set(error),
            }
        }
    });

    let refresh = move |_| {
        if let Some(saved) = connection.get() {
            set_busy.set(true);
            spawn_local(async move {
                match list_voices(&saved).await {
                    Ok(found) => {
                        set_voices.set(found);
                        set_message.set(String::new());
                    }
                    Err(error) => set_message.set(error),
                }
                set_busy.set(false);
            });
        }
    };

    let disconnect = move |_| {
        if let Ok(window) = window() {
            if let Ok(Some(storage)) = window.local_storage() {
                let _ = storage.remove_item(PAIRING_KEY);
            }
        }
        set_connection.set(None);
        set_voices.set(Vec::new());
        set_audio_src.set(String::new());
        set_message.set(
            "Desktop forgotten. Your browser installation ID is kept for reconnection.".into(),
        );
    };

    let start_rec = move |_| {
        set_message.set(String::new());
        spawn_local(async move {
            match start().await {
                Ok(_) => {
                    set_rec_elapsed.set(0.0);
                    set_rec_level.set(0.0);
                    set_rec_state.set("recording".into());
                }
                Err(err) => {
                    let text = err
                        .as_string()
                        .or_else(|| {
                            js_sys::Reflect::get(&err, &"message".into())
                                .ok()
                                .and_then(|v| v.as_string())
                        })
                        .unwrap_or_else(|| "Microphone permission denied or unavailable.".into());
                    set_message.set(text);
                }
            }
        });
    };

    let toggle_pause = move |_| {
        if rec_state.get() == "recording" {
            pause();
            set_rec_state.set("paused".into());
        } else if rec_state.get() == "paused" {
            resume();
            set_rec_state.set("recording".into());
        }
    };

    let cancel_rec = move |_| {
        cancel();
        set_rec_state.set("idle".into());
        set_rec_level.set(0.0);
        set_rec_elapsed.set(0.0);
    };

    let stop_and_save = move |_| {
        let Some(saved) = connection.get() else {
            return;
        };
        match stop() {
            Ok(bytes) => {
                let raw = bytes.to_vec();
                let title = rec_title.get();
                set_rec_state.set("uploading".into());
                set_message.set("Processing with DeepVoice Studio DSP…".into());
                spawn_local(async move {
                    match upload_voice(&saved, &title, &raw).await {
                        Ok(created) => {
                            set_rec_title.set(String::new());
                            if let Ok(found) = list_voices(&saved).await {
                                set_voices.set(found);
                            }
                            if let Ok(src) = play_voice(&saved, &created.id).await {
                                set_audio_src.set(src);
                                set_playing_id.set(created.id.clone());
                            }
                            set_message.set(format!(
                                "Saved {} ({:.1} s) with Studio DSP",
                                created.title, created.duration_sec
                            ));
                        }
                        Err(error) => set_message.set(error),
                    }
                    set_rec_state.set("idle".into());
                    set_rec_level.set(0.0);
                    set_rec_elapsed.set(0.0);
                });
            }
            Err(err) => {
                set_rec_state.set("idle".into());
                let msg = err
                    .as_string()
                    .or_else(|| {
                        js_sys::Reflect::get(&err, &"message".into())
                            .ok()
                            .and_then(|v| v.as_string())
                    })
                    .unwrap_or_else(|| "Recording too short.".into());
                set_message.set(msg);
            }
        }
    };

    let download = move |voice: Voice| {
        if let Some(saved) = connection.get() {
            set_busy.set(true);
            set_message.set(format!("Downloading {}…", voice.file_name));
            spawn_local(async move {
                match play_voice(&saved, &voice.id).await {
                    Ok(url) => {
                        if let Err(err) = trigger_download(&url, &voice.file_name) {
                            set_message.set(err);
                        } else {
                            set_message.set(format!("Downloaded {}", voice.file_name));
                        }
                    }
                    Err(error) => set_message.set(error),
                }
                set_busy.set(false);
            });
        }
    };

    let play = move |voice: Voice| {
        if let Some(saved) = connection.get() {
            set_busy.set(true);
            set_message.set(format!("Loading {}…", voice.title));
            spawn_local(async move {
                match play_voice(&saved, &voice.id).await {
                    Ok(src) => {
                        set_audio_src.set(src);
                        set_playing_id.set(voice.id);
                        set_message.set(String::new());
                    }
                    Err(error) => set_message.set(error),
                }
                set_busy.set(false);
            });
        }
    };

    view! {
        <main class="mx-auto flex min-h-screen w-full max-w-xl flex-col px-5 pb-10 pt-8">
            <header class="mb-8 flex items-center gap-3">
                <div class="grid size-11 place-items-center rounded-2xl bg-emerald-300 text-xl font-black text-emerald-950">"D"</div>
                <div><div class="text-sm font-semibold tracking-wide text-emerald-200">"DEEPVOICE"</div><h1 class="text-xl font-semibold">"Studio PWA"</h1></div>
                <span class="ml-auto rounded-full border border-white/10 px-3 py-1 text-xs text-slate-300">"Web app"</span>
            </header>
            <section class="rounded-3xl border border-white/10 bg-white/[0.045] p-5 shadow-2xl shadow-black/20">
                <div class="mb-5 flex items-center justify-between">
                    <div><p class="text-xs uppercase tracking-widest text-slate-400">"Desktop connection"</p><h2 class="mt-1 text-lg font-semibold">{move || if connection.get().is_some() { "Paired browser" } else { "Connect over Wi-Fi" }}</h2></div>
                    <span class=move || format!("size-2.5 rounded-full {}", if connection.get().is_some() { "bg-emerald-300 shadow-[0_0_12px_#6ee7b7]" } else { "bg-slate-600" })></span>
                </div>
                {move || connection.get().map(|device| view! {
                    <div class="mb-4 rounded-2xl bg-black/20 p-4"><div class="truncate font-medium">{device.device_name}</div><div class="mt-1 break-all font-mono text-[11px] text-slate-400">"BLAKE3 · "{device.fingerprint}</div><div class="mt-2 truncate text-xs text-slate-500">{device.address}</div></div>
                })}
                {move || connection.get().is_none().then(|| view! { <p class="rounded-2xl bg-black/20 p-4 text-center text-sm text-slate-300">"Scan the desktop QR with your phone camera. This page pairs automatically."</p> })}
                {move || connection.get().is_some().then(|| view! { <button class="w-full rounded-2xl bg-emerald-300 px-4 py-3.5 font-semibold text-emerald-950 transition active:scale-[.98] disabled:opacity-50" on:click=refresh disabled=move || busy.get()>"Refresh voiceovers"</button> })}
                {move || connection.get().is_some().then(|| view! { <button class="mt-2 w-full rounded-xl py-2 text-sm text-slate-400" on:click=disconnect>"Forget this desktop"</button> })}
                <p class="mt-3 text-center text-xs leading-relaxed text-slate-400">"Use your browser’s Add to Home Screen option to keep this web app handy."</p>
            </section>
            {move || connection.get().is_some().then(|| view! {
                <section class="mt-6 rounded-3xl border border-emerald-400/20 bg-white/[0.045] p-5 shadow-xl shadow-black/20">
                    <div class="mb-3 flex items-center justify-between">
                        <div>
                            <p class="text-xs uppercase tracking-widest text-emerald-300/80">"Studio Recorder"</p>
                            <h2 class="mt-0.5 text-lg font-semibold">"Record Voice"</h2>
                        </div>
                        <div class="flex items-center gap-2 font-mono text-sm">
                            <span class=move || format!("size-2.5 rounded-full {}", match rec_state.get().as_str() {
                                "recording" => "animate-pulse bg-rose-500 shadow-[0_0_10px_#f43f5e]",
                                "paused" => "bg-amber-400",
                                "uploading" => "animate-pulse bg-emerald-300",
                                _ => "bg-slate-600",
                            })></span>
                            <span>{move || format_timer(rec_elapsed.get())}</span>
                        </div>
                    </div>
                    <input
                        class="mb-3 w-full rounded-xl border border-white/10 bg-black/25 px-3.5 py-2.5 text-sm text-white placeholder:text-slate-500 focus:border-emerald-300/60 focus:outline-none"
                        placeholder="Take title (optional)"
                        prop:value=move || rec_title.get()
                        on:input=move |ev| set_rec_title.set(event_target_value(&ev))
                        disabled=move || rec_state.get() != "idle"
                    />
                    <div class="mb-4 h-2.5 w-full overflow-hidden rounded-full bg-black/40">
                        <div
                            class="h-full rounded-full bg-gradient-to-r from-emerald-400 to-teal-200 transition-[width] duration-75"
                            style=move || format!("width: {:.0}%", (rec_level.get() * 100.0).clamp(0.0, 100.0))
                        ></div>
                    </div>
                    {move || match rec_state.get().as_str() {
                        "idle" => view! {
                            <button class="w-full rounded-2xl bg-emerald-300 px-4 py-3.5 text-base font-semibold text-emerald-950 transition active:scale-[.98]" on:click=start_rec>"● Start Recording"</button>
                        }.into_any(),
                        "uploading" => view! {
                            <button class="w-full rounded-2xl bg-white/10 px-4 py-3.5 text-sm font-medium text-slate-300" disabled=true>"Processing on Desktop Studio…"</button>
                        }.into_any(),
                        state => view! {
                            <div class="grid grid-cols-3 gap-2">
                                <button class="rounded-2xl border border-white/15 bg-white/5 px-3 py-3 text-sm font-medium text-white active:scale-[.98]" on:click=toggle_pause>{if state == "paused" { "Resume" } else { "Pause" }}</button>
                                <button class="rounded-2xl bg-rose-500 px-3 py-3 text-sm font-semibold text-white active:scale-[.98]" on:click=stop_and_save>"■ Stop & Save"</button>
                                <button class="rounded-2xl border border-white/10 bg-black/30 px-3 py-3 text-sm text-slate-400 active:scale-[.98]" on:click=cancel_rec>"Cancel"</button>
                            </div>
                        }.into_any(),
                    }}
                </section>
            })}
            {move || (!message.get().is_empty()).then(|| view! { <p role="status" class="mt-4 rounded-xl border border-white/10 bg-white/5 p-3 text-sm text-slate-300">{message.get()}</p> })}
            {move || connection.get().is_some().then(|| view! {
                <section class="mt-7 flex-1">
                    <div class="mb-3 flex items-end justify-between"><div><p class="text-xs uppercase tracking-widest text-slate-500">"Library"</p><h2 class="text-lg font-semibold">"Voiceovers"</h2></div></div>
                    {move || if voices.get().is_empty() {
                        view! { <div class="rounded-2xl border border-dashed border-white/10 p-6 text-center text-sm text-slate-500">"No voiceovers found in the desktop workspace."</div> }.into_any()
                    } else {
                        view! { <div class="grid gap-2">{voices.get().into_iter().map(|voice| {
                            let selected = playing_id.get() == voice.id;
                            let on_play = play.clone();
                            let on_dl = download.clone();
                            let voice_play = voice.clone();
                            let voice_dl = voice.clone();
                            view! { <div class="flex items-center gap-2 rounded-2xl border border-white/10 bg-white/[0.035] p-3">
                                <button class="flex min-w-0 flex-1 items-center gap-3 text-left transition active:opacity-80" on:click=move |_| on_play(voice_play.clone())>
                                    <span class="grid size-10 shrink-0 place-items-center rounded-full bg-emerald-300/10 text-emerald-200">{if selected { "▶" } else { "♫" }}</span>
                                    <span class="min-w-0 flex-1"><strong class="block truncate text-sm">{voice.title.clone()}</strong><small class="text-xs text-slate-500">{format!("{:.1} sec · WAV", voice.duration_sec)}</small></span>
                                </button>
                                <button class="shrink-0 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs font-medium text-emerald-200 active:scale-95" title="Download WAV" on:click=move |_| on_dl(voice_dl.clone())>"⬇ Save"</button>
                            </div> }
                        }).collect_view()}</div> }.into_any()
                    }}
                </section>
            })}
            {move || (!audio_src.get().is_empty()).then(|| view! { <div class="fixed inset-x-0 bottom-0 border-t border-white/10 bg-[#101411]/95 p-4 backdrop-blur-xl"><audio class="mx-auto w-full max-w-xl" controls=true src=move || audio_src.get()></audio></div> })}
            <footer class="mt-8 text-center text-[11px] text-slate-600">"Local Wi-Fi transfer · Browser storage keeps this installation ID"</footer>
        </main>
    }
}

#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn main() {
    mount_to_body(App);
}
