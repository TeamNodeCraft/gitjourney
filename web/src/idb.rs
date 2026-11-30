//! IndexedDB, as the page uses it: a database of one store, values got and put by key. Every
//! failure (private mode, blocked, a full disk) is no value: the page works without it.

use js_sys::Promise;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{IdbDatabase, IdbRequest, IdbTransactionMode};

thread_local! {
    /// each database opened (None: it couldn't be)
    static OPEN: RefCell<HashMap<String, Option<IdbDatabase>>> = RefCell::new(HashMap::new());
}

/// A request's result when it's done (undefined when it fails).
async fn done(req: &IdbRequest) -> JsValue {
    let p = Promise::new(&mut |resolve, _| {
        let (ok, bad) = (resolve.clone(), resolve);
        let r = req.clone();
        let ok = Closure::once_into_js(move || {
            let _ = ok.call1(&JsValue::NULL, &r.result().unwrap_or(JsValue::UNDEFINED));
        });
        let bad = Closure::once_into_js(move || {
            let _ = bad.call0(&JsValue::NULL);
        });
        req.set_onsuccess(Some(ok.unchecked_ref()));
        req.set_onerror(Some(bad.unchecked_ref()));
    });
    JsFuture::from(p).await.unwrap_or(JsValue::UNDEFINED)
}

/// The database `name` (version 1, its one store `store`), opened once a page.
pub async fn open(name: &str, store: &str) -> Option<IdbDatabase> {
    if let Some(db) = OPEN.with(|o| o.borrow().get(name).cloned()) {
        return db;
    }
    let db = (async {
        let factory = crate::dom::window().indexed_db().ok().flatten()?;
        let req = factory.open_with_u32(name, 1).ok()?;
        let store = store.to_string();
        let r = req.clone();
        let up = Closure::once_into_js(move || {
            if let Ok(db) = r.result() {
                let _ = db.unchecked_into::<IdbDatabase>().create_object_store(&store);
            }
        });
        req.set_onupgradeneeded(Some(up.unchecked_ref()));
        let p = Promise::new(&mut |resolve, _| {
            let (ok, bad, blocked) = (resolve.clone(), resolve.clone(), resolve);
            let r = req.clone();
            let ok = Closure::once_into_js(move || {
                let _ = ok.call1(&JsValue::NULL, &r.result().unwrap_or(JsValue::NULL));
            });
            let bad = Closure::once_into_js(move || {
                let _ = bad.call1(&JsValue::NULL, &JsValue::NULL);
            });
            let blocked = Closure::once_into_js(move || {
                let _ = blocked.call1(&JsValue::NULL, &JsValue::NULL);
            });
            req.set_onsuccess(Some(ok.unchecked_ref()));
            req.set_onerror(Some(bad.unchecked_ref()));
            req.set_onblocked(Some(blocked.unchecked_ref()));
        });
        let db = JsFuture::from(p).await.ok()?;
        db.dyn_into::<IdbDatabase>().ok()
    })
    .await;
    OPEN.with(|o| o.borrow_mut().insert(name.to_string(), db.clone()));
    db
}

pub async fn get(db: &IdbDatabase, store: &str, key: &str) -> JsValue {
    let Ok(tx) = db.transaction_with_str(store) else { return JsValue::UNDEFINED };
    let Ok(st) = tx.object_store(store) else { return JsValue::UNDEFINED };
    let Ok(req) = st.get(&JsValue::from_str(key)) else { return JsValue::UNDEFINED };
    done(&req).await
}

/// Puts a value (not waited for). Returns the store, for more in the same transaction.
pub fn put(db: &IdbDatabase, store: &str, key: &str, value: &JsValue) -> Option<web_sys::IdbObjectStore> {
    let tx = db.transaction_with_str_and_mode(store, IdbTransactionMode::Readwrite).ok()?;
    let st = tx.object_store(store).ok()?;
    st.put_with_key(value, &JsValue::from_str(key)).ok()?;
    Some(st)
}

/// Deletes, in `st`'s transaction, the entries `stale(value)` says are past keeping.
pub fn sweep(st: &web_sys::IdbObjectStore, stale: impl Fn(&JsValue) -> bool + 'static) {
    let Ok(req) = st.open_cursor() else { return };
    let r = req.clone();
    let step = Closure::<dyn FnMut()>::new(move || {
        let Ok(cur) = r.result() else { return };
        let Ok(cur) = cur.dyn_into::<web_sys::IdbCursorWithValue>() else { return };
        if stale(&cur.value().unwrap_or(JsValue::UNDEFINED)) {
            let _ = cur.delete();
        }
        let _ = cur.continue_();
    });
    req.set_onsuccess(Some(step.as_ref().unchecked_ref()));
    // (its own: called once an entry, until the cursor ends)
    step.forget();
}
