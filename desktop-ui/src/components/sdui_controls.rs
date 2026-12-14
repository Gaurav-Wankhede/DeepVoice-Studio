use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::models::{DspParams, SliderSpec};

fn format_slider_val(spec: &SliderSpec, raw_val: f32) -> String {
    let scaled = raw_val * spec.scale;
    let dec = if spec.step < 1.0 { 1 } else { 0 };
    let sign = if spec.unit == " dB" && scaled > 0.0 {
        "+"
    } else {
        ""
    };
    format!("{sign}{scaled:.dec$}{}", spec.unit)
}

#[component]
pub fn SduiSliderGrid(
    sliders: Signal<Vec<SliderSpec>>,
    params: Signal<DspParams>,
    on_change: Callback<(String, f32)>,
) -> impl IntoView {
    view! {
        <div class="slider-grid">
            <For
                each=move || sliders.get()
                key=|s| s.field.clone()
                children=move |spec| {
                    let field = spec.field.clone();
                    let field_disabled = spec.field.clone();
                    let field_input = spec.field.clone();
                    let spec_fmt = spec.clone();
                    let spec_val = spec.clone();
                    let scale = spec.scale;
                    let tooltip = spec.tooltip.clone().unwrap_or_default();

                    view! {
                        <label class="slider-item">
                            <span title=tooltip>
                                {spec.label.clone()} " "
                                <b>{move || format_slider_val(&spec_fmt, params.get().get_field(&field))}</b>
                            </span>
                            <input
                                type="range"
                                min=spec.min.to_string()
                                max=spec.max.to_string()
                                step=spec.step.to_string()
                                prop:value=move || (params.get().get_field(&spec_val.field) * scale).to_string()
                                prop:disabled=move || {
                                    let p = params.get();
                                    p.bypass || ((field_disabled == "noise_reduction" || field_disabled == "gate_open_db") && p.ai_mix > 0.0)
                                }
                                on:input=move |ev| {
                                    if let Some(target) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
                                        && let Ok(v) = target.value().parse::<f32>()
                                    {
                                        on_change.run((field_input.clone(), v / scale));
                                    }
                                }
                            />
                        </label>
                    }
                }
            />
        </div>
    }
}
