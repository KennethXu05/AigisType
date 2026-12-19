//! One-shot D01 compatibility check. No names, values, text ranges, clipboard,
//! profile, input injection or persistent log. Run separately from the tray app.
#![windows_subsystem = "windows"]

use std::time::{Duration, Instant};
use windows::{
    core::{w, HSTRING},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{
            Accessibility::*,
            Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
                VK_F8,
            },
            WindowsAndMessaging::{
                GetForegroundWindow, GetMessageW, KillTimer, MessageBoxW, SetTimer, IDOK, MB_OK,
                MB_OKCANCEL, MB_TOPMOST, MSG, WM_HOTKEY, WM_TIMER,
            },
        },
    },
};

const LIMIT: Duration = Duration::from_millis(750);
const MAX_NODES: usize = 32;

#[path = "selection_check/support.rs"]
mod support;
use support::Support;

fn inspect(window: isize, started: Instant) -> windows::core::Result<String> {
    // SAFETY: worker-local MTA. Walk only the foreground root's subtree, with
    // an explicit node limit. Never follow the root's own siblings.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let walker = automation.RawViewWalker()?;
        let root =
            automation.ElementFromHandle(windows::Win32::Foundation::HWND(window as *mut _))?;
        let mut stack = vec![root];
        let mut support = Support::default();
        while let Some(node) = stack.pop() {
            if started.elapsed() >= LIMIT || GetForegroundWindow().0 as isize != window {
                return Ok("窗口变化或超时，已停止。".into());
            }
            if support.total == MAX_NODES {
                return Ok(support.report(true));
            }
            support.inspect(&node)?;
            if support.total > 1 {
                if let Some(next) = optional_node(walker.GetNextSiblingElement(&node))? {
                    stack.push(next);
                }
            }
            if let Some(child) = optional_node(walker.GetFirstChildElement(&node))? {
                stack.push(child);
            }
        }
        Ok(support.report(false))
    }
}

fn optional_node(
    result: windows::core::Result<IUIAutomationElement>,
) -> windows::core::Result<Option<IUIAutomationElement>> {
    match result {
        Ok(node) => Ok(Some(node)),
        // windows-core 0.61 Type::from_abi returns Error::empty for S_OK + null.
        Err(e) if e.code().0 == 0 => Ok(None),
        Err(e) => Err(e),
    }
}

fn check() -> String {
    let started = Instant::now();
    let window = unsafe { GetForegroundWindow() }.0 as isize;
    if window == 0 {
        return "未找到前台窗口。".into();
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
            let result = inspect(window, started);
            CoUninitialize();
            let _ = tx.send(result);
        }
    });
    match rx.recv_timeout(LIMIT.saturating_sub(started.elapsed())) {
        Ok(Ok(result)) if unsafe { GetForegroundWindow() }.0 as isize == window => result,
        Ok(Err(e)) => format!("无法完成控件检查，系统错误 {:08X}。", e.code().0),
        _ => "窗口变化或超时，已停止。".into(),
    }
}

fn main() {
    // SAFETY: one thread-owned hotkey. The timer is a one-shot expiry, not polling.
    unsafe {
        let mods = MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT;
        let caption = w!("AigisType · 选区兼容性检查");
        if MessageBoxW(None, w!("点确定后，60 秒内切换到测试窗口，框选文字并按 Ctrl+Alt+Shift+F8。\n仅统计前台窗口的接口类型，最多 32 个控件。不读取文字或剪贴板。"), caption, MB_OKCANCEL | MB_TOPMOST) != IDOK {
            return;
        }
        if RegisterHotKey(None, 1, mods, VK_F8.0.into()).is_err() {
            MessageBoxW(None, w!("Ctrl+Alt+Shift+F8 已被占用。"), caption, MB_OK);
            return;
        }
        let timer = SetTimer(None, 0, 60_000, None);
        let mut msg = MSG::default();
        while timer != 0 && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HOTKEY || msg.message == WM_TIMER {
                break;
            }
        }
        let _ = UnregisterHotKey(None, 1);
        let _ = KillTimer(None, timer);
        if msg.message == WM_HOTKEY {
            MessageBoxW(None, &HSTRING::from(check()), caption, MB_OK | MB_TOPMOST);
        }
    }
}
