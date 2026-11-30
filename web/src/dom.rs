//! The page's plumbing: finding and making elements, reading plain JS objects, the browser's
//! number and date formatting (its locale, as the page always showed them), timers, listeners.

use js_sys::{Array, Date, Function, Object, Promise, Reflect};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlElement, HtmlInputElement, Window};

pub fn window() -> Window {
    web_sys::window().expect("a window")
}
pub fn document() -> Document {
    window().document().expect("a document")
}

/// The element `sel` picks, if the page has it.
pub fn find(sel: &str) -> Option<HtmlElement> {
    document().query_selector(sel).ok().flatten().and_then(|e| e.dyn_into().ok())
}
/// The element `sel` picks (index.html has it).
pub fn q(sel: &str) -> HtmlElement {
    find(sel).unwrap_or_else(|| panic!("index.html has no {sel}"))
}
pub fn q_as<T: JsCast>(sel: &str) -> T {
    q(sel).unchecked_into()
}
pub fn input(sel: &str) -> HtmlInputElement {
    q_as(sel)
}
/// Every element `sel` picks.
pub fn all(sel: &str) -> Vec<HtmlElement> {
    let Ok(list) = document().query_selector_all(sel) else { return vec![] };
    (0..list.length()).filter_map(|i| list.item(i)).filter_map(|n| n.dyn_into().ok()).collect()
}
pub fn make(tag: &str) -> HtmlElement {
    document().create_element(tag).expect("an element").unchecked_into()
}
/// A new element with a class.
pub fn make_class(tag: &str, class: &str) -> HtmlElement {
    let e = make(tag);
    e.set_class_name(class);
    e
}
pub fn set_text(sel: &str, text: &str) {
    q(sel).set_text_content(Some(text));
}
pub fn child(e: &Element, sel: &str) -> HtmlElement {
    e.query_selector(sel).ok().flatten().expect("the child").unchecked_into()
}
pub fn style(e: &HtmlElement, prop: &str, value: &str) {
    let _ = e.style().set_property(prop, value);
}
pub fn set_attr(e: &Element, name: &str, value: &str) {
    let _ = e.set_attribute(name, value);
}
pub fn toggle_class(e: &Element, class: &str, on: bool) {
    let _ = e.class_list().toggle_with_force(class, on);
}
pub fn add_class(e: &Element, class: &str) {
    let _ = e.class_list().add_1(class);
}
pub fn remove_class(e: &Element, class: &str) {
    let _ = e.class_list().remove_1(class);
}
pub fn set_disabled(sel: &str, on: bool) {
    let _ = Reflect::set(&q(sel), &"disabled".into(), &on.into());
}
pub fn clear(e: &Element) {
    e.set_inner_html("");
}
/// "smooth" scrolling into view, at `block` (start or nearest).
pub fn scroll_into(e: &Element, block: web_sys::ScrollLogicalPosition) {
    let o = web_sys::ScrollIntoViewOptions::new();
    o.set_behavior(web_sys::ScrollBehavior::Smooth);
    o.set_block(block);
    e.scroll_into_view_with_scroll_into_view_options(&o);
}

/// A listener for good (the page's own, never removed).
pub fn on(target: &web_sys::EventTarget, event: &str, f: impl FnMut(web_sys::Event) + 'static) {
    let c = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let _ = target.add_event_listener_with_callback(event, c.as_ref().unchecked_ref());
    c.forget();
}
pub fn on_sel(sel: &str, event: &str, f: impl FnMut(web_sys::Event) + 'static) {
    on(&q(sel), event, f);
}

// ------------------------------------------------------------ plain objects

pub fn get(o: &JsValue, k: &str) -> JsValue {
    if o.is_undefined() || o.is_null() {
        return JsValue::UNDEFINED;
    }
    Reflect::get(o, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
}
pub fn get_str(o: &JsValue, k: &str) -> Option<String> {
    get(o, k).as_string()
}
pub fn get_num(o: &JsValue, k: &str) -> Option<f64> {
    get(o, k).as_f64()
}
pub fn get_bool(o: &JsValue, k: &str) -> bool {
    get(o, k).is_truthy()
}
pub fn set(o: &JsValue, k: &str, v: impl Into<JsValue>) {
    let _ = Reflect::set(o, &JsValue::from_str(k), &v.into());
}
pub fn obj(fields: &[(&str, JsValue)]) -> JsValue {
    let o: JsValue = Object::new().into();
    for (k, v) in fields {
        set(&o, k, v.clone());
    }
    o
}
/// An array's items (none when it isn't one).
pub fn items(v: &JsValue) -> Vec<JsValue> {
    if Array::is_array(v) {
        Array::from(v).iter().collect()
    } else {
        vec![]
    }
}
/// An error's message (or the thing itself, as text).
pub fn message(e: &JsValue) -> String {
    get_str(e, "message").filter(|m| !m.is_empty()).or_else(|| e.as_string()).unwrap_or_else(|| format!("{e:?}"))
}
/// An Error with `status` (as GitHub's answer had it).
pub fn error(msg: &str, status: Option<u16>) -> JsValue {
    let e: JsValue = js_sys::Error::new(msg).into();
    if let Some(s) = status {
        set(&e, "status", s);
    }
    e
}

// ------------------------------------------------------------ time

pub fn now() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}
/// Seconds since the epoch.
pub fn epoch() -> f64 {
    Date::now() / 1000.0
}
/// An ISO 8601 time, as GitHub takes them.
pub fn iso(ts: f64) -> String {
    Date::new(&JsValue::from_f64(ts * 1000.0)).to_iso_string().into()
}
/// A time GitHub gave (ISO 8601) in seconds; NaN when there's none.
pub fn parse_time(s: Option<String>) -> f64 {
    s.map_or(f64::NAN, |s| Date::parse(&s) / 1000.0)
}
pub fn sleep(ms: u32) -> wasm_bindgen_futures::JsFuture {
    let p = Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms as i32);
    });
    wasm_bindgen_futures::JsFuture::from(p)
}
/// `f` after `ms` (a handle to clear it).
pub fn after(ms: i32, f: impl FnOnce() + 'static) -> i32 {
    let c = Closure::once_into_js(f);
    window().set_timeout_with_callback_and_timeout_and_arguments_0(c.unchecked_ref(), ms).unwrap_or(0)
}
pub fn cancel(handle: i32) {
    window().clear_timeout_with_handle(handle);
}

// ------------------------------------------------------------ the browser's formatting

thread_local! {
    static FMT: (JsValue, Function) = number_format(&[]);
    static COMPACT: (JsValue, Function) = number_format(&[("notation", "compact"), ("maximumFractionDigits", "1")]);
}

fn options(opts: &[(&str, &str)]) -> JsValue {
    let o: JsValue = Object::new().into();
    for (k, v) in opts {
        let v: JsValue = v.parse::<f64>().map(JsValue::from_f64).unwrap_or_else(|_| JsValue::from_str(v));
        set(&o, k, v);
    }
    o
}
fn number_format(opts: &[(&str, &str)]) -> (JsValue, Function) {
    let nf = js_sys::Intl::NumberFormat::new(&Array::new(), &options(opts).unchecked_into());
    let f = nf.format();
    (nf.into(), f)
}
/// The page's Intl.NumberFormat (handed to the playback, which formats with it too).
pub fn number_formatter() -> JsValue {
    FMT.with(|f| f.0.clone())
}
pub fn fmt(n: f64) -> String {
    FMT.with(|f| f.1.call1(&JsValue::NULL, &n.into()).ok().and_then(|s| s.as_string()).unwrap_or_default())
}
pub fn compact(n: f64) -> String {
    COMPACT.with(|f| f.1.call1(&JsValue::NULL, &n.into()).ok().and_then(|s| s.as_string()).unwrap_or_default())
}
/// A Date's `method` (toLocaleDateString, toLocaleString) in the browser's own locale.
fn locale(ts: f64, method: &str, opts: &[(&str, &str)]) -> String {
    let d: JsValue = Date::new(&JsValue::from_f64(ts * 1000.0)).into();
    let f: Function = get(&d, method).unchecked_into();
    f.call2(&d, &JsValue::UNDEFINED, &options(opts)).ok().and_then(|s| s.as_string()).unwrap_or_default()
}
pub const DAY_MONTH_YEAR: &[(&str, &str)] = &[("year", "numeric"), ("month", "short"), ("day", "numeric")];
pub const MONTH_YEAR: &[(&str, &str)] = &[("year", "numeric"), ("month", "short")];
/// A day as the page shows dates (`opts`: Intl's, as pairs).
pub fn date(ts: f64, opts: &[(&str, &str)]) -> String {
    locale(ts, "toLocaleDateString", opts)
}
pub fn date_time(ts: f64, opts: &[(&str, &str)]) -> String {
    locale(ts, "toLocaleString", opts)
}
/// A time of day, as the browser shows one.
pub fn time_of_day(ts: f64) -> String {
    locale(ts, "toLocaleTimeString", &[])
}
/// A time's local calendar fields: (year, month 0-11, day, hours).
pub fn local_fields(ts: f64) -> (i32, i32, i32, i32) {
    let d = Date::new(&JsValue::from_f64(ts * 1000.0));
    (d.get_full_year() as i32, d.get_month() as i32, d.get_date() as i32, d.get_hours() as i32)
}
/// A local time from its calendar fields (months and days past their ends roll over, as Date's do).
pub fn local_time(year: i32, month: i32, day: i32, hours: i32) -> f64 {
    Date::new_with_year_month_day_hr_min_sec(year as u32, month, day, hours, 0, 0).get_time() / 1000.0
}
pub fn utc_fields(ts: f64) -> (i32, i32, i32, i32) {
    let d = Date::new(&JsValue::from_f64(ts * 1000.0));
    (d.get_utc_full_year() as i32, d.get_utc_month() as i32, d.get_utc_date() as i32, d.get_utc_hours() as i32)
}

// ------------------------------------------------------------ storage (private mode: none)

pub fn local_storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}
pub fn session_storage() -> Option<web_sys::Storage> {
    window().session_storage().ok().flatten()
}
pub fn stored(key: &str) -> Option<String> {
    local_storage().and_then(|s| s.get_item(key).ok().flatten())
}
pub fn store(key: &str, value: &str) {
    if let Some(s) = local_storage() {
        let _ = s.set_item(key, value);
    }
}
