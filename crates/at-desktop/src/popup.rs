use std::sync::atomic::{compiler_fence, AtomicIsize, AtomicUsize, Ordering};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
            FrameRect, InvalidateRect, SelectObject, SetBkMode, SetTextColor, CLIP_DEFAULT_PRECIS,
            DEFAULT_CHARSET, DEFAULT_QUALITY, DT_CALCRECT, DT_EDITCONTROL, DT_END_ELLIPSIS,
            DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
            TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, GetClientRect, GetWindowLongPtrW, LoadCursorW,
            RegisterClassW, SetWindowLongPtrW, GWLP_USERDATA, IDC_ARROW, MA_NOACTIVATE,
            WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WNDCLASSW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

static HANDLE: AtomicIsize = AtomicIsize::new(0);

pub struct Content {
    label: Vec<u16>,
    body: Vec<u16>,
    offset: i32,
    scroll_max: i32,
}

impl Content {
    pub fn new(label: &str, body: &str) -> Self {
        Self {
            label: label.encode_utf16().collect(),
            body: body.encode_utf16().collect(),
            offset: 0,
            scroll_max: 0,
        }
    }
}

impl Drop for Content {
    fn drop(&mut self) {
        for unit in self.label.iter_mut().chain(self.body.iter_mut()) {
            // SAFETY: each code unit is uniquely borrowed in this owned allocation.
            unsafe { std::ptr::write_volatile(unit, 0) };
        }
        compiler_fence(Ordering::SeqCst);
    }
}

pub fn initialize() -> windows::core::Result<()> {
    // SAFETY: only the desktop event thread creates and manipulates this window.
    unsafe {
        let module = GetModuleHandleW(PCWSTR::null())?;
        let instance = HINSTANCE(module.0);
        let name = w!("AigisTypePreviewNative");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            name,
            w!("AigisType · 临时查看"),
            WS_POPUP,
            0,
            0,
            442,
            226,
            None,
            None,
            Some(instance),
            None,
        )?;
        HANDLE.store(window.0 as isize, Ordering::Release);
    }
    Ok(())
}

static VERSION: AtomicUsize = AtomicUsize::new(0);

pub fn notice(app: &tauri::AppHandle, message: String) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if !show(Content::new(&message, "")) {
            return;
        }
        let current = VERSION.load(Ordering::Acquire);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let _ = handle.run_on_main_thread(move || {
                if VERSION.load(Ordering::Acquire) == current {
                    hide();
                }
            });
        });
    });
}

pub fn show(content: Content) -> bool {
    VERSION.fetch_add(1, Ordering::AcqRel);
    let compact = content.body.is_empty();
    let raw = HANDLE.load(Ordering::Acquire);
    if raw == 0 {
        return false;
    }
    let window = HWND(raw as *mut _);
    // SAFETY: only the desktop event thread replaces the unique content of this popup.
    unsafe {
        replace(window, Box::into_raw(Box::new(content)));
        let _ = InvalidateRect(Some(window), None, false);
    }
    if crate::win::show_popup(raw, compact) {
        true
    } else {
        hide();
        false
    }
}

pub fn hide() {
    let raw = HANDLE.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    crate::win::hide_popup(raw);
    // SAFETY: only the desktop event thread detaches and clears its content.
    unsafe { replace(HWND(raw as *mut _), std::ptr::null_mut()) };
}

unsafe fn replace(window: HWND, new: *mut Content) {
    let old = unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, new as isize) } as *mut Content;
    if !old.is_null() {
        // SAFETY: SetWindowLongPtrW detached the uniquely owned previous content.
        drop(unsafe { Box::from_raw(old) });
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(window, &mut paint) };
            if !dc.0.is_null() {
                let data = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut Content;
                // SAFETY: only this thread can attach, detach, or paint content.
                let content = unsafe { data.as_mut() };
                unsafe { paint_window(window, dc, content) };
            }
            let _ = unsafe { EndPaint(window, &paint) };
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEWHEEL => {
            let data = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut Content;
            if let Some(data) = unsafe { data.as_mut() } {
                let delta = i32::from((wp.0 >> 16) as i16);
                data.offset = (data.offset - delta / 2).clamp(0, data.scroll_max);
                let _ = unsafe { InvalidateRect(Some(window), None, false) };
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe { replace(window, std::ptr::null_mut()) };
            HANDLE.store(0, Ordering::Release);
            unsafe { DefWindowProcW(window, message, wp, lp) }
        }
        _ => unsafe { DefWindowProcW(window, message, wp, lp) },
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

unsafe fn paint_window(window: HWND, dc: HDC, data: Option<&mut Content>) {
    let mut client = RECT::default();
    if unsafe { GetClientRect(window, &mut client) }.is_err() {
        return;
    }
    let header = RECT {
        bottom: 36,
        ..client
    };
    let background = unsafe { CreateSolidBrush(rgb(248, 252, 249)) };
    let accent = unsafe { CreateSolidBrush(rgb(22, 61, 50)) };
    unsafe {
        FillRect(dc, &client, background);
        FillRect(dc, &header, accent);
        FrameRect(dc, &client, accent);
        let _ = DeleteObject(background.into());
        let _ = DeleteObject(accent.into());
    }
    let Some(data) = data else {
        return;
    };
    // Tightly bounded to one local popup. DrawText does not modify its buffers
    // unless DT_MODIFYSTRING is explicitly requested, which this renderer never uses.
    unsafe {
        let font = CreateFontW(
            -17,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            DEFAULT_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        );
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(230, 246, 239));
        let mut label = RECT {
            left: 14,
            top: 7,
            right: client.right - 14,
            bottom: 30,
        };
        DrawTextW(
            dc,
            &mut data.label,
            &mut label,
            DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if data.body.is_empty() {
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            return;
        }
        SetTextColor(dc, rgb(21, 39, 35));
        let mut body = RECT {
            left: 14,
            top: 48,
            right: client.right - 14,
            bottom: client.bottom - 10,
        };
        let mut measured = body;
        DrawTextW(
            dc,
            &mut data.body,
            &mut measured,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        data.scroll_max = (measured.bottom - body.bottom).max(0);
        data.offset = data.offset.min(data.scroll_max);
        let viewport = windows::Win32::Graphics::Gdi::SaveDC(dc);
        windows::Win32::Graphics::Gdi::IntersectClipRect(
            dc,
            body.left,
            body.top,
            body.right,
            body.bottom,
        );
        body.top -= data.offset;
        DrawTextW(
            dc,
            &mut data.body,
            &mut body,
            DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
        );
        let _ = windows::Win32::Graphics::Gdi::RestoreDC(dc, viewport);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}
