use super::*;
#[path = "../crates/at-desktop/examples/selection_check/support.rs"]
mod support;
use at_protocol::wire;
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        UI::{
            Controls::{EM_GETSEL, EM_SETSEL},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
                SendMessageW, ES_MULTILINE, ES_NOHIDESEL, MSG, WINDOW_STYLE, WM_APP, WS_CHILD,
                WS_POPUP, WS_VISIBLE,
            },
        },
    },
};

// Public AT2 §11 vector. No user clipboard, credentials, or QQ data.
const PACKET: &str = "AT2.QVQCARDY8l7hmvFDJ3pmGjruGMfOAAABAgMEBQYHCAkKCwwNDg8QERITFBUWFwct_0ljRXPvIn4ulYqxTkQ4kO-48DIkFN11lTXlUJGDlw";

#[test]
fn focused_text_and_hard_errors_never_fall_through() {
    for initial in [
        Ok("ordinary".to_owned()),
        Ok(PACKET.to_owned()),
        Err(Multiple),
        Err(Timeout),
        Err(Provider),
        Err(TooLong),
        Err(FocusChanged),
    ] {
        let result = resolve::<()>(
            initial.clone(),
            || panic!("unexpected search"),
            |_| unreachable!(),
        );
        assert_eq!(result, initial);
    }
}

#[test]
fn only_a_verified_path_can_supply_a_range() {
    for absent in [Empty, Unsupported] {
        assert_eq!(
            resolve::<()>(
                Err(absent),
                || Err(FocusChanged),
                |_| panic!("foreign window")
            ),
            Err(FocusChanged)
        );
        let result = resolve(
            Err(absent),
            || Ok(vec![0, 1, 2, 3]),
            |i| match i {
                0 => Err(Unsupported),
                1 => Err(Empty),
                2 => Ok(PACKET.to_owned()),
                _ => unreachable!(),
            },
        );
        assert_eq!(result.as_deref(), Ok(PACKET));
        for stop in [
            Multiple,
            Outside,
            OtherWindow,
            NoPosition,
            Timeout,
            TooLong,
            Provider,
        ] {
            assert_eq!(
                resolve(
                    Err(absent),
                    || Ok(vec![0, 1]),
                    |i| if i == 0 { Err(stop) } else { unreachable!() }
                ),
                Err(stop)
            );
        }
    }
}

#[test]
fn position_failure_codes_are_distinct_and_do_not_override_safety_checks() {
    for (err, code) in [
        (OtherWindow, "D05A"),
        (NoPosition, "D05B"),
        (Outside, "D05C"),
    ] {
        assert!(err.hint("Ctrl+Shift+P").starts_with(code));
        assert_eq!(verify_position(Err(err), || None), Err(err));
    }
    for err in [
        OtherWindow,
        Multiple,
        TooLong,
        FocusChanged,
        Timeout,
        Provider,
    ] {
        assert_eq!(
            verify_position(Err(err), || panic!("invalid retry")),
            Err(err)
        );
    }
    assert_eq!(verify_position(Ok(()), || panic!("unneeded retry")), Ok(()));
}

#[test]
fn selection_rectangles_verify_only_visible_line_segments() {
    use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
    let make = |values: &[f64]| unsafe {
        // Nonzero lower bound exercises indexing through the actual OLE API.
        let array = LineRects(SafeArrayCreateVector(VT_R8, 1, values.len() as u32));
        assert!(!array.0.is_null());
        for (i, value) in values.iter().enumerate() {
            SafeArrayPutElement(array.0, &(1 + i as i32), std::ptr::from_ref(value).cast())
                .unwrap();
        }
        array
    };
    let lines = make(&[-220., 30., 100., 15., -260., 50., 80., 16.]);
    for err in [Outside, NoPosition] {
        for (x, y) in [(-201, 36), (-260, 50), (-181, 65)] {
            assert_eq!(
                verify_position(Err(err), || lines.contains(POINT { x, y })),
                Ok(())
            );
        }
        for (x, y) in [(-240, 31), (-210, 47), (-180, 61), (-122, 45)] {
            assert_eq!(
                verify_position(Err(err), || lines.contains(POINT { x, y })),
                Err(Outside)
            );
        }
    }
    for malformed in [
        make(&[1., 2., 3.]),
        make(&[0., 0., f64::INFINITY, 10.]),
        make(&[0., 0., 10., 0.]),
        LineRects(std::ptr::null_mut()),
    ] {
        assert_eq!(malformed.contains(POINT { x: 1, y: 1 }), None);
    }
}

#[test]
fn reject_multiple_empty_or_unrelated_selections() {
    assert_eq!(one_range(0), Err(Empty));
    assert_eq!(one_range(1), Ok(()));
    assert_eq!(one_range(2), Err(Multiple));
    assert_eq!(inside(1, 4), Err(Outside));
    assert_eq!(inside(-5, -1), Err(Outside));
    assert_eq!(inside(-3, 0), Ok(()));
    assert_eq!(inside(-3, 9), Ok(()));
    assert!(Format.hint("Ctrl+Shift+P").contains("Ctrl+Shift+P"));
    assert!(Empty.hint("⌥⌘F8").contains("⌥⌘F8"));
}

#[test]
fn windows_uia_reads_only_selected_text_from_private_edit() {
    // A hidden test window owns a RichEdit on its own message thread. Never activate it.
    let (send, recv) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || unsafe {
        let _module =
            LoadLibraryExW(w!("msftedit.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).unwrap();
        let root = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1200,
            100,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let text = HSTRING::from(format!("prefix {PACKET} suffix {}", "x".repeat(MAX_SOURCE)));
        let edit = CreateWindowExW(
            Default::default(),
            w!("RICHEDIT50W"),
            &text,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE((ES_MULTILINE | ES_NOHIDESEL) as u32),
            0,
            0,
            1200,
            100,
            Some(root),
            None,
            None,
            None,
        )
        .unwrap();
        let input = CreateWindowExW(
            Default::default(),
            w!("RICHEDIT50W"),
            w!(""),
            WS_CHILD | WS_VISIBLE,
            0,
            100,
            1200,
            20,
            Some(root),
            None,
            None,
            None,
        )
        .unwrap();
        send.send((root.0 as isize, edit.0 as isize, input.0 as isize))
            .unwrap();
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 && message.message != WM_APP {
            DispatchMessageW(&message);
        }
        DestroyWindow(root).unwrap();
    });
    let (window, bubble, focused) = recv.recv().unwrap();
    let expected = Focus {
        window,
        focused,
        pid: std::process::id(),
    };
    let exercise = std::panic::catch_unwind(|| unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let node = automation.ElementFromHandle(hwnd(bubble)).unwrap();
        let input = automation.ElementFromHandle(hwnd(focused)).unwrap();
        // Positive control for the standalone D01 capability check.
        let mut capabilities = support::Support::default();
        capabilities.inspect(&node).unwrap();
        capabilities.inspect(&input).unwrap();
        assert_eq!((capabilities.total, capabilities.text), (2, 2));
        assert!(capabilities.report(false).starts_with("有文本接口"));
        let check = || Ok(());
        let select = |start, end| {
            SendMessageW(
                hwnd(bubble),
                EM_SETSEL,
                Some(WPARAM(start)),
                Some(LPARAM(end)),
            );
        };
        select(7, (7 + PACKET.len()) as isize);
        assert_eq!(
            SendMessageW(hwnd(bubble), EM_GETSEL, None, None).0 as usize,
            7 | ((7 + PACKET.len()) << 16)
        );
        assert_eq!(read_range(&node, None, &check).as_deref(), Ok(PACKET));
        let path = window_path(&automation, expected, node.clone(), &check).unwrap();
        assert!(path.len() >= 2);
        let first = focused_selection(&automation, expected, &input, &check);
        assert_eq!(first, Err(Empty));
        let result = resolve(
            first,
            || Ok(path),
            |el| read_range(&el, Some(POINT { x: 105, y: 8 }), &check),
        )
        .unwrap();
        assert_eq!(result, PACKET);
        assert!(wire::decode_text(&result).is_ok());
        assert_eq!(
            read_range(&node, Some(POINT { x: 2, y: 8 }), &check),
            Err(Outside)
        );
        // E reads only the editor selection, independent of the cursor and D's text limit.
        select(0, -1);
        let draft = editable_range(&node).unwrap();
        assert!(limited_text(&draft, &check, at_protocol::MAX_BODY)
            .unwrap()
            .starts_with("prefix "));
        select(0, 6);
        assert_eq!(
            limited_text(
                &editable_range(&node).unwrap(),
                &check,
                at_protocol::MAX_BODY
            )
            .as_deref(),
            Ok("prefix")
        );
        assert!(wire::decode_text(&read_range(&node, None, &check).unwrap()).is_err());
        select(0, 0);
        assert_eq!(read_range(&node, None, &check), Err(Empty));
        select(0, -1);
        assert_eq!(read_range(&node, None, &check), Err(TooLong));
        assert_eq!(read_range(&node, None, &|| Err(Timeout)), Err(Timeout));
        drop(input);
        drop(node);
        drop(automation);
        CoUninitialize();
    });
    unsafe { PostMessageW(Some(hwnd(window)), WM_APP, WPARAM(0), LPARAM(0)).unwrap() };
    thread.join().unwrap();
    if let Err(err) = exercise {
        std::panic::resume_unwind(err)
    }
}
