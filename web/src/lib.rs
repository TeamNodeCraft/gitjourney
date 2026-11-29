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

thread_local! {
    /// the last timeline_build's result, read through timeline_ptr until the next build
    static TIMELINE: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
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
