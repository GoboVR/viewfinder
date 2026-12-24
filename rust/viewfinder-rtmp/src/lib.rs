//! Viewfinder RTMP streaming library.
//!
//! C ABI for Unity (`DllImport("viewfinder_rtmp")`). All functions are safe to call from any
//! thread; packets are queued and sent on the library's own worker thread, never on the render loop.

pub mod client;
pub mod flv;
pub mod url;

use std::ffi::{c_char, c_int, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

use client::{StreamHandle, VfStats};

pub use client::{
    STATE_CONNECTING, STATE_ERROR, STATE_IDLE, STATE_LIVE, STATE_RECONNECTING,
};

#[no_mangle]
pub extern "C" fn vf_rtmp_create() -> *mut StreamHandle {
    match catch_unwind(|| Box::into_raw(Box::new(StreamHandle::new()))) {
        Ok(p) => p,
        Err(_) => ptr::null_mut(),
    }
}

/// # Safety
/// `handle` must come from `vf_rtmp_create` and not be used after `vf_rtmp_destroy`.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_destroy(handle: *mut StreamHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        drop(Box::from_raw(handle));
    }));
}

unsafe fn cstr_to_string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

/// Start streaming. `url` is a full RTMP URL or a base URL; `key` may be empty if the URL has the
/// key, or the stream key if the URL is the base. Returns 0 on success, -1 on a bad URL/key.
/// # Safety
/// Pointers must be valid NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_start(handle: *mut StreamHandle, url: *const c_char, key: *const c_char) -> c_int {
    if handle.is_null() {
        return -1;
    }
    let url = cstr_to_string(url);
    let key = cstr_to_string(key);
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.start(&url, &key))) {
        Ok(r) => r as c_int,
        Err(_) => -1,
    }
}

/// # Safety
/// `handle` must be valid.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_stop(handle: *mut StreamHandle) {
    if handle.is_null() {
        return;
    }
    let h = &*handle;
    let _ = catch_unwind(AssertUnwindSafe(|| h.stop()));
}

/// Push one H.264 access unit (Annex-B or length-prefixed). Copies the data.
/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_push_video(
    handle: *mut StreamHandle,
    data: *const u8,
    len: usize,
    pts_us: i64,
    keyframe: c_int,
) -> c_int {
    if handle.is_null() || data.is_null() || len == 0 {
        return -1;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.push_video(bytes, pts_us, keyframe != 0))) {
        Ok(r) => r as c_int,
        Err(_) => -1,
    }
}

/// Push one raw AAC access unit. Copies the data.
/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_push_audio(
    handle: *mut StreamHandle,
    data: *const u8,
    len: usize,
    pts_us: i64,
) -> c_int {
    if handle.is_null() || data.is_null() || len == 0 {
        return -1;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.push_audio(bytes, pts_us))) {
        Ok(r) => r as c_int,
        Err(_) => -1,
    }
}

/// Give the video SPS/PPS (Annex-B) so the library can build the AVC config record.
/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_set_video_config(handle: *mut StreamHandle, data: *const u8, len: usize) -> c_int {
    if handle.is_null() || data.is_null() || len == 0 {
        return -1;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.set_video_config(bytes))) {
        Ok(r) => r as c_int,
        Err(_) => -1,
    }
}

/// Give the 2-byte AAC AudioSpecificConfig.
/// # Safety
/// `data` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_set_audio_config(handle: *mut StreamHandle, data: *const u8, len: usize) -> c_int {
    if handle.is_null() || data.is_null() || len == 0 {
        return -1;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.set_audio_config(bytes))) {
        Ok(r) => r as c_int,
        Err(_) => -1,
    }
}

/// # Safety
/// `out` must point to a valid `VfStats`.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_get_stats(handle: *mut StreamHandle, out: *mut VfStats) -> c_int {
    if handle.is_null() || out.is_null() {
        return -1;
    }
    let h = &*handle;
    match catch_unwind(AssertUnwindSafe(|| h.stats())) {
        Ok(s) => {
            *out = s;
            0
        }
        Err(_) => -1,
    }
}

/// Copy the last error text into `buf` (NUL-terminated). Returns the length, or -1.
/// # Safety
/// `buf` must point to `len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_last_error(handle: *mut StreamHandle, buf: *mut c_char, len: c_int) -> c_int {
    if handle.is_null() || buf.is_null() || len <= 0 {
        return -1;
    }
    let h = &*handle;
    let msg = match catch_unwind(AssertUnwindSafe(|| h.last_error())) {
        Ok(m) => m,
        Err(_) => return -1,
    };
    let bytes = msg.as_bytes();
    let max = (len as usize).saturating_sub(1);
    let n = bytes.len().min(max);
    for i in 0..n {
        *buf.add(i) = bytes[i] as c_char;
    }
    *buf.add(n) = 0;
    n as c_int
}

/// Parse a stream URL + key into app / stream key (for the tablet UI to show them). Writes two
/// NUL-terminated strings into `app_buf` and `key_buf`. Returns 0 on success, -1 on a bad URL.
/// # Safety
/// All buffers must be valid and large enough (`app_len`, `key_len` include the NUL).
#[no_mangle]
pub unsafe extern "C" fn vf_rtmp_parse_url(
    url: *const c_char,
    key: *const c_char,
    app_buf: *mut c_char,
    app_len: c_int,
    key_buf: *mut c_char,
    key_len: c_int,
) -> c_int {
    let url = cstr_to_string(url);
    let key = cstr_to_string(key);
    match url::parse_rtmp_url(&url, &key) {
        Ok(parsed) => {
            write_cstr(&parsed.app, app_buf, app_len);
            write_cstr(&parsed.stream_key, key_buf, key_len);
            0
        }
        Err(_) => -1,
    }
}

unsafe fn write_cstr(s: &str, buf: *mut c_char, len: c_int) {
    if buf.is_null() || len <= 0 {
        return;
    }
    let bytes = s.as_bytes();
    let max = (len as usize).saturating_sub(1);
    let n = bytes.len().min(max);
    for i in 0..n {
        *buf.add(i) = bytes[i] as c_char;
    }
    *buf.add(n) = 0;
}
