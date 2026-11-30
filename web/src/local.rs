//! A local repository: on a desktop browser that can hand the page a folder (Open, next to Track,
//! or a folder dropped on the page). Its .git is read here (localgit.js), nothing goes anywhere,
//! and it's shown as GitHub's would be, from its history; the playback plays it.

use crate::app::{self, present, set_status, status_text, Contrib, WEEK_S};
use crate::dom::{self, fmt, get, get_num, get_str, input, items, on, on_sel, q};
use crate::extras::{days_and_hours, sunday_of};
use crate::idb;
use crate::js;
use crate::state::{with, Author, Info, Local, LocalCommit, Timing};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{spawn_local, JsFuture};

fn window_has(name: &str) -> bool {
    js_sys::Reflect::has(&dom::window(), &name.into()).unwrap_or(false)
}

/// Whether this browser can hand the page a folder (and it's a desktop: a fine pointer).
fn can_open() -> bool {
    let picker = window_has("showDirectoryPicker") || js_sys::Reflect::has(&dom::make("input"), &"webkitdirectory".into()).unwrap_or(false);
    picker && dom::window().match_media("(pointer: fine)").ok().flatten().is_some_and(|m| m.matches())
}

/// The directory picker (Chrome, Edge): a promise of the folder's handle.
fn show_directory_picker() -> Result<js_sys::Promise, JsValue> {
    let w = dom::window();
    let f: js_sys::Function = get(&w, "showDirectoryPicker").dyn_into()?;
    let opts = dom::obj(&[("id", "gitjourney-repo".into()), ("mode", "read".into())]);
    Ok(f.call1(&w, &opts)?.unchecked_into())
}
async fn picked_dir() -> Result<JsValue, JsValue> {
    let handle = JsFuture::from(show_directory_picker()?).await?;
    JsFuture::from(js::git_dir_from_handle(&handle)).await
}

/// A local history as GitHub would give it: its contributors' weeks, its tags as releases, and the
/// panels' data (the year by day, weekday × hour in each author's own time, which git keeps). Lines
/// added and removed, and languages, need the files: not read.
fn overview(name: &str, hist: &JsValue) -> (Info, Vec<Contrib>, Vec<(String, f64, bool)>, Local) {
    let commits_js = get(hist, "commits");
    let list = items(&commits_js);
    let commits: Vec<LocalCommit> = list
        .iter()
        .map(|c| LocalCommit { sha: get_str(c, "sha").unwrap_or_default(), ts: get_num(c, "ts").unwrap_or(0.0), author: get_str(c, "author").unwrap_or_default(), msg: get_str(c, "msg").unwrap_or_default() })
        .collect();
    let tz: Vec<f64> = list.iter().map(|c| get_num(c, "tz").unwrap_or(0.0)).collect();
    let (first, last) = (commits.first().map_or(0.0, |c| c.ts), commits.last().map_or(0.0, |c| c.ts));
    let w0 = sunday_of(first);
    let n_weeks = ((sunday_of(last) - w0) / WEEK_S) as usize + 1;
    // (each author's commits a week, in the order they first come)
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Vec<u32>> = HashMap::new();
    for c in &commits {
        let counts = by.entry(c.author.clone()).or_insert_with(|| {
            order.push(c.author.clone());
            vec![0; n_weeks]
        });
        counts[((sunday_of(c.ts) - w0) / WEEK_S) as usize] += 1;
    }
    let mut contribs: Vec<(u32, Contrib)> = order
        .into_iter()
        .map(|login| {
            let counts = &by[&login];
            let total = counts.iter().sum();
            let weeks = counts.iter().enumerate().map(|(i, &c)| (w0 + i as f64 * WEEK_S, 0, 0, c)).collect();
            (total, Contrib { author: Author { login: Some(login), avatar: None, url: None }, weeks })
        })
        .collect();
    // (fewest first, as GitHub lists them)
    contribs.sort_by_key(|c| c.0);
    let (daily, punch) = days_and_hours(commits.iter().zip(&tz).map(|(c, &z)| (c.ts, z)));
    let releases = items(&get(hist, "tags")).iter().map(|t| (get_str(t, "name").unwrap_or_default(), get_num(t, "ts").unwrap_or(0.0), false)).collect();
    let info = Info {
        full_name: format!("{name} (local)"),
        name: name.to_string(),
        html_url: None,
        description: "A local repository, read on this computer.".into(),
        default_branch: get_str(hist, "branch").unwrap_or_else(|| "HEAD".into()),
        pushed_at: last,
        ..Info::default()
    };
    let local = Local { name: name.to_string(), commits_js, commits, daily, punch };
    (info, contribs.into_iter().map(|c| c.1).collect(), releases, local)
}

/// Opens the folder `get_dir` gives (None: nothing chosen) and shows it.
pub fn open_local(get_dir: impl std::future::Future<Output = Result<Option<JsValue>, JsValue>> + 'static) {
    let busy = with(|s| std::mem::replace(&mut s.loading, true));
    if busy {
        return;
    }
    spawn_local(async move {
        set_status("Opening the repository…", false);
        let r: Result<(), JsValue> = async {
            let Some(dir) = get_dir.await? else {
                if status_text() == "Opening the repository…" {
                    set_status("", false);
                }
                return Ok(());
            };
            let t0 = dom::now();
            let progress = Closure::<dyn Fn(String)>::new(|t: String| set_status(&t, false)).into_js_value();
            let hist = JsFuture::from(js::read_history(&dir, progress.unchecked_ref())).await?;
            let n = items(&get(&hist, "commits")).len();
            if n == 0 {
                return Err(dom::error("This repository has no commits on its current branch.", None));
            }
            let read_ms = dom::now() - t0;
            let name = get_str(&dir, "name").unwrap_or_default();
            set_status(&format!("{name}: {} commits, read from this computer.", fmt(n as f64)), false);
            // (shown as file://name: a page only ever learns a folder's name, not where it is)
            let address = format!("file://{name}");
            input("#repo").set_value(&address);
            input("#repo2").set_value(&address);
            dom::set_disabled("#go", false);
            let enc: String = js_sys::encode_uri_component(&address).into();
            let _ = dom::window().history().map(|h| h.replace_state_with_url(&JsValue::NULL, "", Some(&format!("?repo={enc}"))));
            let handle = get(&dir, "handle");
            if handle.is_truthy() {
                remember_folder(&name, handle);
            }
            // the whole overview from the history, as for a repository on GitHub, and its playback
            let (info, contribs, releases, local) = overview(&name, &hist);
            dom::add_class(&dom::document().body().expect("a body"), "local");
            present(&address, info, contribs, releases, false, Timing { fetch: read_ms, ..Timing::default() }, Some(local));
            dom::scroll_into(&q("#result"), web_sys::ScrollLogicalPosition::Start);
            Ok(())
        }
        .await;
        if let Err(e) = r {
            match get_str(&e, "name").as_deref() {
                Some("AbortError") => set_status("", false), // (the picker closed)
                Some("SecurityError") | Some("NotAllowedError") => set_status("The browser opens a folder only on a click: press Open to choose it.", true),
                _ => set_status(&dom::message(&e), true),
            }
        }
        with(|s| {
            s.loading = false;
            app::go_enabled(s);
        });
    });
}

// The folders opened here, kept by name (Chrome and Edge can keep a folder: its handle, in
// IndexedDB), so file://name opens one again; the browser asks for permission again when it must.
fn remember_folder(name: &str, handle: JsValue) {
    let key = name.to_lowercase();
    spawn_local(async move {
        if let Some(db) = idb::open("gitjourney-local", "folders").await {
            idb::put(&db, "folders", &key, &handle);
        }
    });
}
async fn folder_named(name: &str) -> Option<JsValue> {
    let db = idb::open("gitjourney-local", "folders").await?;
    let h = idb::get(&db, "folders", &name.to_lowercase()).await;
    (!h.is_undefined() && !h.is_null()).then_some(h)
}

/// A handle's read permission (asked for when `ask`): "granted" or not.
async fn permission(h: &JsValue, method: &str) -> Option<String> {
    let f: js_sys::Function = get(h, method).dyn_into().ok()?;
    let p = f.call1(h, &dom::obj(&[("mode", "read".into())])).ok()?;
    js::settle(p).await.ok()?.as_string()
}

/// file://name: the folder this browser opened under that name (asking for permission again if it
/// must), else the picker to choose it. `auto` (the page opening with it in its address): only if
/// the browser still allows it without asking, since asking needs a click.
pub fn open_named(name: String, auto: bool) {
    let address = format!("file://{name}");
    input("#repo").set_value(&address);
    input("#repo2").set_value(&address);
    dom::set_disabled("#go", false);
    open_local(async move {
        if let Some(h) = folder_named(&name).await {
            let mut p = permission(&h, "queryPermission").await;
            if p.as_deref() != Some("granted") && !auto {
                p = permission(&h, "requestPermission").await;
            }
            if p.as_deref() == Some("granted") {
                return JsFuture::from(js::git_dir_from_handle(&h)).await.map(Some);
            }
            if auto {
                set_status(&format!("Press Track to open file://{name} again (the browser asks first)."), false);
                return Ok(None);
            }
            return Err(dom::error(&format!("The browser didn’t give access to {name}. Press Track to ask again, or Open to pick it."), None));
        }
        if auto {
            set_status(&format!("This browser hasn’t opened a folder called {name}: press Open to pick it."), false);
            return Ok(None);
        }
        if !can_open() {
            return Err(dom::error("Opening a local repository needs a desktop browser.", None));
        }
        if window_has("showDirectoryPicker") {
            set_status(&format!("Choose the folder {name} (this browser hasn’t opened it before)…"), false);
            return picked_dir().await.map(Some);
        }
        q("#open-input").click();
        Ok(None)
    });
}

/// Open (in the hero, or the top bar's folder button): the folder picker.
fn pick_folder() {
    if window_has("showDirectoryPicker") {
        open_local(async { picked_dir().await.map(Some) });
    } else {
        q("#open-input").click();
    }
}

pub fn wire() {
    let ok = can_open();
    if ok {
        q("#open").set_hidden(false);
        q("#open2").set_hidden(false);
        input("#repo").set_placeholder("github.com/owner/repo, or open a folder");
        input("#repo2").set_placeholder("github.com/owner/repo, or open a folder");
    }
    on_sel("#open", "click", |_| pick_folder());
    on_sel("#open2", "click", |_| pick_folder());
    on_sel("#open-input", "change", |e| {
        let Some(el) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        if let Some(files) = el.files().filter(|f| f.length() > 0) {
            let files: JsValue = files.into();
            open_local(async move { Ok(Some(js::git_dir_from_files(&files))) });
        }
        el.set_value("");
    });
    if !ok {
        return;
    }
    // a folder dropped on the page
    let depth = Rc::new(Cell::new(0));
    let has_files = |e: &web_sys::Event| {
        let Some(dt) = e.dyn_ref::<web_sys::DragEvent>().and_then(|d| d.data_transfer()) else { return false };
        js_sys::Array::from(&dt.types()).iter().any(|t| t.as_string().as_deref() == Some("Files"))
    };
    let body = || dom::document().body().expect("a body");
    let win: web_sys::EventTarget = dom::window().into();
    let d = depth.clone();
    on(&win, "dragenter", move |e| {
        if has_files(&e) {
            d.set(d.get() + 1);
            dom::add_class(&body(), "drop-over");
        }
    });
    let d = depth.clone();
    on(&win, "dragleave", move |_| {
        d.set(d.get() - 1);
        if d.get() <= 0 {
            d.set(0);
            dom::remove_class(&body(), "drop-over");
        }
    });
    on(&win, "dragover", move |e| {
        if has_files(&e) {
            e.prevent_default();
        }
    });
    let d = depth;
    on(&win, "drop", move |e| {
        d.set(0);
        dom::remove_class(&body(), "drop-over");
        let Some(dt) = e.dyn_ref::<web_sys::DragEvent>().and_then(|d| d.data_transfer()) else { return };
        let list = dt.items();
        let Some(item) = (0..list.length()).filter_map(|i| list.get(i)).find(|i| i.kind() == "file") else { return };
        e.prevent_default();
        // (both asked for now: a drop's items are only readable during the event)
        let item: JsValue = item.into();
        let handle = get(&item, "getAsFileSystemHandle").dyn_into::<js_sys::Function>().ok().and_then(|f| f.call0(&item).ok());
        let files = if handle.is_none() { Some(js::files_from_drop(&item)) } else { None };
        open_local(async move {
            if let Some(h) = handle {
                let h = js::settle(h).await?;
                if get_str(&h, "kind").as_deref() != Some("directory") {
                    return Err(dom::error("Drop a folder: the repository’s folder.", None));
                }
                return JsFuture::from(js::git_dir_from_handle(&h)).await.map(Some);
            }
            let files = JsFuture::from(files.expect("asked for above")).await?;
            Ok(Some(js::git_dir_from_files(&files)))
        });
    });
}
