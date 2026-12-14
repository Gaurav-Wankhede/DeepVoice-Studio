use serde_json::Value;

use crate::actor::studio_actor::StudioHandle;
use crate::dsp::chain::{DspParams, PresetId, SmartVolumeMode};

pub async fn dispatch(
    cmd: &str,
    args: Value,
    studio: &StudioHandle,
) -> Result<DspParams, String> {
    let ws = studio.get_state().await.map_err(|e| e.to_string())?;
    let mut params = ws.dsp_params;

    match cmd {
        "select_profile" => {
            let preset_val = args
                .get("preset_id")
                .ok_or_else(|| "missing preset_id".to_string())?;
            let preset_id: PresetId = serde_json::from_value(preset_val.clone())
                .map_err(|e| format!("invalid preset_id: {e}"))?;
            let mut next = DspParams::from_preset(preset_id);
            if let Some(close_rms) = args.get("close_rms").and_then(Value::as_f64) {
                next.close_rms = close_rms as f32;
            }
            if let Some(ai_mix) = args.get("ai_mix").and_then(Value::as_f64) {
                next.ai_mix = ai_mix as f32;
            }
            params = next;
        }
        "set_ai_mix" => {
            let ai_mix = args
                .get("ai_mix")
                .and_then(Value::as_f64)
                .ok_or_else(|| "missing numeric ai_mix".to_string())?;
            params.ai_mix = ai_mix as f32;
        }
        "set_smart_volume" => {
            let mode_val = args
                .get("smart_volume")
                .ok_or_else(|| "missing smart_volume".to_string())?;
            params.smart_volume = serde_json::from_value::<SmartVolumeMode>(mode_val.clone())
                .map_err(|e| format!("invalid smart_volume: {e}"))?;
        }
        "toggle_bypass" => {
            params.bypass = !params.bypass;
        }
        "set_dsp_field" => {
            let field = args
                .get("field")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing field".to_string())?;
            let val = args
                .get("value")
                .and_then(Value::as_f64)
                .ok_or_else(|| "missing numeric value".to_string())?;
            params = apply_field_update(params, field, val as f32)?;
        }
        other => return Err(format!("unrecognized SDUI action: {other}")),
    }

    studio
        .update_dsp_params(params.sanitized())
        .await
        .map_err(|e| e.to_string())
}

pub fn apply_field_update(
    params: DspParams,
    field: &str,
    value: f32,
) -> Result<DspParams, String> {
    let mut map = serde_json::to_value(params).map_err(|e| e.to_string())?;
    let obj = map
        .as_object_mut()
        .ok_or_else(|| "DspParams must serialize to object".to_string())?;
    if !obj.contains_key(field) {
        return Err(format!("unknown DspParams field: {field}"));
    }
    obj.insert(field.to_string(), Value::from(value));
    obj.insert(
        "preset_id".to_string(),
        serde_json::to_value(PresetId::Custom).map_err(|e| e.to_string())?,
    );
    obj.insert("bypass".to_string(), Value::from(false));
    let updated: DspParams = serde_json::from_value(map).map_err(|e| e.to_string())?;
    Ok(updated.sanitized())
}
