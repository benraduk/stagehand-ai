//! Safe wrappers over the Objective-C media layer in `native/editainative.m`.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

extern "C" {
    fn ea_probe(path: *const c_char) -> *mut c_char;
    fn ea_decode_audio(
        path: *const c_char,
        n: *mut usize,
        cb: Option<extern "C" fn(f64, *mut c_void) -> c_int>,
        ud: *mut c_void,
        err: *mut *mut c_char,
    ) -> *mut f32;
    fn ea_thumbs(path: *const c_char, step_ms: c_int, out_h: c_int, dir: *const c_char, cb: Option<extern "C" fn(f64, *mut c_void) -> c_int>, ud: *mut c_void) -> *mut c_char;
    fn ea_export(plan: *const c_char, out: *const c_char, codec: *const c_char, cb: Option<extern "C" fn(f64, *mut c_void) -> c_int>, ud: *mut c_void) -> *mut c_char;
    fn ea_proxy(path: *const c_char, out: *const c_char, cb: Option<extern "C" fn(f64, *mut c_void) -> c_int>, ud: *mut c_void) -> *mut c_char;
    fn ea_trim_edit_menu();
    fn ea_free(p: *mut c_void);
    fn ea_player_new() -> *mut c_void;
    fn ea_player_free(p: *mut c_void);
    fn ea_player_set_plan(p: *mut c_void, plan: *const c_char, seek_ms: f64) -> *mut c_char;
    fn ea_player_status(p: *mut c_void) -> c_int;
    fn ea_player_play(p: *mut c_void);
    fn ea_player_pause(p: *mut c_void);
    fn ea_player_playing(p: *mut c_void) -> c_int;
    fn ea_player_seek(p: *mut c_void, ms: f64);
    fn ea_player_time(p: *mut c_void) -> f64;
    fn ea_player_frame(p: *mut c_void, w: c_int, h: c_int, rgba: *mut u8, force: c_int) -> c_int;
}

/// Progress sink: gets 0..100, returns `true` to cancel.
pub type Progress<'a> = &'a (dyn Fn(f64) -> bool + Sync);

extern "C" fn tramp(pct: f64, ud: *mut c_void) -> c_int {
    // SAFETY: `ud` always points at a `Progress` that outlives the native call.
    let f = unsafe { &*(ud as *const Progress) };
    c_int::from(f(pct))
}

fn cstr(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| "text contains a NUL byte".to_string())
}

fn take(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the native side returns a NUL-terminated strdup'd string.
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    unsafe { ea_free(p as *mut c_void) };
    Some(s)
}

pub fn trim_edit_menu() {
    unsafe { ea_trim_edit_menu() }
}

#[derive(serde::Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
}

pub fn probe(path: &str) -> Result<Probe, String> {
    let p = cstr(path)?;
    let json = take(unsafe { ea_probe(p.as_ptr()) }).ok_or("probe failed")?;
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
        return Err(e.to_string());
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// Mono 16 kHz PCM.
pub fn decode_audio(path: &str, progress: Progress) -> Result<Vec<f32>, String> {
    let p = cstr(path)?;
    let mut n = 0usize;
    let mut err: *mut c_char = std::ptr::null_mut();
    let cb: &Progress = &progress;
    let buf = unsafe { ea_decode_audio(p.as_ptr(), &mut n, Some(tramp), cb as *const Progress as *mut c_void, &mut err) };
    if buf.is_null() {
        return Err(take(err).unwrap_or_else(|| "audio decode failed".into()));
    }
    // SAFETY: `buf` holds `n` floats allocated with malloc.
    let v = unsafe { std::slice::from_raw_parts(buf, n) }.to_vec();
    unsafe { ea_free(buf as *mut c_void) };
    Ok(v)
}

/// Write a JPEG still every `step_ms` into `dir`, named `<index>.jpg`.
pub fn thumbs(path: &str, step_ms: i32, out_h: i32, dir: &str, progress: Progress) -> Result<(), String> {
    let (p, d) = (cstr(path)?, cstr(dir)?);
    let cb: &Progress = &progress;
    match take(unsafe { ea_thumbs(p.as_ptr(), step_ms, out_h, d.as_ptr(), Some(tramp), cb as *const Progress as *mut c_void) }) {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

pub fn export(plan: &str, out: &str, codec: &str, progress: Progress) -> Result<(), String> {
    let (p, o, c) = (cstr(plan)?, cstr(out)?, cstr(codec)?);
    let cb: &Progress = &progress;
    match take(unsafe { ea_export(p.as_ptr(), o.as_ptr(), c.as_ptr(), Some(tramp), cb as *const Progress as *mut c_void) }) {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

/// A 720p H.264 copy of a camera file for editing, same timing as the original.
pub fn proxy(path: &str, out: &str, progress: Progress) -> Result<(), String> {
    let (p, o) = (cstr(path)?, cstr(out)?);
    let cb: &Progress = &progress;
    match take(unsafe { ea_proxy(p.as_ptr(), o.as_ptr(), Some(tramp), cb as *const Progress as *mut c_void) }) {
        None => Ok(()),
        Some(e) => Err(e),
    }
}

/// AVPlayer playing the whole edit (every camera, cut as the plan says), with hardware decode and audio.
pub struct Player(*mut c_void);
// SAFETY: the native object is only ever used from the UI thread; it is moved there once.
unsafe impl Send for Player {}

impl Player {
    pub fn new() -> Self {
        Self(unsafe { ea_player_new() })
    }
    pub fn set_plan(&self, plan: &str, seek_ms: f64) -> Result<(), String> {
        let p = cstr(plan)?;
        match take(unsafe { ea_player_set_plan(self.0, p.as_ptr(), seek_ms) }) {
            None => Ok(()),
            Some(e) => Err(e),
        }
    }
    /// 0 loading, 1 ready, -1 failed
    pub fn status(&self) -> i32 {
        unsafe { ea_player_status(self.0) }
    }
    pub fn play(&self) {
        unsafe { ea_player_play(self.0) }
    }
    pub fn pause(&self) {
        unsafe { ea_player_pause(self.0) }
    }
    pub fn playing(&self) -> bool {
        unsafe { ea_player_playing(self.0) != 0 }
    }
    pub fn seek(&self, ms: f64) {
        unsafe { ea_player_seek(self.0, ms) }
    }
    pub fn time(&self) -> f64 {
        unsafe { ea_player_time(self.0) }
    }
    /// The current frame scaled into `buf` (RGBA, `w * h * 4`).
    pub fn frame(&self, w: usize, h: usize, buf: &mut Vec<u8>, force: bool) -> bool {
        buf.resize(w * h * 4, 0);
        unsafe { ea_player_frame(self.0, w as c_int, h as c_int, buf.as_mut_ptr(), c_int::from(force)) != 0 }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe { ea_player_free(self.0) }
    }
}
