//! The C API: see include/station.h.
//!
//! A session isn't thread-safe: whoever has it uses it from one thread at a time.

use serde_json::{json, Value};
use station_core::rewind::THUMB;
use station_core::session::{lone_command, Session};
use station_core::Stop;
use std::ffi::{c_char, CStr, CString};
use std::slice;

fn string(s: String) -> *mut c_char {
    CString::new(s.replace('\0', "")).unwrap().into_raw()
}

unsafe fn bytes<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() || n == 0 { &[] } else { unsafe { slice::from_raw_parts(p, n) } }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_new(bios: *const u8, length: usize, error: *mut *mut c_char) -> *mut Session {
    match Session::new(unsafe { bytes(bios, length) }) {
        Ok(s) => Box::into_raw(Box::new(s)),
        Err(e) => {
            if !error.is_null() {
                unsafe { *error = string(e) };
            }
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_free(s: *mut Session) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn station_run(s: &mut Session, cycles: u64) -> i32 {
    match s.run(cycles) {
        Stop::Done => 0,
        Stop::Frame => 1,
        Stop::Debugger => 2,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn station_now(s: &Session) -> u64 {
    s.console.bus.now
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_frame(s: &Session, width: *mut u32, height: *mut u32, number: *mut u64) -> *const u32 {
    let f = &s.console.bus.gpu.frame;
    unsafe {
        *width = f.width as u32;
        *height = f.height as u32;
        *number = s.console.bus.gpu.frame_number;
    }
    f.pixels.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn station_refresh_rate(s: &Session) -> f64 {
    s.console.bus.gpu.refresh_rate()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_audio(s: &mut Session, out: *mut i16, max: usize) -> usize {
    let o = &mut s.console.bus.spu.output;
    let n = o.len().min(max) & !1;
    unsafe { std::ptr::copy_nonoverlapping(o.as_ptr(), out, n) };
    o.clear();
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_input(s: &mut Session, port: u32, kind: u8, buttons: u16, sticks: *const u8) {
    let v: [u8; 4] = unsafe { bytes(sticks, 4) }.try_into().unwrap_or([128; 4]);
    s.input(port as usize, kind, buttons, v);
}

#[unsafe(no_mangle)]
pub extern "C" fn station_rumble(s: &Session, port: u32) -> u32 {
    s.console.bus.sio.pads.get(port as usize).map_or(0, |p| p.rumble[0] as u32 | (p.rumble[1] as u32) << 8)
}

/// 0 idle, 1 seeking, 2 reading, 3 playing, 4 open, 5 empty.
#[unsafe(no_mangle)]
pub extern "C" fn station_drive(s: &Session) -> i32 {
    match s.console.bus.cdrom.state_name() {
        "Seeking" => 1,
        "Reading" => 2,
        "Playing" => 3,
        "Open" => 4,
        "Empty" => 5,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_command(s: *mut Session, name: *const c_char, arguments: *const c_char) -> *mut c_char {
    let word = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
    let a: Value = serde_json::from_str(&word(arguments)).unwrap_or(Value::Null);
    let r = match unsafe { s.as_mut() } {
        Some(s) => s.command(&word(name), &a),
        None => lone_command(&word(name), &a),
    };
    string(match r {
        Ok(v) => json!({"ok": v}).to_string(),
        Err(e) => json!({"error": e}).to_string(),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_peek(s: &Session, address: u32, out: *mut u8, length: usize) {
    s.peek(address, unsafe { slice::from_raw_parts_mut(out, length) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_poke(s: &mut Session, address: u32, data: *const u8, length: usize) -> bool {
    s.write(address, unsafe { bytes(data, length) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_vram(s: &Session, out: *mut u32) {
    let p = s.console.bus.gpu.vram_picture();
    unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), out, p.len()) };
}

/// # Safety
/// `out` must have room for 1024 x 512 values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_vram_raw(s: &Session, out: *mut u16) {
    let p = &s.console.bus.gpu.vram;
    unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), out, 1024 * 512) };
}

fn give(mut v: Vec<u8>, length: &mut usize) -> *mut u8 {
    v.shrink_to_fit();
    *length = v.len();
    Box::into_raw(v.into_boxed_slice()) as *mut u8
}

#[unsafe(no_mangle)]
pub extern "C" fn station_save_state(s: &mut Session, length: &mut usize) -> *mut u8 {
    give(s.console.save_state(), length)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_bytes_free(p: *mut u8, length: usize) {
    if !p.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, length)) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_load_state(s: &mut Session, data: *const u8, length: usize) -> *mut c_char {
    match s.load_state(unsafe { bytes(data, length) }) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => string(e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_insert_card(s: &mut Session, slot: u32, data: *const u8, length: usize) -> bool {
    s.insert_card(slot as usize, unsafe { bytes(data, length) }.to_vec())
}

#[unsafe(no_mangle)]
pub extern "C" fn station_card_writes(s: &Session, slot: u32) -> u64 {
    s.console.bus.sio.cards.get(slot as usize).map_or(0, |c| c.writes)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_card(s: &Session, slot: u32, out: *mut u8) -> bool {
    match s.console.bus.sio.cards.get(slot as usize) {
        Some(c) if c.data.len() == station_core::sio::CARD_SIZE => {
            unsafe { std::ptr::copy_nonoverlapping(c.data.as_ptr(), out, c.data.len()) };
            true
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn station_thumbnail(s: &Session, index: usize, out: *mut u32) -> u64 {
    match s.rewind.snapshots.get(index) {
        Some(p) => {
            unsafe { std::ptr::copy_nonoverlapping(p.thumbnail.as_ptr(), out, THUMB.0 * THUMB.1) };
            p.at
        }
        None => 0,
    }
}
