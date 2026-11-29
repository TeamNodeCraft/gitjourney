//! The wasm exports the pages call. The JS asks for a buffer (`alloc` / `alloc_u32`), copies its
//! input into it, calls the function, reads the result and frees the buffer.
//!
//! - Image filter (www/filter.js): `process` filters RGBA pixels in place.
//! - GitHub tracker (www/tracker.js): `timeline_build` turns packed per-contributor weekly stats
//!   into the flat f64 timeline at `timeline_ptr()` (layout: webapp_core::timeline::Timeline::encode).

use std::cell::RefCell;
use webapp_core::{timeline, Filter};

/// A buffer of `len` bytes in linear memory, for the JS to fill.
#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Frees a buffer from `alloc` of the same `len`.
///
/// # Safety
/// `ptr` and `len` must come from one `alloc` call, freed once.
#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len));
}

/// A buffer of `n` u32s (4-byte aligned), for the JS to fill.
#[no_mangle]
pub extern "C" fn alloc_u32(n: usize) -> *mut u32 {
    let mut buf = Vec::<u32>::with_capacity(n);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Frees a buffer from `alloc_u32` of the same `n`.
///
/// # Safety
/// `ptr` and `n` must come from one `alloc_u32` call, freed once.
#[no_mangle]
pub unsafe extern "C" fn dealloc_u32(ptr: *mut u32, n: usize) {
    drop(Vec::from_raw_parts(ptr, 0, n));
}

/// Applies filter `code` (0 grayscale, 1 invert, 2 brightness by `amount`) to `len` bytes of RGBA
/// pixels in place. Returns 0, or -1 for an unknown code.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `alloc`.
#[no_mangle]
pub unsafe extern "C" fn process(ptr: *mut u8, len: usize, code: u32, amount: i32) -> i32 {
    let Some(f) = Filter::from_code(code, amount) else { return -1 };
    f.apply(std::slice::from_raw_parts_mut(ptr, len));
    0
}

/// The last timeline_build's input, kept for leaderboard_build.
struct Stats {
    data: Vec<u32>,
    weeks: usize,
    contribs: usize,
}

thread_local! {
    /// the last timeline_build's result, read through timeline_ptr until the next build
    static TIMELINE: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
    static STATS: RefCell<Stats> = const { RefCell::new(Stats { data: Vec::new(), weeks: 0, contribs: 0 }) };
    /// the last leaderboard_build's result, read through leaderboard_ptr
    static BOARD: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

/// Ranks the contributors over weeks `from..to` of the stats the last timeline_build was given.
/// Returns the number of f64s at `leaderboard_ptr()` (5 per entry: index, commits, additions,
/// deletions, active weeks; most commits first), or -1 before any timeline_build.
#[no_mangle]
pub extern "C" fn leaderboard_build(from: usize, to: usize) -> i32 {
    STATS.with(|s| {
        let s = s.borrow();
        let Some(board) = timeline::leaderboard(s.weeks, s.contribs, &s.data, from, to) else { return -1 };
        BOARD.with(|out| {
            let mut out = out.borrow_mut();
            timeline::encode_board(&board, &mut out);
            out.len() as i32
        })
    })
}

thread_local! {
    /// days_summary / punch_summary / author_detail's result, read through result_ptr
    static RESULT: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

fn put_result(values: impl IntoIterator<Item = f64>) -> i32 {
    RESULT.with(|out| {
        let mut out = out.borrow_mut();
        out.clear();
        out.extend(values);
        out.len() as i32
    })
}

/// Where the last days_summary / punch_summary / author_detail's f64s are.
#[no_mangle]
pub extern "C" fn result_ptr() -> *const f64 {
    RESULT.with(|out| out.borrow().as_ptr())
}

/// Summarises `len` daily commit counts (oldest first): 7 f64s at result_ptr,
/// `[total, active, longest_streak, longest_end, current_streak, busiest, max]` (-1 for None).
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `alloc_u32`.
#[no_mangle]
pub unsafe extern "C" fn days_summary(ptr: *const u32, len: usize) -> i32 {
    let counts = if len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    let d = webapp_core::activity::days(counts);
    let o = |v: Option<usize>| v.map_or(-1.0, |v| v as f64);
    put_result([d.total as f64, d.active as f64, d.longest_streak as f64, o(d.longest_end), d.current_streak as f64, o(d.busiest), d.max as f64])
}

/// Summarises a 168-cell punch card (day * 24 + hour): 36 f64s at result_ptr,
/// `[total, peak_day, peak_hour, max, weekend, by_day x7, by_hour x24]`, or -1 for a bad length.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `alloc_u32`.
#[no_mangle]
pub unsafe extern "C" fn punch_summary(ptr: *const u32, len: usize) -> i32 {
    let cells = if len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    let Some(p) = webapp_core::activity::punch(cells) else { return -1 };
    let o = |v: Option<usize>| v.map_or(-1.0, |v| v as f64);
    let head = [p.total as f64, o(p.peak_day), o(p.peak_hour), p.max as f64, p.weekend as f64];
    put_result(head.into_iter().chain(p.by_day.map(|v| v as f64)).chain(p.by_hour.map(|v| v as f64)))
}

/// The trailing mean of `len` counts over `window` entries: `len` f64s at result_ptr.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `alloc_u32`.
#[no_mangle]
pub unsafe extern "C" fn rolling_mean(ptr: *const u32, len: usize, window: usize) -> i32 {
    let counts = if len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    put_result(webapp_core::activity::rolling_mean(counts, window).into_iter().map(|v| v as f64))
}

/// Contributor `index`'s detail over the stats the last timeline_build was given: 9 f64s at
/// result_ptr (timeline::encode_author), or -1.
#[no_mangle]
pub extern "C" fn author_detail(index: usize) -> i32 {
    STATS.with(|s| {
        let s = s.borrow();
        let Some(a) = timeline::author(s.weeks, s.contribs, &s.data, index) else { return -1 };
        let mut v = Vec::new();
        timeline::encode_author(&a, &mut v);
        put_result(v)
    })
}

/// Where the last leaderboard_build's f64s are.
#[no_mangle]
pub extern "C" fn leaderboard_ptr() -> *const f64 {
    BOARD.with(|out| out.borrow().as_ptr())
}

/// Builds the timeline from `len` packed u32s (`n_contrib` contributors x `n_weeks` weeks x
/// `[commits, additions, deletions]`). Returns the number of f64s at `timeline_ptr()`, or -1 when
/// `len` does not match the counts.
///
/// # Safety
/// `ptr..ptr+len` must be a buffer from `alloc_u32`.
#[no_mangle]
pub unsafe extern "C" fn timeline_build(ptr: *const u32, len: usize, n_weeks: usize, n_contrib: usize) -> i32 {
    let data = if len == 0 { &[][..] } else { std::slice::from_raw_parts(ptr, len) };
    let Some(t) = timeline::build(n_weeks, n_contrib, data) else { return -1 };
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        s.data.clear();
        s.data.extend_from_slice(data);
        (s.weeks, s.contribs) = (n_weeks, n_contrib);
    });
    TIMELINE.with(|out| {
        let mut out = out.borrow_mut();
        t.encode(&mut out);
        out.len() as i32
    })
}

/// Where the last timeline_build's f64s are.
#[no_mangle]
pub extern "C" fn timeline_ptr() -> *const f64 {
    TIMELINE.with(|out| out.borrow().as_ptr())
}
