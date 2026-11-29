//! The wasm exports the page calls (www/app.js). The JS asks for a buffer (`alloc`), copies the
//! canvas pixels into it, calls `process`, reads the pixels back and frees the buffer (`dealloc`).

use webapp_core::Filter;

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
