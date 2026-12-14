use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;

use crate::models::ShareStatus;
use crate::tauri::{tauri_invoke, tauri_invoke_unit};

#[derive(Serialize)]
struct EmptyArgs {}

#[derive(Serialize)]
struct RevokeArgs<'a> {
    fingerprint: &'a str,
}

#[component]
pub fn ShareModal(
    open: RwSignal<bool>,
) -> impl IntoView {
    let status = RwSignal::new(ShareStatus::default());
    let message = RwSignal::new(String::new());
    let busy = RwSignal::new(false);

    let refresh = move || {
        spawn_local(async move {
            if let Ok(st) = tauri_invoke::<_, ShareStatus>("local_share_status", &EmptyArgs {}).await {
                status.set(st);
            }
        });
    };

    Effect::new(move |_| {
        if open.get() {
            message.set(String::from("Starting secure phone link…"));
            spawn_local(async move {
                match tauri_invoke::<_, ShareStatus>("start_local_share", &EmptyArgs {}).await {
                    Ok(st) => {
                        status.set(st);
                        message.set(String::from("HTTPS link ready · scan with your phone camera"));
                    }
                    Err(e) => {
                        message.set(format!("Could not start sharing · {e}"));
                    }
                }
            });
        }
    });

    view! {
        <Show when=move || open.get()>
            <div class="modal-backdrop" on:click=move |_| open.set(false)>
                <div class="modal-card share-dialog" on:click=|ev| ev.stop_propagation()>
                    <div class="player-info">
                        <h2 id="shareHeading">"Phone link"</h2>
                        <button class="ghost-btn" on:click=move |_| open.set(false)>"Close ✕"</button>
                    </div>
                    <p>"Scan to open the companion app over HTTPS. It can connect from another network while sharing is on."</p>
                    <div class="share-layout">
                        <div class="share-qr" inner_html=move || {
                            let st = status.get();
                            if st.active {
                                st.qr_svg.unwrap_or_else(|| "QR pending".into())
                            } else {
                                "<span>Click Create QR to start sharing.</span>".into()
                            }
                        }></div>
                        <div class="share-details">
                            <strong>{move || if status.get().active { status.get().url.unwrap_or_default() } else { String::new() }}</strong>
                            <button
                                class="primary-small-btn"
                                disabled=move || busy.get()
                                on:click=move |_| {
                                    busy.set(true);
                                    message.set(String::from("Creating secure phone link…"));
                                    spawn_local(async move {
                                        match tauri_invoke::<_, ShareStatus>("start_local_share", &EmptyArgs {}).await {
                                            Ok(st) => {
                                                status.set(st);
                                                message.set(String::from("HTTPS link ready · scan with your phone camera"));
                                            }
                                            Err(e) => message.set(format!("Could not create QR · {e}")),
                                        }
                                        busy.set(false);
                                    });
                                }
                            >
                                {move || if status.get().active { "Refresh QR" } else { "Create QR" }}
                            </button>
                            <Show when=move || status.get().active>
                                <button
                                    class="small-btn"
                                    on:click=move |_| {
                                        spawn_local(async move {
                                            let _ = tauri_invoke_unit("stop_local_share", &EmptyArgs {}).await;
                                            message.set(String::from("Phone sharing stopped"));
                                            refresh();
                                        });
                                    }
                                >"Stop sharing"</button>
                            </Show>
                        </div>
                    </div>
                    <h3>"Connected devices"</h3>
                    <div class="shared-device-list">
                        {move || {
                            let devs = status.get().devices;
                            if devs.is_empty() {
                                view! { <span>"No paired devices"</span> }.into_any()
                            } else {
                                devs.into_iter().map(|d| {
                                    let fp = d.fingerprint.clone();
                                    view! {
                                        <div class="shared-device">
                                            <span>
                                                <strong>{d.name}</strong>
                                                <small>{format!("{} · {}", &d.fingerprint[..d.fingerprint.len().min(12)], d.connected_at)}</small>
                                            </span>
                                            <button class="small-btn danger-btn" on:click=move |_| {
                                                let fp_call = fp.clone();
                                                spawn_local(async move {
                                                    let _ = tauri_invoke::<_, bool>("revoke_shared_device", &RevokeArgs { fingerprint: &fp_call }).await;
                                                    refresh();
                                                });
                                            }>"Remove"</button>
                                        </div>
                                    }
                                }).collect_view().into_any()
                            }
                        }}
                    </div>
                    <p class="share-security">"Cloudflare relays this temporary link. Anyone with the QR can open the app; voice access still requires pairing. Up to 16 devices can pair."</p>
                    <p role="status">{move || message.get()}</p>
                </div>
            </div>
        </Show>
    }
}
