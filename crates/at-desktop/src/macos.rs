//! AppKit stays in native.m. Borrowed buffers never outlive a bridge call.
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

pub mod popup;
#[cfg(test)]
#[path = "../../../tests/p43_macos.rs"]
mod tests;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Focus {
    pub window: isize,
    element: isize,
    pid: isize,
}

impl Focus {
    // The foreground process alone cannot distinguish two windows of the same app.
    pub fn stable(self) -> bool {
        self.window != 0
            && (self.pid == std::process::id() as isize
                || (self.window < 0 && self.element < 0)
                || (self.window > 0 && self.element > 0))
    }
}

unsafe extern "C" {
    fn at_focus(out: *mut Focus) -> bool;
    fn at_clipboard_focus(out: *mut Focus) -> bool;
    fn at_trusted(prompt: bool) -> bool;
    fn at_selected(focus: Focus, draft: bool, out: *mut u8, cap: usize) -> i32;
    fn at_key_event(key: u8, mods: u8, pressed: bool);
    fn at_held(key: u8, mods: u8) -> bool;
    fn at_button(keyboard: bool) -> bool;
    fn at_version() -> u32;
    fn at_read(out: *mut u8, cap: usize) -> i32;
    fn at_write(data: *const u8, len: usize, expected: u32) -> bool;
    fn at_watch(window: isize, callback: extern "C" fn()) -> bool;
    fn at_error(data: *const u8, len: usize);
}

pub fn profile_dir(profile: &str) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    home.is_absolute().then(|| {
        home.join("Library/Application Support/AigisType")
            .join(profile)
    })
}

pub fn owner(window: &tauri::WebviewWindow) -> tauri::Result<isize> {
    window.ns_window().map(|p| p as isize)
}

pub fn focus() -> Option<Focus> {
    let mut state = Focus::default();
    // SAFETY: out points to a writable repr(C) triple for this call.
    unsafe { at_focus(&mut state) }.then_some(state)
}

pub fn clipboard_focus() -> Option<Focus> {
    let mut state = Focus::default();
    // SAFETY: out is a writable repr(C) triple, borrowed only for this call.
    unsafe { at_clipboard_focus(&mut state) }.then_some(state)
}

pub fn accessibility() -> bool {
    unsafe { at_trusted(false) }
}

pub fn request_accessibility() {
    unsafe {
        at_trusted(true);
    }
}

pub fn key_event(key: u8, mods: u8, pressed: bool) {
    unsafe { at_key_event(key, mods, pressed) }
}

pub fn key_down(key: u8, mods: u8) -> bool {
    unsafe { at_held(key, mods) }
}

pub fn file_input_down(keyboard: bool) -> bool {
    unsafe { at_button(keyboard) }
}

pub fn startup_error(reason: &str) {
    unsafe {
        at_error(reason.as_ptr(), reason.len());
    }
}

type Lock = Arc<dyn Fn() + Send + Sync>;
static LOCK: OnceLock<Lock> = OnceLock::new();

extern "C" fn session_lock() {
    if let Some(lock) = LOCK.get() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lock()));
    }
}

pub fn watch_session(window: isize, lock: Lock) -> bool {
    // SAFETY: the main NSWindow is live during setup. The callback has process lifetime.
    LOCK.set(lock).is_ok() && unsafe { at_watch(window, session_lock) }
}

pub fn clipboard_version() -> u32 {
    unsafe { at_version() }
}

pub fn clipboard_write(_: isize, value: &str, expected: u32) -> Result<(), ()> {
    if !value.starts_with("AT2.") || value.len() > 1500 {
        return Err(());
    }
    unsafe { at_write(value.as_ptr(), value.len(), expected) }
        .then_some(())
        .ok_or(())
}

pub fn clipboard_read() -> Result<String, ()> {
    let mut bytes = vec![0; 2048];
    let n = unsafe { at_read(bytes.as_mut_ptr(), bytes.len()) };
    if n <= 0 || n as usize > bytes.len() {
        return Err(());
    }
    bytes.truncate(n as usize);
    String::from_utf8(bytes).map_err(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionError {
    Unsupported,
    Empty,
    Multiple,
    TooLong,
    FocusChanged,
    Provider,
    Timeout,
    Busy,
    Format,
}
use SelectionError::*;

impl SelectionError {
    pub fn hint(self, key: &str) -> String {
        let why = match self {
            Unsupported => "请检查辅助功能授权和当前应用的选区支持。",
            Empty => "请先选中一条密文。",
            Multiple => "仅支持一个选区。",
            TooLong => "选区过长。",
            FocusChanged => "当前焦点已改变。",
            Provider => "无法读取选区。",
            Timeout | Busy => "选区读取超时或仍在进行。",
            Format => "选区不是完整的 AT2 密文。",
        };
        format!("{why}\n请复制整条密文，再按住 {key}。")
    }
}

type Read<T> = Result<T, SelectionError>;

fn read_selection(state: Focus, editing: bool, valid: impl Fn() -> Read<()>) -> Read<String> {
    valid()?;
    let mut data = vec![0; if editing { 32768 } else { 2048 }];
    // SAFETY: native code copies at most cap bytes, without retaining the pointer.
    let n = unsafe { at_selected(state, editing, data.as_mut_ptr(), data.len()) };
    let status = match n {
        -1 => Err(Unsupported),
        -2 => Err(Empty),
        -3 => Err(Multiple),
        -4 => Err(TooLong),
        -5 => Err(FocusChanged),
        n if n > 0 && n as usize <= data.len() => valid(),
        _ => Err(Provider),
    };
    if let Err(e) = status {
        aigis_native::erase_bytes(&mut data);
        return Err(e);
    }
    data.truncate(n as usize);
    String::from_utf8(data).map_err(|err| {
        aigis_native::erase_bytes(&mut err.into_bytes());
        Format
    })
}

pub fn draft(state: Focus, valid: impl Fn() -> Read<()>) -> Read<String> {
    read_selection(state, true, valid)
}

pub fn selected_text(state: Focus, valid: impl Fn() -> Read<()>) -> Read<String> {
    read_selection(state, false, valid)
}
