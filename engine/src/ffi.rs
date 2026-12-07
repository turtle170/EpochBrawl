//! The C ABI. Every entry point checks the handle and stops panics at the boundary.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::Engine;

pub const OK: i32 = 0;
pub const ERR: i32 = -1;

#[repr(C)]
pub struct SharedFrame {
    /// IOSurfaceRef on macOS.
    pub surface: *mut c_void,
    /// MTLSharedEvent on macOS.
    pub event: *mut c_void,
    /// Value the event holds once the frame is ready. The reader signals `value + 1`.
    pub value: u64,
    pub width: u32,
    pub height: u32,
    /// Which of the engine's buffers this is, so the host can cache imports.
    pub index: u32,
    /// Changes when the buffers are recreated.
    pub generation: u32,
}

unsafe fn with(engine: *mut Engine, f: impl FnOnce(&mut Engine) -> Result<(), String>) -> i32 {
    let Some(engine) = (unsafe { engine.as_mut() }) else {
        return ERR;
    };
    match catch_unwind(AssertUnwindSafe(|| f(engine))) {
        Ok(Ok(())) => OK,
        Ok(Err(message)) => {
            engine.error = message;
            ERR
        }
        Err(_) => {
            engine.error = "engine panicked".into();
            ERR
        }
    }
}

/// Copy `text` into `out` if it fits and return its length in bytes.
unsafe fn copy_out(text: &str, out: *mut u8, len: usize) -> i32 {
    if !out.is_null() && text.len() <= len {
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    }
    text.len() as i32
}

/// Returns null when the engine cannot start.
#[no_mangle]
pub extern "C" fn eb_create() -> *mut Engine {
    match catch_unwind(Engine::for_app) {
        Ok(Ok(engine)) => Box::into_raw(Box::new(engine)),
        Ok(Err(message)) => {
            eprintln!("EpochBrawl engine failed to start: {message}");
            std::ptr::null_mut()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `engine` must be null or a pointer from `eb_create` that has not been destroyed.
#[no_mangle]
pub unsafe extern "C" fn eb_destroy(engine: *mut Engine) {
    if !engine.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(engine) })));
    }
}

/// # Safety
/// `engine` must be a live engine pointer or null.
#[no_mangle]
pub unsafe extern "C" fn eb_resize(engine: *mut Engine, width: u32, height: u32) -> i32 {
    unsafe { with(engine, |e| e.resize(width, height)) }
}

/// Advance the game by `dt` seconds and draw into a shared buffer.
///
/// # Safety
/// `engine` must be a live engine pointer or null; `out` must be writable or null.
#[no_mangle]
pub unsafe extern "C" fn eb_frame_shared(engine: *mut Engine, dt: f32, out: *mut SharedFrame) -> i32 {
    unsafe {
        with(engine, |e| {
            let out = out.as_mut().ok_or("null output")?;
            *out = e.frame_shared(dt)?;
            Ok(())
        })
    }
}

/// Advance the game by `dt` seconds and copy BGRA pixels into `out`.
///
/// # Safety
/// `engine` must be a live engine pointer or null; `out` must hold `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn eb_frame_bgra(engine: *mut Engine, dt: f32, out: *mut u8, len: usize) -> i32 {
    unsafe {
        with(engine, |e| {
            if out.is_null() {
                return Err("null output".into());
            }
            e.frame_bgra(dt, std::slice::from_raw_parts_mut(out, len))
        })
    }
}

/// Run one JSON command.
///
/// # Safety
/// `json` must point to `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn eb_command(engine: *mut Engine, json: *const u8, len: usize) -> i32 {
    unsafe {
        with(engine, |e| {
            if json.is_null() {
                return Err("null command".into());
            }
            let text = std::str::from_utf8(std::slice::from_raw_parts(json, len)).map_err(|err| err.to_string())?;
            e.command(text)
        })
    }
}

/// Write the UI state as JSON. Returns the needed length, or -1. Nothing is written if `len` is too small.
///
/// # Safety
/// `engine` must be a live engine pointer or null; `out` must hold `len` bytes or be null.
#[no_mangle]
pub unsafe extern "C" fn eb_state(engine: *mut Engine, out: *mut u8, len: usize) -> i32 {
    let mut text = String::new();
    let status = unsafe {
        with(engine, |e| {
            text = e.state()?;
            Ok(())
        })
    };
    if status != OK {
        return ERR;
    }
    unsafe { copy_out(&text, out, len) }
}

/// # Safety
/// `engine` must be a live engine pointer or null; `out` must hold `len` bytes or be null.
#[no_mangle]
pub unsafe extern "C" fn eb_last_error(engine: *mut Engine, out: *mut u8, len: usize) -> i32 {
    match unsafe { engine.as_ref() } {
        Some(e) => unsafe { copy_out(&e.error, out, len) },
        None => ERR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_handle_is_an_error_not_a_crash() {
        unsafe {
            assert_eq!(eb_resize(std::ptr::null_mut(), 10, 10), ERR);
            assert_eq!(eb_command(std::ptr::null_mut(), b"{}".as_ptr(), 2), ERR);
            assert_eq!(eb_state(std::ptr::null_mut(), std::ptr::null_mut(), 0), ERR);
            eb_destroy(std::ptr::null_mut());
        }
    }
}
