//! The page's other modules, as they were imported by the tracker: imported by their paths from
//! www/web/ (the glue wasm-bindgen makes sits there), so they're the same modules, the same state,
//! as every other import of them.

use js_sys::{Function, Promise};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "../playback.js")]
extern "C" {
    #[wasm_bindgen(js_name = initPlayback)]
    pub fn init_playback(deps: &JsValue);
    #[wasm_bindgen(js_name = resetPlayback)]
    pub fn reset_playback(repo: &str);
    #[wasm_bindgen(js_name = playbackTokenChanged)]
    pub fn playback_token_changed();
    #[wasm_bindgen(js_name = playLocal)]
    pub fn play_local(name: &str, commits: &JsValue);
}

#[wasm_bindgen(raw_module = "../history.js")]
extern "C" {
    #[wasm_bindgen(js_name = onHistory)]
    pub fn on_history(f: &Function);
}

#[wasm_bindgen(raw_module = "../fighter.js")]
extern "C" {
    #[wasm_bindgen(js_name = initFighter)]
    pub fn init_fighter();
    #[wasm_bindgen(js_name = resetFighter)]
    pub fn reset_fighter();
}

#[wasm_bindgen(raw_module = "../localgit.js")]
extern "C" {
    #[wasm_bindgen(js_name = gitDirFromHandle)]
    pub fn git_dir_from_handle(handle: &JsValue) -> Promise;
    #[wasm_bindgen(js_name = gitDirFromFiles)]
    pub fn git_dir_from_files(files: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = filesFromDrop)]
    pub fn files_from_drop(item: &JsValue) -> Promise;
    #[wasm_bindgen(js_name = readHistory)]
    pub fn read_history(dir: &JsValue, progress: &Function) -> Promise;
}

#[wasm_bindgen(raw_module = "../board-export.js")]
extern "C" {
    #[wasm_bindgen(js_name = exportReport)]
    pub fn export_report(data: &JsValue, api: &JsValue, skip: &JsValue, status: &Function) -> Promise;
    #[wasm_bindgen(js_name = exportCsv)]
    pub fn export_csv(data: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = exportImage)]
    pub fn export_image(data: &JsValue, opts: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = exportArcade)]
    pub fn export_arcade(data: &JsValue, opts: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = shapeOf)]
    pub fn shape_of(choice: &str, w: &str, h: &str) -> JsValue;
}

/// Waits for whatever a JS function gave back (a promise, or a value).
pub async fn settle(v: JsValue) -> Result<JsValue, JsValue> {
    wasm_bindgen_futures::JsFuture::from(Promise::resolve(&v)).await
}
