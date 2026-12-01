//! GitHub's API: the visitor's token, the rate limit as GitHub last told it, and `gh`, every GET
//! the page makes (the playback, the history loader and the exports ask through it too). Answers
//! are kept on this device (IndexedDB) for an hour; one with an ETag is asked again conditionally,
//! and GitHub's 304 for it costs no quota.

use crate::dom::{self, error, get, get_num, get_str, obj, set};
use crate::idb;
use js_sys::{Function, Object, Uint8Array};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

pub const API: &str = "https://api.github.com";
/// GitHub's answers, kept on this device for an hour
const CACHE_MS: f64 = 60.0 * 60.0 * 1000.0;
/// (stale entries with an ETag are kept for a week: a conditional ask for them costs nothing)
const ETAG_MS: f64 = 7.0 * 86400.0 * 1000.0;
const TOKEN_KEY: &str = "gh-token";

#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub rem: f64,
    pub limit: f64,
    pub reset: f64,
}

thread_local! {
    // Each visitor may add their own token: GitHub then allows 5,000 requests an hour instead of
    // 60. It is sent only to api.github.com, kept in sessionStorage (this tab) or, when they ask,
    // in localStorage (this device), and never written into the page or a URL.
    static TOKEN: RefCell<String> = RefCell::new(
        dom::session_storage().and_then(|s| s.get_item(TOKEN_KEY).ok().flatten()).filter(|t| !t.is_empty())
            .or_else(|| dom::stored(TOKEN_KEY)).unwrap_or_default());
    static RATE: Cell<Option<Rate>> = const { Cell::new(None) };
    /// a copy in memory of what this page has read or written to the device's cache
    static ANSWERS: RefCell<HashMap<String, JsValue>> = RefCell::new(HashMap::new());
}

pub fn token() -> String {
    TOKEN.with(|t| t.borrow().clone())
}
pub fn has_token() -> bool {
    TOKEN.with(|t| !t.borrow().is_empty())
}
pub fn rate() -> Option<Rate> {
    RATE.with(|r| r.get())
}
pub fn set_rate(r: Option<Rate>) {
    RATE.with(|c| c.set(r));
}
pub fn rate_js() -> JsValue {
    rate().map_or(JsValue::NULL, |r| obj(&[("rem", r.rem.into()), ("limit", r.limit.into()), ("reset", r.reset.into())]))
}

pub fn store_token(value: &str, remember: bool) {
    TOKEN.with(|t| *t.borrow_mut() = value.to_string());
    let (session, local) = (dom::session_storage(), dom::local_storage());
    if let Some(s) = &session {
        let _ = s.remove_item(TOKEN_KEY);
    }
    if let Some(s) = &local {
        let _ = s.remove_item(TOKEN_KEY);
    }
    if !value.is_empty() {
        if let Some(s) = if remember { local } else { session } {
            let _ = s.set_item(TOKEN_KEY, value);
        }
    }
}
pub fn token_remembered() -> bool {
    dom::stored(TOKEN_KEY).is_some_and(|t| !t.is_empty())
}

fn headers(token: &str, accept: Option<&str>) -> web_sys::Headers {
    let h = plain_headers(token);
    let _ = h.append("Accept", accept.unwrap_or("application/vnd.github+json"));
    let _ = h.append("X-GitHub-Api-Version", "2022-11-28");
    h
}

/// Only the token, if any. A stats request is asked this way: GitHub keeps a ready copy of the
/// plain answer, while one asked with its JSON media type is made again, and for a repo as big
/// as torvalds/linux (71 MB of weekly stats) that runs past GitHub's ~10 s limit to a 504 without
/// CORS headers, which the browser can only call "Failed to fetch".
fn plain_headers(token: &str) -> web_sys::Headers {
    let h = web_sys::Headers::new().expect("headers");
    if !token.is_empty() {
        let _ = h.append("Authorization", &format!("Bearer {token}"));
    }
    h
}

async fn fetch(url: &str, init: &web_sys::RequestInit) -> Result<web_sys::Response, JsValue> {
    let r = JsFuture::from(dom::window().fetch_with_str_and_init(url, init)).await?;
    Ok(r.unchecked_into())
}

/// Checks a token with GitHub (/rate_limit costs nothing). Ok: its rate.
pub async fn check_token(value: &str) -> Result<Option<Rate>, String> {
    let init = web_sys::RequestInit::new();
    init.set_headers(&headers(value, None));
    init.set_cache(web_sys::RequestCache::NoStore);
    let r = fetch(&format!("{API}/rate_limit"), &init).await.map_err(|e| dom::message(&e))?;
    if r.status() == 401 {
        return Err("GitHub rejected this token (wrong, expired or revoked).".into());
    }
    if !r.ok() {
        return Err(format!("GitHub could not check the token ({}).", r.status()));
    }
    let j = JsFuture::from(r.json().map_err(|e| dom::message(&e))?).await.map_err(|e| dom::message(&e))?;
    let core = get(&get(&j, "resources"), "core");
    Ok(get_num(&core, "remaining").map(|rem| Rate { rem, limit: get_num(&core, "limit").unwrap_or(0.0), reset: get_num(&core, "reset").unwrap_or(0.0) }))
}

// ------------------------------------------------------------ the device's copy

async fn cache_entry(key: &str) -> Option<JsValue> {
    if let Some(c) = ANSWERS.with(|a| a.borrow().get(key).cloned()) {
        return Some(c);
    }
    let db = idb::open("gitjourney-api", "answers").await?;
    let c = idb::get(&db, "answers", key).await;
    if c.is_undefined() || c.is_null() {
        return None;
    }
    ANSWERS.with(|a| a.borrow_mut().insert(key.to_string(), c.clone()));
    Some(c)
}

fn cache_set(key: &str, d: &JsValue, etag: Option<String>) {
    let c = obj(&[("t", js_sys::Date::now().into()), ("etag", etag.map_or(JsValue::NULL, JsValue::from)), ("d", d.clone())]);
    ANSWERS.with(|a| a.borrow_mut().insert(key.to_string(), c.clone()));
    let key = key.to_string();
    wasm_bindgen_futures::spawn_local(async move {
        let Some(db) = idb::open("gitjourney-api", "answers").await else { return };
        let Some(st) = idb::put(&db, "answers", &key, &c) else { return };
        if js_sys::Math::random() < 0.05 {
            idb::sweep(&st, |v| {
                let max = if get(v, "etag").is_truthy() { ETAG_MS } else { CACHE_MS };
                js_sys::Date::now() - get_num(v, "t").unwrap_or(0.0) >= max
            });
        }
    });
}

// ------------------------------------------------------------ gh

/// How a GET is asked and read (see `gh`).
#[derive(Clone)]
pub struct Opts {
    /// a stats endpoint: GitHub answers 202 while it computes them, so it's asked again (backing off)
    pub stats: bool,
    /// told each time it waits for stats (0, 1, …)
    pub on_wait: Option<Rc<dyn Fn(u32)>>,
    /// kept on this device, and taken from it while fresh
    pub cache: bool,
    /// another media type, such as a compare's patch
    pub accept: Option<String>,
    /// the answer as text, not JSON
    pub text: bool,
    /// a text answer read as it streams in, given up past this size (status 413)
    pub max_bytes: f64,
    /// handed the text piece by piece as it arrives, instead of all of it at the end; false back
    /// gives the answer up (status 413)
    pub on_text: Option<Function>,
}
impl Default for Opts {
    fn default() -> Opts {
        Opts { stats: false, on_wait: None, cache: true, accept: None, text: false, max_bytes: 0.0, on_text: None }
    }
}
impl Opts {
    /// The options a JS caller gave: { stats, onWait, cache, accept, text, maxBytes, onText }.
    pub fn from_js(o: &JsValue) -> Opts {
        let on_wait = get(o, "onWait").dyn_into::<Function>().ok().map(|f| Rc::new(move |n: u32| {
            let _ = f.call1(&JsValue::NULL, &n.into());
        }) as Rc<dyn Fn(u32)>);
        Opts {
            stats: get(o, "stats").is_truthy(),
            on_wait,
            cache: !matches!(get(o, "cache").as_bool(), Some(false)),
            accept: get_str(o, "accept"),
            text: get(o, "text").is_truthy(),
            max_bytes: get_num(o, "maxBytes").unwrap_or(0.0),
            on_text: get(o, "onText").dyn_into::<Function>().ok(),
        }
    }
}

pub struct Answer {
    pub data: JsValue,
    pub cached: bool,
    pub requests: u32,
    pub link: Option<String>,
}
impl Answer {
    pub fn to_js(&self) -> JsValue {
        let o = obj(&[("data", self.data.clone()), ("cached", self.cached.into()), ("requests", self.requests.into())]);
        if let Some(l) = &self.link {
            set(&o, "link", l.as_str());
        }
        o
    }
}

/// A timer that aborts `ctl` (and says so) unless cleared first.
struct Guard {
    handle: i32,
}
impl Guard {
    fn new(ms: i32, ctl: &web_sys::AbortController, timed_out: &Rc<Cell<bool>>) -> Guard {
        let (ctl, t) = (ctl.clone(), timed_out.clone());
        Guard { handle: dom::after(ms, move || {
            t.set(true);
            ctl.abort();
        }) }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        dom::cancel(self.handle);
    }
}

/// GET `path` from GitHub's API (see `Opts`). Errors are Errors, with GitHub's `status` where it
/// gave one (504: it took too long, or its stream stalled).
pub async fn gh(path: &str, o: &Opts) -> Result<Answer, JsValue> {
    let key = format!("gh:{path}");
    let entry = if o.cache { cache_entry(&key).await } else { None };
    if let Some(e) = &entry {
        if js_sys::Date::now() - get_num(e, "t").unwrap_or(0.0) < CACHE_MS {
            return Ok(Answer { data: get(e, "d"), cached: true, requests: 0, link: None });
        }
    }
    let etag = entry.as_ref().and_then(|e| get_str(e, "etag")).filter(|t| !t.is_empty());
    let mut requests = 0;
    let mut attempt: u32 = 0;
    loop {
        let h = if o.stats && o.accept.is_none() { plain_headers(&token()) } else { headers(&token(), o.accept.as_deref()) };
        // (conditional, with the ETag: GitHub's 304 Not Modified costs no quota)
        if let (true, Some(t)) = (o.cache, &etag) {
            let _ = h.append("If-None-Match", t);
        }
        let ctl = web_sys::AbortController::new()?;
        let init = web_sys::RequestInit::new();
        init.set_headers(&h);
        init.set_signal(Some(&ctl.signal()));
        // (a hung connection given up: 35 s to the first byte of a text, 20 s of JSON)
        let timed_out = Rc::new(Cell::new(false));
        let r = {
            let _g = Guard::new(if o.text { 35_000 } else { 20_000 }, &ctl, &timed_out);
            match fetch(&format!("{API}{path}"), &init).await {
                Ok(r) => r,
                Err(e) if timed_out.get() => {
                    let _ = e;
                    return Err(error("GitHub took too long to respond.", Some(504)));
                }
                // (no answer the browser may read: offline, or a GitHub error page without CORS
                // headers, as its 504 when a big repo's stats take too long to make; stats are
                // asked once more, as GitHub may have them ready by then)
                Err(_) if o.stats && attempt < 2 => {
                    if let Some(w) = &o.on_wait {
                        w(attempt);
                    }
                    let _ = dom::sleep(if attempt == 0 { 3000 } else { 6000 }).await;
                    attempt += 1;
                    continue;
                }
                Err(_) => {
                    let msg = if o.stats { "GitHub did not answer with this repo’s stats (it may have timed out making them for a repo this big). Try again in a minute." } else { "Could not reach GitHub (offline, or GitHub did not answer)." };
                    return Err(error(msg, None));
                }
            }
        };
        let hd = r.headers();
        if let Ok(Some(rem)) = hd.get("x-ratelimit-remaining") {
            let n = |k: &str| hd.get(k).ok().flatten().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            set_rate(Some(Rate { rem: rem.parse().unwrap_or(0.0), limit: n("x-ratelimit-limit"), reset: n("x-ratelimit-reset") }));
            crate::app::show_token_state();
        }
        let status = r.status();
        if let (304, Some(e)) = (status, &entry) {
            let d = get(e, "d");
            cache_set(&key, &d, hd.get("etag").ok().flatten().or(etag.clone()));
            return Ok(Answer { data: d, cached: true, requests: 0, link: None });
        }
        requests += 1;
        if status == 202 && o.stats {
            if attempt >= 4 {
                return Err(error("GitHub is still computing this repo’s stats. Try again in a minute.", None));
            }
            if let Some(w) = &o.on_wait {
                w(attempt);
            }
            let _ = dom::sleep([2500, 4500, 7000, 10000].get(attempt as usize).copied().unwrap_or(10000)).await;
            attempt += 1;
            continue;
        }
        if status == 204 {
            return Ok(Answer { data: js_sys::Array::new().into(), cached: false, requests, link: None });
        }
        if status == 401 && has_token() {
            return Err(error("GitHub rejected your saved token (expired or revoked). Remove it or add a new one.", None));
        }
        if status == 404 {
            let msg = if path.contains("/compare/") { "GitHub found no common ancestor for that comparison." } else { "Repository not found (it may be private)." };
            return Err(error(msg, Some(404)));
        }
        if status == 403 || status == 429 {
            let rt = rate();
            // (the secondary limit, on too many requests at once while quota remains: back off, again)
            if rt.is_some_and(|r| r.rem > 0.0) && attempt < 2 {
                let after = hd.get("retry-after").ok().flatten().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
                let ms = (after * 1000.0).max(if attempt == 0 { 4000.0 } else { 10000.0 }).min(15000.0);
                let _ = dom::sleep(ms as u32).await;
                attempt += 1;
                continue;
            }
            let at = |r: &Rate| dom::time_of_day(r.reset);
            let msg = match rt {
                Some(r) if r.rem == 0.0 && has_token() => format!("GitHub API rate limit reached ({}/hour). It resets at {}.", dom::fmt(r.limit), at(&r)),
                Some(r) if r.rem == 0.0 => format!("GitHub’s limit of {} requests an hour without a token is used up. It resets at {}. Add a token to get 5,000 an hour.", r.limit, at(&r)),
                _ => format!("GitHub refused the request ({status})."),
            };
            return Err(error(&msg, None));
        }
        if !r.ok() {
            // (422 on a compare: too big or too slow for GitHub to make; the caller asks for less)
            let msg = if status == 422 {
                let t = match r.text() {
                    Ok(p) => JsFuture::from(p).await.ok().and_then(|t| t.as_string()).unwrap_or_default(),
                    Err(_) => String::new(),
                };
                format!("GitHub could not make that comparison ({}).", t.chars().take(120).collect::<String>())
            } else {
                format!("GitHub API error {status}.")
            };
            return Err(error(&msg, Some(status)));
        }
        let data: JsValue = if o.text && (o.max_bytes > 0.0 || o.on_text.is_some()) && r.body().is_some() {
            read_stream(&r, o, &ctl, &timed_out).await?
        } else {
            // (a whole answer read at once: given as long again as the wait for its first byte)
            let _g = Guard::new(if o.text { 35_000 } else { 20_000 }, &ctl, &timed_out);
            let p = if o.text { r.text()? } else { r.json()? };
            match JsFuture::from(p).await {
                Ok(d) => d,
                Err(_) if timed_out.get() => return Err(error("GitHub took too long to send its answer.", Some(504))),
                // (cut short: GitHub has ended a big repo's stats part-way, as broken JSON)
                Err(_) if o.stats && attempt < 1 => {
                    attempt += 1;
                    continue;
                }
                Err(_) if o.stats => return Err(error("GitHub sent this repo’s stats cut short. Try again in a minute.", None)),
                Err(e) => return Err(e),
            }
        };
        if o.cache {
            cache_set(&key, &data, hd.get("etag").ok().flatten());
        }
        let link = hd.get("link").ok().flatten();
        return Ok(Answer { data, cached: false, requests, link });
    }
}

/// A text answer as it streams in: to `on_text` piece by piece ("" back), or whole; given up past
/// `max_bytes` (413), or when a piece takes 18 s to come (504).
async fn read_stream(r: &web_sys::Response, o: &Opts, ctl: &web_sys::AbortController, timed_out: &Rc<Cell<bool>>) -> Result<JsValue, JsValue> {
    let body = r.body().expect("checked");
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    let dec = web_sys::TextDecoder::new()?;
    let stream = web_sys::TextDecodeOptions::new();
    stream.set_stream(true);
    let mut whole = String::new();
    let mut n = 0.0;
    loop {
        let chunk = {
            let _g = Guard::new(18_000, ctl, timed_out);
            match JsFuture::from(reader.read()).await {
                Ok(c) => c,
                Err(_) if timed_out.get() => return Err(error("GitHub stream stalled.", Some(504))),
                Err(e) => return Err(e),
            }
        };
        if get(&chunk, "done").is_truthy() {
            break;
        }
        let value: Uint8Array = get(&chunk, "value").unchecked_into();
        n += value.length() as f64;
        if o.max_bytes > 0.0 && n > o.max_bytes {
            ctl.abort();
            return Err(error(&format!("GitHub's answer passed {} MB.", (o.max_bytes / 1e6).round()), Some(413)));
        }
        let text = dec.decode_with_buffer_source_and_options(value.unchecked_ref::<Object>(), &stream)?;
        if let Some(f) = &o.on_text {
            if f.call1(&JsValue::NULL, &JsValue::from_str(&text)).ok().and_then(|v| v.as_bool()) == Some(false) {
                ctl.abort();
                return Err(error("A single commit patch exceeded the size limit.", Some(413)));
            }
        } else {
            whole.push_str(&text);
        }
    }
    let rest = dec.decode()?;
    if let Some(f) = &o.on_text {
        let _ = f.call1(&JsValue::NULL, &JsValue::from_str(&rest));
        Ok(JsValue::from_str(""))
    } else {
        whole.push_str(&rest);
        Ok(JsValue::from_str(&whole))
    }
}

/// `gh` for the JS modules: gh(path, opts) → a promise of { data, cached, requests, link }.
pub fn gh_function() -> Function {
    let f = Closure::<dyn Fn(String, JsValue) -> js_sys::Promise>::new(|path: String, opts: JsValue| {
        wasm_bindgen_futures::future_to_promise(async move {
            let a = gh(&path, &Opts::from_js(&opts)).await?;
            Ok(a.to_js())
        })
    });
    f.into_js_value().unchecked_into()
}

// ------------------------------------------------------------ GraphQL

const HISTORY_Q: &str = "query($owner:String!,$name:String!,$cursor:String,$since:GitTimestamp,$until:GitTimestamp){
  repository(owner:$owner,name:$name){defaultBranchRef{target{... on Commit{
    history(first:100,after:$cursor,since:$since,until:$until){
      totalCount pageInfo{hasNextPage endCursor} nodes{oid authoredDate additions deletions}}}}}}}";

/// A page of the default branch's history, with each commit's lines added and removed.
pub async fn history_page(variables: &JsValue, signal: &web_sys::AbortSignal) -> Result<JsValue, JsValue> {
    let h = headers(&token(), None);
    let _ = h.append("Content-Type", "application/json");
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_headers(&h);
    init.set_signal(Some(signal));
    let body = js_sys::JSON::stringify(&obj(&[("query", HISTORY_Q.into()), ("variables", variables.clone())]))?;
    init.set_body(&body);
    let r = fetch(&format!("{API}/graphql"), &init).await?;
    if r.status() == 401 {
        return Err(error("GitHub rejected the token.", None));
    }
    let j = match r.json() {
        Ok(p) => JsFuture::from(p).await.unwrap_or_else(|_| Object::new().into()),
        Err(_) => Object::new().into(),
    };
    if !r.ok() {
        return Err(error(&get_str(&j, "message").unwrap_or_else(|| format!("GitHub GraphQL answered {}", r.status())), None));
    }
    let repo = get(&get(&j, "data"), "repository");
    let errors = dom::items(&get(&j, "errors"));
    if !errors.is_empty() && (repo.is_undefined() || repo.is_null()) {
        return Err(error(&get_str(&errors[0], "message").unwrap_or_else(|| "GraphQL error".into()), None));
    }
    Ok(get(&get(&get(&repo, "defaultBranchRef"), "target"), "history"))
}
