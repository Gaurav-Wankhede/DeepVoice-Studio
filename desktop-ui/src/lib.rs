mod app;
mod components;
mod models;
mod tauri;

use leptos::mount::mount_to_body;
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start)]
pub fn main() {
    mount_to_body(app::App);
}
