use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
    async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], catch)]
    async fn listen(event: &str, handler: &js_sys::Function) -> Result<JsValue, JsValue>;
}

pub fn js_err(err: JsValue) -> String {
    err.as_string()
        .or_else(|| js_sys::JSON::stringify(&err).ok().and_then(|s| s.as_string()))
        .unwrap_or_else(|| "Tauri IPC call failed".into())
}

fn serialize_to_js<A: Serialize>(args: &A) -> Result<JsValue, String> {
    let json = serde_json::to_string(args).map_err(|e| e.to_string())?;
    js_sys::JSON::parse(&json).map_err(js_err)
}

fn deserialize_from_js<R: for<'de> Deserialize<'de>>(val: JsValue, label: &str) -> Result<R, String> {
    let json = js_sys::JSON::stringify(&val)
        .map_err(js_err)?
        .as_string()
        .ok_or_else(|| format!("{label}: non-JSON IPC response"))?;
    serde_json::from_str(&json).map_err(|e| format!("{label} decode failed: {e}"))
}

pub async fn tauri_invoke<A, R>(cmd: &str, args: &A) -> Result<R, String>
where
    A: Serialize,
    R: for<'de> Deserialize<'de>,
{
    let js_args = serialize_to_js(args)?;
    let res = invoke(cmd, js_args).await.map_err(js_err)?;
    deserialize_from_js(res, cmd)
}

pub async fn tauri_invoke_unit<A: Serialize>(cmd: &str, args: &A) -> Result<(), String> {
    let js_args = serialize_to_js(args)?;
    invoke(cmd, js_args).await.map_err(js_err)?;
    Ok(())
}

pub async fn tauri_invoke_bytes<A: Serialize>(cmd: &str, args: &A) -> Result<Vec<u8>, String> {
    let js_args = serialize_to_js(args)?;
    let res = invoke(cmd, js_args).await.map_err(js_err)?;
    let arr = js_sys::Uint8Array::new(&res);
    Ok(arr.to_vec())
}

pub async fn tauri_listen<T, F>(event_name: &str, mut cb: F) -> Result<(), String>
where
    T: for<'de> Deserialize<'de> + 'static,
    F: FnMut(T) + 'static,
{
    let name = event_name.to_string();
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |event_obj: JsValue| {
        if let Ok(payload_val) = js_sys::Reflect::get(&event_obj, &JsValue::from_str("payload")) {
            if payload_val.is_undefined() || payload_val.is_null() {
                if let Ok(parsed) = serde_json::from_str::<T>("null") {
                    cb(parsed);
                }
            } else if let Ok(parsed) = deserialize_from_js::<T>(payload_val, &name) {
                cb(parsed);
            }
        }
    });
    let func: &js_sys::Function = closure.as_ref().unchecked_ref();
    listen(event_name, func).await.map_err(js_err)?;
    closure.forget();
    Ok(())
}

pub fn ls_get(key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(key).ok().flatten())
}

pub fn ls_set(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(key, value);
    }
}
