use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;

use crate::models::{DspParams, EqCurvePoint};
use crate::tauri::tauri_invoke;

#[derive(Serialize)]
struct EqCurveArgs<'a> {
    params: &'a DspParams,
    sample_rate: Option<f32>,
}

#[component]
pub fn EqCurveView(params: Signal<DspParams>) -> impl IntoView {
    let path_d = RwSignal::new(String::from("M0,55 L600,55"));

    Effect::new(move |_| {
        let current = params.get();
        spawn_local(async move {
            if let Ok(pts) = tauri_invoke::<_, Vec<EqCurvePoint>>(
                "get_eq_curve",
                &EqCurveArgs {
                    params: &current,
                    sample_rate: None,
                },
            )
            .await
                && !pts.is_empty()
            {
                let w = 600.0_f32;
                let h = 110.0_f32;
                let pad = 10.0_f32;
                let n = (pts.len() - 1).max(1) as f32;
                let mut d = String::with_capacity(pts.len() * 14);
                for (i, pt) in pts.iter().enumerate() {
                    let x = (i as f32 / n) * w;
                    let norm = pt.gain_db.clamp(-18.0, 18.0);
                    let y = h * 0.5 - (norm / 18.0) * (h * 0.5 - pad);
                    if i == 0 {
                        d.push_str(&format!("M{x:.1},{y:.1}"));
                    } else {
                        d.push_str(&format!(" L{x:.1},{y:.1}"));
                    }
                }
                path_d.set(d);
            }
        });
    });

    view! {
        <svg id="eqCurveSvg" viewBox="0 0 600 110" aria-label="Parametric EQ Curve">
            <line x1="0" y1="55" x2="600" y2="55" stroke="#2f3745" stroke-width="1" stroke-dasharray="4 4"/>
            <path d=move || path_d.get() fill="none" stroke="#8cf2d4" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>
        </svg>
    }
}
