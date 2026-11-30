//! The history loader (gitjourney-core's history.rs) in the page: its I/O is www/history.js's
//! `shell`, an object whose methods ask GitHub and the device's saved copy and answer with promises.
//! The shell hands over plain objects (a listed commit as { sha, ts, author, msg, parents }), so
//! nothing here knows GitHub's JSON.

use gitjourney_core::history::{Commit, Compare, Fail, Files, Fut, Io, Listed, Loader, Progress, Saved};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

#[wasm_bindgen]
extern "C" {
    /// www/history.js's shell (see there).
    pub type Shell;
    #[wasm_bindgen(method)]
    fn list(this: &Shell, sha: Option<String>, page: u32) -> Promise;
    #[wasm_bindgen(method)]
    fn compare(this: &Shell, base: &str, head: &str) -> Promise;
    #[wasm_bindgen(method, js_name = compareList)]
    fn compare_list(this: &Shell, base: &str, head: &str, page: u32) -> Promise;
    #[wasm_bindgen(method)]
    fn patch(this: &Shell, base: &str, head: &str, on_text: &Function) -> Promise;
    #[wasm_bindgen(method)]
    fn commit(this: &Shell, sha: &str) -> Promise;
    #[wasm_bindgen(method)]
    fn get(this: &Shell, key: &str) -> Promise;
    #[wasm_bindgen(method)]
    fn put(this: &Shell, key: &str, value: JsValue);
    #[wasm_bindgen(method)]
    fn sleep(this: &Shell, ms: u32) -> Promise;
    #[wasm_bindgen(method)]
    fn commits(this: &Shell, batch: Array);
    #[wasm_bindgen(method)]
    fn progress(this: &Shell);
}

// ------------------------------------------------------------ plain objects, both ways

fn field(o: &JsValue, k: &str) -> JsValue {
    Reflect::get(o, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
}
fn text(o: &JsValue, k: &str) -> String {
    field(o, k).as_string().unwrap_or_default()
}
fn num(o: &JsValue, k: &str) -> f64 {
    field(o, k).as_f64().unwrap_or(f64::NAN)
}
fn strings(v: &JsValue) -> Vec<String> {
    if let Some(s) = v.as_string() {
        return if s.is_empty() { vec![] } else { s.split('\n').map(str::to_string).collect() };
    }
    if !Array::is_array(v) {
        return vec![];
    }
    Array::from(v).iter().filter_map(|x| x.as_string()).collect()
}
fn bytes(v: &JsValue) -> Vec<u8> {
    if v.is_undefined() || v.is_null() {
        return vec![];
    }
    if Array::is_array(v) {
        return Array::from(v).iter().map(|x| x.as_f64().unwrap_or(1.0) as u8).collect();
    }
    Uint8Array::new(v).to_vec()
}
fn set(o: &Object, k: &str, v: impl Into<JsValue>) {
    let _ = Reflect::set(o, &JsValue::from_str(k), &v.into());
}
fn str_array(v: &[String]) -> Array {
    v.iter().map(|s| JsValue::from_str(s)).collect()
}

fn listed(v: &JsValue) -> Listed {
    Listed { sha: text(v, "sha"), ts: num(v, "ts"), author: text(v, "author"), msg: text(v, "msg"), parents: strings(&field(v, "parents")) }
}
fn listed_js(c: &Listed) -> JsValue {
    let o = Object::new();
    set(&o, "sha", c.sha.as_str());
    set(&o, "ts", c.ts);
    set(&o, "author", c.author.as_str());
    set(&o, "msg", c.msg.as_str());
    set(&o, "parents", str_array(&c.parents));
    o.into()
}
fn commit(v: &JsValue) -> Commit {
    Commit { sha: text(v, "sha"), ts: num(v, "ts"), author: text(v, "author"), msg: text(v, "msg"), paths: strings(&field(v, "paths")), actions: bytes(&field(v, "actions")), rebased: field(v, "rebased").is_truthy() }
}
/// as it's saved (paths a list, as the loader in playback.js saved them)
fn commit_saved(c: &Commit) -> JsValue {
    let o = Object::new();
    set(&o, "sha", c.sha.as_str());
    set(&o, "ts", c.ts);
    set(&o, "author", c.author.as_str());
    set(&o, "msg", c.msg.as_str());
    set(&o, "paths", str_array(&c.paths));
    set(&o, "actions", c.actions.iter().map(|&a| JsValue::from(a)).collect::<Array>());
    o.into()
}
/// as it's handed on (paths '\n'-separated, as the renderers take them)
fn commit_out(c: &Commit) -> JsValue {
    let o = Object::new();
    set(&o, "sha", c.sha.as_str());
    set(&o, "ts", c.ts);
    set(&o, "author", c.author.as_str());
    set(&o, "msg", c.msg.as_str());
    set(&o, "paths", c.paths.join("\n"));
    set(&o, "actions", Uint8Array::from(&c.actions[..]));
    set(&o, "rebased", c.rebased);
    o.into()
}

fn saved(v: &JsValue) -> Option<Saved> {
    if !v.is_object() {
        return None;
    }
    let chain = field(v, "chain");
    if Array::is_array(&chain) {
        let tail = field(v, "tail");
        return tail.is_object().then(|| Saved::Map { chain: strings(&chain), tail: listed(&tail) });
    }
    let cs = field(v, "commits");
    if Array::is_array(&cs) {
        return Some(Saved::Commits(Array::from(&cs).iter().map(|c| commit(&c)).collect()));
    }
    let parts = field(v, "parts");
    if Array::is_array(&parts) {
        let parts: Vec<(String, String)> = Array::from(&parts)
            .iter()
            .filter_map(|p| {
                let p = strings(&p);
                (p.len() == 2).then(|| (p[0].clone(), p[1].clone()))
            })
            .collect();
        let adds = field(v, "adds");
        let adds = if Array::is_array(&adds) { Array::from(&adds).iter().map(|a| listed(&a)).collect() } else { vec![] };
        return Some(Saved::Parts { adds, parts });
    }
    field(v, "list").is_truthy().then_some(Saved::List)
}
fn saved_js(s: &Saved) -> JsValue {
    let o = Object::new();
    match s {
        Saved::Commits(cs) => set(&o, "commits", cs.iter().map(commit_saved).collect::<Array>()),
        Saved::Parts { adds, parts } => {
            set(&o, "parts", parts.iter().map(|(a, b)| -> JsValue { str_array(&[a.clone(), b.clone()]).into() }).collect::<Array>());
            set(&o, "adds", adds.iter().map(listed_js).collect::<Array>());
        }
        Saved::List => set(&o, "list", true),
        Saved::Map { chain, tail } => {
            set(&o, "chain", str_array(chain));
            set(&o, "tail", listed_js(tail));
        }
    }
    o.into()
}

fn fail(e: JsValue) -> Fail {
    let status = field(&e, "status").as_f64().map(|s| s as u16);
    let message = e.as_string().or_else(|| field(&e, "message").as_string()).unwrap_or_else(|| "GitHub could not be reached.".into());
    Fail { status, message }
}

async fn answer(p: Promise) -> Result<JsValue, Fail> {
    JsFuture::from(p).await.map_err(fail)
}

// ------------------------------------------------------------ the loader's I/O

pub struct JsIo(Shell);

impl Io for JsIo {
    fn list(&self, sha: Option<&str>, page: u32) -> Fut<'_, Result<(Vec<Listed>, u32), Fail>> {
        let p = self.0.list(sha.map(str::to_string), page);
        Box::pin(async move {
            let v = answer(p).await?;
            let items = field(&v, "items");
            let items = if Array::is_array(&items) { Array::from(&items).iter().map(|x| listed(&x)).collect() } else { vec![] };
            Ok((items, field(&v, "last").as_f64().unwrap_or(1.0).max(1.0) as u32))
        })
    }
    fn compare(&self, base: &str, head: &str) -> Fut<'_, Result<Compare, Fail>> {
        let p = self.0.compare(base, head);
        Box::pin(async move {
            let v = answer(p).await?;
            let mb = field(&v, "mergeBase").as_string();
            Ok(Compare { status: text(&v, "status"), total: field(&v, "total").as_f64().map(|t| t as u32), merge_base: mb })
        })
    }
    fn compare_list(&self, base: &str, head: &str, page: u32) -> Fut<'_, Result<Vec<Listed>, Fail>> {
        let p = self.0.compare_list(base, head, page);
        Box::pin(async move {
            let v = answer(p).await?;
            Ok(if Array::is_array(&v) { Array::from(&v).iter().map(|x| listed(&x)).collect() } else { vec![] })
        })
    }
    fn patch(&self, base: &str, head: &str, mut text: Box<dyn FnMut(&str)>) -> Fut<'_, Result<(), Fail>> {
        let cb = Closure::wrap(Box::new(move |s: String| text(&s)) as Box<dyn FnMut(String)>);
        let p = self.0.patch(base, head, cb.as_ref().unchecked_ref());
        Box::pin(async move {
            let r = answer(p).await;
            // (kept until the answer is whole: the shell hands the text on until then)
            drop(cb);
            r.map(|_| ())
        })
    }
    fn commit(&self, sha: &str) -> Fut<'_, Result<Files, Fail>> {
        let p = self.0.commit(sha);
        Box::pin(async move {
            let v = answer(p).await?;
            Ok(Files { ts: num(&v, "ts"), author: text(&v, "author"), paths: strings(&field(&v, "paths")), actions: bytes(&field(&v, "actions")), cached: field(&v, "cached").is_truthy() })
        })
    }
    fn get(&self, key: &str) -> Fut<'_, Option<Saved>> {
        let p = self.0.get(key);
        Box::pin(async move { answer(p).await.ok().and_then(|v| saved(&v)) })
    }
    fn put(&self, key: &str, value: Saved) {
        self.0.put(key, saved_js(&value));
    }
    fn sleep(&self, ms: u32) -> Fut<'_, ()> {
        let p = self.0.sleep(ms);
        Box::pin(async move {
            let _ = JsFuture::from(p).await;
        })
    }
    fn commits(&self, batch: &[Commit]) {
        self.0.commits(batch.iter().map(commit_out).collect());
    }
    fn progress(&self) {
        self.0.progress();
    }
}

// ------------------------------------------------------------ for www/history.js

/// One load of one repository's history.
#[wasm_bindgen]
pub struct HistoryLoad {
    l: Rc<Loader<JsIo>>,
}

#[wasm_bindgen]
impl HistoryLoad {
    #[wasm_bindgen(constructor)]
    pub fn new(repo: &str, shell: Shell) -> HistoryLoad {
        HistoryLoad { l: Loader::new(repo, JsIo(shell)) }
    }
    /// Starts the download (it runs on by itself; the shell hears of each step).
    pub fn start(&self) {
        spawn_local(self.l.clone().run());
    }
    /// Carries on after a stop (the hour's requests, the network).
    pub fn resume(&self) {
        spawn_local(self.l.clone().resume());
    }
    pub fn cancel(&self) {
        self.l.cancel();
    }
    /// Hands on what has streamed in since (a patch's commits as they come, between answers).
    pub fn feed(&self) {
        self.l.feed();
    }
    /// A local repository's whole history, at once.
    pub fn local(&self, commits: Array) {
        self.l.local(commits.iter().map(|c| commit(&c)).collect());
    }
    /// New commits after the load (live).
    pub fn append(&self, commits: Array) {
        self.l.append(commits.iter().map(|c| commit(&c)).collect());
    }
    /// Where the load stands: { mapped, done, total, loaded, t0, t1, chunksLeft, requests,
    /// fromDevice, skipped, slow, mapping, failed }.
    pub fn progress(&self) -> JsValue {
        let p: Progress = self.l.progress();
        let o = Object::new();
        set(&o, "mapped", p.mapped);
        set(&o, "done", p.done);
        set(&o, "total", p.total);
        set(&o, "loaded", p.loaded);
        set(&o, "t0", p.t0);
        set(&o, "t1", p.t1);
        set(&o, "chunksLeft", p.chunks_left);
        set(&o, "requests", p.requests);
        set(&o, "fromDevice", p.from_device);
        set(&o, "skipped", p.skipped);
        set(&o, "slow", p.slow);
        set(&o, "mapping", p.mapping);
        set(&o, "failed", p.failed.map_or(JsValue::NULL, |m| JsValue::from_str(&m)));
        o.into()
    }
}
