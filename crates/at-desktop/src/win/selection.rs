use super::{focus, hwnd, Focus, MAX_SOURCE};
use windows::Win32::UI::Accessibility::{
    IUIAutomationValuePattern, UIA_EditControlTypeId, UIA_IsReadOnlyAttributeId, UIA_ValuePatternId,
};
#[cfg(test)]
#[path = "../../../../tests/p3_selection.rs"]
mod tests;
use windows::Win32::{
    Foundation::POINT,
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED, SAFEARRAY,
    },
    System::Ole::{
        SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
        SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayGetVartype,
    },
    System::Variant::VT_R8,
    UI::{
        Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextChildPattern,
            IUIAutomationTextPattern, IUIAutomationTextPattern2, IUIAutomationTextRange,
            TextPatternRangeEndpoint_End as END, TextPatternRangeEndpoint_Start as START,
            UIA_TextChildPatternId, UIA_TextPattern2Id, UIA_TextPatternId,
        },
        WindowsAndMessaging::{
            GetAncestor, GetPhysicalCursorPos, WindowFromPhysicalPoint, GA_ROOT,
        },
    },
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SelectionError {
    Unsupported,
    Empty,
    Multiple,
    TooLong,
    OtherWindow,
    NoPosition,
    Outside,
    FocusChanged,
    Provider,
    Timeout,
    Busy,
    Format,
}
use SelectionError::*;
type Read<T> = Result<T, SelectionError>;

impl SelectionError {
    pub fn hint(self, shift: bool) -> String {
        let reason = match self {
            Unsupported => "D01 未取得文本选区接口。",
            Empty => "D02 未读到选中文字。",
            Multiple => "D03 请只框选一条密文。",
            TooLong => "D04 选区过长。",
            OtherWindow => "D05A 无法确认鼠标在当前窗口内。",
            NoPosition => "D05B 控件未提供可核对的选区位置。",
            Outside => "D05C 鼠标位置与选区不符，请移到高亮文字中间。",
            FocusChanged => "D06 无法确认选区属于当前窗口。",
            Provider => "D07 系统未能读取选区。",
            Timeout => "D08 读取选区超时。",
            Busy => "D09 上次读取尚未结束。",
            Format => "D10 选中文字不是完整的 AT2 密文。",
        };
        let key = if shift {
            "Ctrl+Alt+Shift+V"
        } else {
            "Ctrl+Alt+V"
        };
        format!("{reason}\n请复制整条密文，再按住 {key}。")
    }
}

impl From<windows::core::Error> for SelectionError {
    fn from(_: windows::core::Error) -> Self {
        Provider
    }
}

// Never try another control after a nonempty selection, ambiguous result or read error.
fn resolve<T>(
    first: Read<String>,
    path: impl FnOnce() -> Read<Vec<T>>,
    mut probe: impl FnMut(T) -> Read<String>,
) -> Read<String> {
    let mut missing = match first {
        Err(e @ (Empty | Unsupported)) => e,
        result => return result,
    };
    for node in path()? {
        match probe(node) {
            Err(Unsupported) => (),
            Err(Empty) => missing = Empty,
            result => return result,
        }
    }
    Err(missing)
}

// Verify ancestry before asking any additional control for its selection. Never
// enumerate siblings, descendants, other windows or document text.
fn window_path(
    automation: &IUIAutomation,
    expected: Focus,
    mut node: IUIAutomationElement,
    check: &impl Fn() -> Read<()>,
) -> Read<Vec<IUIAutomationElement>> {
    // SAFETY: all elements belong to the worker's COM apartment.
    unsafe {
        let root = automation.ElementFromHandle(hwnd(expected.window))?;
        let walker = automation.RawViewWalker()?;
        let mut path = Vec::new();
        for _ in 0..32 {
            check()?;
            if automation.CompareElements(&root, &node)?.as_bool() {
                path.push(node);
                return Ok(path);
            }
            let parent = walker.GetParentElement(&node).map_err(|_| FocusChanged)?;
            path.push(node);
            node = parent;
        }
        Err(FocusChanged)
    }
}

fn one_range(count: i32) -> Read<()> {
    match count {
        0 => Err(Empty),
        1 => Ok(()),
        2.. => Err(Multiple),
        _ => Err(Provider),
    }
}

fn inside(start_vs_point: i32, end_vs_point: i32) -> Read<()> {
    if start_vs_point <= 0 && end_vs_point >= 0 {
        Ok(())
    } else {
        Err(Outside)
    }
}

// GetBoundingRectangles returns an owned SAFEARRAY of (left, top, width, height)
// for each visible line of this specific selection. Never union separated lines.
struct LineRects(*mut SAFEARRAY);

impl Drop for LineRects {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: only this guard owns the array returned by UIA.
            let _ = unsafe { SafeArrayDestroy(self.0) };
        }
    }
}

impl LineRects {
    fn contains(&self, point: POINT) -> Option<bool> {
        let a = self.0;
        let (x, y) = (f64::from(point.x), f64::from(point.y));
        // SAFETY: confirm a one-dimensional array of doubles before copying
        // individual values. No borrowed array storage escapes this call.
        unsafe {
            if a.is_null()
                || SafeArrayGetDim(a) != 1
                || SafeArrayGetVartype(a).ok()? != VT_R8
                || SafeArrayGetElemsize(a) as usize != size_of::<f64>()
            {
                return None;
            }
            let lo = SafeArrayGetLBound(a, 1).ok()?;
            let hi = SafeArrayGetUBound(a, 1).ok()?;
            let count = hi.checked_sub(lo)?.checked_add(1)?;
            if !(4..=4 * MAX_SOURCE as i32).contains(&count) || count % 4 != 0 {
                return None;
            }
            let mut hit = false;
            for base in (lo..=hi).step_by(4) {
                let mut line = [0.0_f64; 4];
                for (i, value) in line.iter_mut().enumerate() {
                    SafeArrayGetElement(a, &(base + i as i32), std::ptr::from_mut(value).cast())
                        .ok()?;
                }
                let [left, top, width, height] = line;
                if !line.iter().all(|v| v.is_finite())
                    || width <= 0.0
                    || height <= 0.0
                    || !(left + width).is_finite()
                    || !(top + height).is_finite()
                {
                    return None;
                }
                hit |= left <= x && x < left + width && top <= y && y < top + height;
            }
            Some(hit)
        }
    }
}

fn verify_position(by_offset: Read<()>, by_lines: impl FnOnce() -> Option<bool>) -> Read<()> {
    match by_offset {
        Err(previous @ (Outside | NoPosition)) => match by_lines() {
            Some(true) => Ok(()),
            Some(false) => Err(Outside),
            None => Err(previous),
        },
        result => result,
    }
}

fn text_pattern(element: &IUIAutomationElement) -> Read<IUIAutomationTextPattern> {
    // SAFETY: all pattern interfaces remain on the UIA worker.
    unsafe {
        if element.CurrentIsPassword()?.as_bool() {
            return Err(Provider);
        }
        element
            .GetCurrentPatternAs(UIA_TextPatternId)
            .or_else(|_| {
                element
                    .GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
                    .map(Into::into)
            })
            .map_err(|_| Unsupported)
    }
}

fn only_selection(pattern: &IUIAutomationTextPattern) -> Read<IUIAutomationTextRange> {
    // SAFETY: query only the provider's selection and reject multiple ranges.
    unsafe {
        let selection = pattern.GetSelection()?;
        one_range(selection.Length()?)?;
        Ok(selection.GetElement(0)?)
    }
}

fn range_text(range: &IUIAutomationTextRange, check: &impl Fn() -> Read<()>) -> Read<String> {
    limited_text(range, check, MAX_SOURCE)
}

fn limited_text(
    range: &IUIAutomationTextRange,
    check: &impl Fn() -> Read<()>,
    limit: usize,
) -> Read<String> {
    check()?;
    // SAFETY: UIA owns the returned BSTR until the Rust wrapper drops.
    let text = unsafe { range.GetText((limit + 1) as i32)? };
    match text.len() {
        0 => Err(Empty),
        n if n > limit => Err(TooLong),
        _ => String::from_utf16(&text).map_err(|_| Format),
    }
}

fn read_range(
    element: &IUIAutomationElement,
    point: Option<POINT>,
    check: &impl Fn() -> Read<()>,
) -> Read<String> {
    check()?;
    // SAFETY: only use live UIA interfaces on the owning worker thread.
    unsafe {
        let pattern = text_pattern(element)?;
        let range = only_selection(&pattern)?;
        if let Some(point) = point {
            // RangeFromPoint is only a position check, never a text source.
            if range.CompareEndpoints(START, &range, END)? == 0 {
                return Err(Empty);
            }
            check()?;
            let offset = pattern
                .RangeFromPoint(point)
                .and_then(|hit| {
                    Ok((
                        range.CompareEndpoints(START, &hit, START)?,
                        range.CompareEndpoints(END, &hit, START)?,
                    ))
                })
                .map_err(|_| NoPosition)
                .and_then(|(a, b)| inside(a, b));
            check()?;
            verify_position(offset, || {
                LineRects(range.GetBoundingRectangles().ok()?).contains(point)
            })?;
        }
        range_text(&range, check)
    }
}

// A focused inline child may delegate selection to a text container. Its own
// range is only an ownership boundary, never the source of the returned text.
fn focused_selection(
    automation: &IUIAutomation,
    expected: Focus,
    element: &IUIAutomationElement,
    check: &impl Fn() -> Read<()>,
) -> Read<String> {
    match read_range(element, None, check) {
        Err(Unsupported) => (),
        result => return result,
    }
    check()?;
    // SAFETY: use only the captured focused child and its verified container.
    unsafe {
        let child: IUIAutomationTextChildPattern = element
            .GetCurrentPatternAs(UIA_TextChildPatternId)
            .map_err(|_| Unsupported)?;
        let container = child.TextContainer()?;
        window_path(automation, expected, container.clone(), check)?;
        let range = only_selection(&text_pattern(&container)?)?;
        let bounds = child.TextRange()?;
        if bounds.CompareEndpoints(START, &range, START)? > 0
            || bounds.CompareEndpoints(END, &range, END)? < 0
        {
            return Err(Unsupported);
        }
        range_text(&range, check)
    }
}

fn editable_range(element: &IUIAutomationElement) -> Read<IUIAutomationTextRange> {
    // SAFETY: read only the focused editor's selected range on its MTA worker.
    unsafe {
        if element.CurrentIsPassword()?.as_bool() || !element.CurrentIsEnabled()?.as_bool() {
            return Err(Unsupported);
        }
        let range = only_selection(&text_pattern(element)?)?;
        if let Ok(value) =
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            if value.CurrentIsReadOnly()?.as_bool() {
                return Err(Unsupported);
            }
        } else {
            let readonly = range.GetAttributeValue(UIA_IsReadOnlyAttributeId)?;
            if element.CurrentControlType()? != UIA_EditControlTypeId
                || bool::try_from(&readonly).ok() != Some(false)
            {
                return Err(Unsupported);
            }
        }
        Ok(range)
    }
}

/// E requires a writable, focused control. Never fall back to a bubble under the pointer.
pub fn draft(expected: Focus, check: impl Fn() -> Read<()>) -> Read<String> {
    check()?;
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _com = Com;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let element = automation.GetFocusedElement()?;
        window_path(&automation, expected, element.clone(), &check)?;
        let range = editable_range(&element)?;
        let text = limited_text(&range, &check, at_protocol::MAX_BODY)?;
        check()?;
        let latest = automation.GetFocusedElement()?;
        if !automation.CompareElements(&element, &latest)?.as_bool()
            || !range.Compare(&editable_range(&latest)?)?.as_bool()
            || focus() != Some(expected)
        {
            return Err(FocusChanged);
        }
        check()?;
        Ok(text)
    }
}

/// Run only on the dedicated MTA worker during a held D gesture.
pub fn selected_text(expected: Focus, check: impl Fn() -> Read<()>) -> Read<String> {
    check()?;
    // SAFETY: UIA objects are created and dropped before CoUninitialize on this thread.
    unsafe {
        let mut point = POINT::default();
        let pointed = GetPhysicalCursorPos(&mut point).is_ok()
            && GetAncestor(WindowFromPhysicalPoint(point), GA_ROOT) == hwnd(expected.window);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }
        let _com = Com;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let element = automation.GetFocusedElement()?;
        if element.CurrentProcessId()? as u32 != expected.pid {
            window_path(&automation, expected, element.clone(), &check)?;
        }
        let text = resolve(
            focused_selection(&automation, expected, &element, &check),
            || {
                check()?;
                if !pointed
                    || GetAncestor(WindowFromPhysicalPoint(point), GA_ROOT) != hwnd(expected.window)
                {
                    return Err(OtherWindow);
                }
                let target = automation.ElementFromPoint(point)?;
                window_path(&automation, expected, target, &check)
            },
            |node| {
                if automation.CompareElements(&element, &node)?.as_bool() {
                    return Err(Unsupported);
                }
                read_range(&node, Some(point), &check)
            },
        )?;
        check()?;
        let latest = automation.GetFocusedElement()?;
        if !automation.CompareElements(&element, &latest)?.as_bool() || focus() != Some(expected) {
            return Err(FocusChanged);
        }
        Ok(text)
    }
}
