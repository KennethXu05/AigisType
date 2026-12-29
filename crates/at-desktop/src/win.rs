mod selection;
pub use selection::{draft, selected_text, SelectionError};
use std::sync::Arc;
use std::{mem::size_of, ptr, slice};
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
        RemoteDesktop::{
            WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
            NOTIFY_FOR_THIS_SESSION,
        },
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW,
            GetWindowThreadProcessId, IsWindowVisible, MessageBoxW, SetWindowLongPtrW,
            SetWindowPos, ShowWindow, GUITHREADINFO, GUI_INMENUMODE, GUI_SYSTEMMENUMODE,
            GWL_EXSTYLE, HWND_TOPMOST, MB_ICONERROR, MB_OK, SWP_NOACTIVATE, SW_HIDE,
            SW_SHOWNOACTIVATE, WM_ENDSESSION, WM_NCDESTROY, WM_POWERBROADCAST,
            WM_WTSSESSION_CHANGE, WS_EX_NOACTIVATE,
        },
    },
};

const CF_UNICODETEXT: u32 = 13;
pub const MAX_SOURCE: usize = 2048;

pub fn owner(window: &tauri::WebviewWindow) -> tauri::Result<isize> {
    Ok(window.hwnd()?.0 as isize)
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub window: isize,
    focused: isize,
    pid: u32,
}

pub fn focus() -> Option<Focus> {
    // SAFETY: Win32 fills the initialized size-tagged GUI thread record.
    unsafe {
        let front = GetForegroundWindow();
        if front.0.is_null() {
            return None;
        }
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(front, Some(&mut pid));
        if thread == 0 || pid == 0 {
            return None;
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut gui).ok()?;
        if gui.flags.0 & (GUI_INMENUMODE.0 | GUI_SYSTEMMENUMODE.0) != 0 {
            return None;
        }
        Some(Focus {
            window: front.0 as isize,
            focused: gui.hwndFocus.0 as isize,
            pid,
        })
    }
}

pub fn key_down(key: u8, mods: u8) -> bool {
    // SAFETY: these are individual modifier and registered shortcut keys.
    let down = |key| unsafe { GetAsyncKeyState(i32::from(key)) < 0 };
    down(u16::from(key))
        && (mods & 1 == 0 || down(VK_CONTROL.0))
        && (mods & 2 == 0 || down(VK_MENU.0))
        && (mods & 4 == 0 || down(VK_SHIFT.0))
        && (mods & 8 == 0 || down(VK_LWIN.0) || down(VK_RWIN.0))
}

pub fn file_input_down(keyboard: bool) -> bool {
    // VK_SPACE / VK_LBUTTON. Checked only during an explicit file reveal gesture.
    unsafe { GetAsyncKeyState(if keyboard { 0x20 } else { 1 }) < 0 }
}

pub fn startup_error(reason: &str) {
    let text: Vec<u16> =
        format!("AigisType 无法启动。请检查 WebView2 和便携目录的写入权限。\n\n{reason}")
            .encode_utf16()
            .chain([0])
            .collect();
    unsafe {
        MessageBoxW(
            None,
            windows::core::PCWSTR(text.as_ptr()),
            windows::core::w!("AigisType"),
            MB_ICONERROR | MB_OK,
        );
    }
}

struct Clipboard;
impl Clipboard {
    fn open(owner: Option<HWND>) -> Result<Self, ()> {
        // SAFETY: only one explicit read or write operation owns the clipboard until Drop.
        unsafe { OpenClipboard(owner) }.map_err(|_| ())?;
        Ok(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn clipboard_read() -> Result<String, ()> {
    let _clipboard = Clipboard::open(None)?;
    // SAFETY: the open clipboard keeps the Unicode text handle stable until CloseClipboard.
    unsafe {
        let handle = HGLOBAL(GetClipboardData(CF_UNICODETEXT).map_err(|_| ())?.0);
        let size = (GlobalSize(handle) / 2).min(MAX_SOURCE + 1);
        let data = GlobalLock(handle).cast::<u16>();
        if data.is_null() {
            return Err(());
        }
        let wide = slice::from_raw_parts(data, size);
        let result = wide
            .iter()
            .position(|unit| *unit == 0)
            .ok_or(())
            .and_then(|len| String::from_utf16(&wide[..len]).map_err(|_| ()));
        let _ = GlobalUnlock(handle);
        result
    }
}

pub fn clipboard_version() -> u32 {
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

pub fn clipboard_write(owner: isize, value: &str, expected: u32) -> Result<(), ()> {
    let text: Vec<_> = value.encode_utf16().chain([0]).collect();
    if text.len() > MAX_SOURCE + 1 {
        return Err(());
    }
    let _clipboard = Clipboard::open(Some(hwnd(owner)))?;
    if clipboard_version() != expected {
        return Err(());
    }
    // SAFETY: movable global memory is required by SetClipboardData.
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2).map_err(|_| ())?;
        let data = GlobalLock(handle).cast::<u16>();
        if data.is_null() {
            let _ = GlobalFree(Some(handle));
            return Err(());
        }
        ptr::copy_nonoverlapping(text.as_ptr(), data, text.len());
        let _ = GlobalUnlock(handle);
        if EmptyClipboard().is_err()
            || SetClipboardData(CF_UNICODETEXT, Some(HANDLE(handle.0))).is_err()
        {
            let _ = GlobalFree(Some(handle));
            return Err(());
        }
        // Clipboard owns the allocation on success.
    }
    Ok(())
}

pub fn show_popup(raw: isize, compact: bool) -> bool {
    // SAFETY: called on the application event thread with the current reveal window.
    unsafe {
        let window = hwnd(raw);
        let mut cursor = POINT::default();
        let (width, height) = if compact { (344, 36) } else { (442, 226) };
        if GetCursorPos(&mut cursor).is_err() {
            return false;
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let work = info.rcWork;
        let x = (cursor.x + 16).clamp(work.left, work.left.max(work.right - width));
        let y = (cursor.y + 20).clamp(work.top, work.top.max(work.bottom - height));
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
        if SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE,
        )
        .is_err()
        {
            return false;
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        IsWindowVisible(window).as_bool()
    }
}

pub fn hide_popup(raw: isize) {
    // SAFETY: called on the application event thread with the current reveal window.
    unsafe {
        let _ = ShowWindow(hwnd(raw), SW_HIDE);
    }
}

type SessionCallback = Arc<dyn Fn() + Send + Sync>;

pub fn watch_session(raw: isize, lock: SessionCallback) -> bool {
    let window = hwnd(raw);
    let context = Box::into_raw(Box::new(lock));
    // SAFETY: called on the owner thread. WM_NCDESTROY releases the unique boxed context.
    unsafe {
        if !SetWindowSubclass(window, Some(session_proc), 1, context as usize).as_bool() {
            drop(Box::from_raw(context));
            return false;
        }
        WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION).is_ok()
    }
}

unsafe extern "system" fn session_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // WM_WTSSESSION_CHANGE lock/logoff/remote disconnect, PBT_APMSUSPEND, and session ending.
    let lock = match message {
        WM_WTSSESSION_CHANGE => matches!(wparam.0, 4 | 6 | 7),
        WM_POWERBROADCAST => wparam.0 == 4,
        WM_ENDSESSION => wparam.0 != 0,
        _ => false,
    };
    if lock {
        let callback = unsafe { &*(data as *const SessionCallback) };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback()));
    }
    if message == WM_NCDESTROY {
        unsafe {
            let _ = WTSUnRegisterSessionNotification(window);
            let _ = RemoveWindowSubclass(window, Some(session_proc), id);
            drop(Box::from_raw(data as *mut SessionCallback));
        }
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}
