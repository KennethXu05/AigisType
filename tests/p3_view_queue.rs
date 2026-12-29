//! Run the desktop view code with a paused main-thread queue and synthetic focus.
//! No Windows input, user clipboard, or real popup is needed.
#![allow(dead_code)]

extern crate self as at_protocol;
extern crate self as tauri;

use std::sync::{atomic::Ordering, mpsc, Arc};

fn clipboard_hint(_: &AppHandle) -> String {
    unreachable!()
}
mod view {
    include!("../crates/at-desktop/src/view.rs");

    pub fn button(gate: &Gate, keyboard: bool) -> Option<Ticket> {
        gate.start(Source::ClipboardButton { keyboard })
            .map(|s| s.0)
    }

    #[cfg(target_os = "macos")]
    pub fn background(gate: &Gate, clipboard: bool) -> Option<Ticket> {
        let source = if clipboard {
            Source::Clipboard { key: b'J', mods: 9 }
        } else {
            Source::Selection { key: b'J', mods: 9 }
        };
        gate.start(source).map(|s| s.0)
    }

    pub fn request(gate: &Gate) -> Ticket {
        gate.start(Source::Selection { key: b'R', mods: 5 })
            .unwrap()
            .0
    }
}

type Callback = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub struct AppHandle(mpsc::Sender<Callback>);

impl AppHandle {
    fn run_on_main_thread(&self, task: impl FnOnce() + Send + 'static) -> Result<(), ()> {
        self.0.send(Box::new(task)).map_err(|_| ())
    }
}

use win as platform;
mod win {
    use std::cell::Cell;
    #[derive(Clone, Copy, PartialEq)]
    pub struct Focus {
        pub window: isize,
        pub child: isize,
    }
    impl Focus {
        pub fn stable(self) -> bool {
            self.child != 0
        }
    }
    thread_local! {
        pub static CHILD: Cell<isize> = const { Cell::new(1) };
        pub static HELD: Cell<bool> = const { Cell::new(true) };
    }
    pub fn focus() -> Option<Focus> {
        Some(Focus {
            window: 10,
            child: CHILD.get(),
        })
    }
    pub fn clipboard_focus() -> Option<Focus> {
        Some(Focus {
            window: 11,
            child: CHILD.get() + 1,
        })
    }
    pub fn key_down(_: u8, _: u8) -> bool {
        HELD.get()
    }
    pub fn file_input_down(_: bool) -> bool {
        HELD.get()
    }
    pub enum SelectionError {
        Format,
        Busy,
        Provider,
        Timeout,
        FocusChanged,
    }
    impl SelectionError {
        pub fn hint(&self, _: &str) -> String {
            unreachable!()
        }
    }
    pub fn selected_text(
        _: Focus,
        _: impl Fn() -> Result<(), SelectionError>,
    ) -> Result<String, SelectionError> {
        unreachable!()
    }
    pub fn clipboard_read() -> Result<String, ()> {
        unreachable!()
    }
}

mod popup {
    use std::cell::Cell;
    thread_local! {
        pub static SHOWS: Cell<usize> = const { Cell::new(0) };
    }
    pub struct Content;
    impl Content {
        pub fn new(_: &str, _: &str) -> Self {
            Self
        }
    }
    pub fn show(_: Content) -> bool {
        SHOWS.set(SHOWS.get() + 1);
        true
    }
    pub fn hide() {}
}

mod metrics {
    pub fn record(_: &str, _: std::time::Duration) {}
}
mod wire {
    pub fn decode_text(_: &str) -> Result<Vec<u8>, ()> {
        unreachable!()
    }
}
mod engine {
    use super::*;
    #[derive(Clone)]
    pub struct Actor {
        pub gate: Arc<view::Gate>,
    }
    impl Actor {
        pub fn enqueue(&self, _: impl FnOnce(&mut Engine)) -> bool {
            unreachable!()
        }
    }
    pub struct Engine;
    impl Engine {
        pub fn show_staged(&self, _: view::Ticket) {
            unreachable!()
        }
        pub fn show_packet(&self, _: view::Ticket, _: Vec<u8>) {
            unreachable!()
        }
    }
}

#[test]
fn queued_result_rechecks_input_focus_lock_and_request_before_display() {
    for scenario in [
        "held",
        "release",
        "child",
        "lock",
        "cancel",
        "other-mods",
        "replace",
    ] {
        win::HELD.set(true);
        win::CHILD.set(1);
        popup::SHOWS.set(0);
        let (send, callbacks) = mpsc::channel();
        let app = AppHandle(send);
        let gate = Arc::new(view::Gate::default());
        gate.unlocked.store(true, Ordering::Release);
        let ticket = view::request(&gate);
        view::publish(&app, &gate, ticket, "test", "synthetic");
        let pending = callbacks.try_recv().unwrap();
        match scenario {
            "held" => (),
            "release" => win::HELD.set(false),
            "child" => win::CHILD.set(2),
            "lock" => gate.unlocked.store(false, Ordering::Release),
            "other-mods" => {
                view::release(&app, &gate, view::Source::Selection { key: b'R', mods: 3 })
            }
            "cancel" => view::release(&app, &gate, view::Source::Selection { key: b'R', mods: 5 }),
            "replace" => {
                view::request(&gate);
            }
            _ => unreachable!(),
        }
        pending();
        assert_eq!(
            popup::SHOWS.get(),
            usize::from(matches!(scenario, "held" | "other-mods")),
            "{scenario}"
        );
    }
}

#[test]
fn clipboard_button_requires_continuous_hold_and_visible_owner() {
    for keyboard in [false, true] {
        win::CHILD.set(1);
        let gate = Arc::new(view::Gate::default());
        win::HELD.set(true);
        assert!(view::button(&gate, keyboard).is_none());
        gate.unlocked.store(true, Ordering::Release);
        win::HELD.set(false);
        assert!(view::button(&gate, keyboard).is_none());
        win::HELD.set(true);
        let ticket = view::button(&gate, keyboard).unwrap();
        assert!(gate.valid(ticket));
        win::CHILD.set(2);
        assert!(!gate.valid(ticket));
        win::CHILD.set(1);
        win::HELD.set(false);
        assert!(!gate.valid(ticket));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn clipboard_with_no_ax_does_not_enable_selection_or_survive_window_change() {
    let gate = view::Gate::default();
    gate.unlocked.store(true, Ordering::Release);
    win::HELD.set(true);
    win::CHILD.set(0);
    assert!(view::background(&gate, false).is_none());
    let ticket = view::background(&gate, true).unwrap();
    assert!(gate.valid(ticket));
    win::CHILD.set(2);
    assert!(!gate.valid(ticket));
}
