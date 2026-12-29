use crate::{engine::Actor, platform, platform::SelectionError, popup};
use at_protocol::wire;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;

const VIEW_LIMIT: Duration = Duration::from_secs(15);
const SELECTION_LIMIT: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Selection { key: u8, mods: u8 },
    Clipboard { key: u8, mods: u8 },
    File { keyboard: bool },
    ClipboardButton { keyboard: bool },
}

#[derive(Clone, Copy)]
pub struct Ticket {
    pub id: u32,
    focus: platform::Focus,
    source: Source,
    started: Instant,
}

#[derive(Default)]
pub struct Gate {
    pub unlocked: AtomicBool,
    pub lock_epoch: AtomicU32,
    sequence: AtomicU32,
    active: Mutex<Option<Ticket>>,
    shown: AtomicU32,
    selecting: AtomicBool,
    reading_clipboard: AtomicBool,
}

impl Gate {
    fn start(&self, source: Source) -> Option<(Ticket, Option<u32>)> {
        if !self.unlocked.load(Ordering::Acquire) {
            return None;
        }
        let focus = current_focus(source)?;
        #[cfg(target_os = "macos")]
        if !focus.stable() {
            return None;
        }
        let id = self
            .sequence
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        if id == 0 {
            return None;
        }
        let ticket = Ticket {
            id,
            source,
            focus,
            started: Instant::now(),
        };
        if !valid_input(ticket) {
            return None;
        }
        let mut active = self.active.lock().ok()?;
        if !self.unlocked.load(Ordering::Acquire) {
            return None;
        }
        let replaced = active.replace(ticket).map(|old| old.id);
        Some((ticket, replaced))
    }

    pub fn valid(&self, ticket: Ticket) -> bool {
        self.unlocked.load(Ordering::Acquire)
            && self
                .active
                .lock()
                .is_ok_and(|active| active.is_some_and(|current| current.id == ticket.id))
            && valid_input(ticket)
    }
}

fn current_focus(source: Source) -> Option<platform::Focus> {
    #[cfg(target_os = "macos")]
    if matches!(source, Source::Clipboard { .. }) {
        return platform::clipboard_focus();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = source;
    platform::focus()
}

fn valid_input(ticket: Ticket) -> bool {
    if ticket.started.elapsed() >= VIEW_LIMIT {
        return false;
    }
    let held = match ticket.source {
        Source::Selection { key, mods } | Source::Clipboard { key, mods } => {
            platform::key_down(key, mods)
        }
        Source::File { keyboard } | Source::ClipboardButton { keyboard } => {
            platform::file_input_down(keyboard)
        }
    };
    held && current_focus(ticket.source) == Some(ticket.focus)
        && ticket.started.elapsed() < VIEW_LIMIT
}

fn hide(app: &AppHandle, gate: &Arc<Gate>, id: u32) {
    let gate = gate.clone();
    let _ = app.run_on_main_thread(move || {
        if gate
            .shown
            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            popup::hide();
            crate::metrics::record("reveal_hidden", Duration::ZERO);
        }
    });
}

pub fn end(app: &AppHandle, gate: &Arc<Gate>, id: u32) {
    if let Ok(mut active) = gate.active.lock() {
        if active.is_some_and(|ticket| ticket.id == id) {
            *active = None;
            hide(app, gate, id);
        }
    }
}

pub fn release(app: &AppHandle, gate: &Arc<Gate>, source: Source) {
    let id = gate.active.lock().ok().and_then(|ticket| {
        let ticket = (*ticket)?;
        let same = ticket.source == source;
        same.then_some(ticket.id)
    });
    if let Some(id) = id {
        end(app, gate, id);
    }
}

pub fn clear_all(app: &AppHandle, gate: &Arc<Gate>) {
    if let Ok(mut active) = gate.active.lock() {
        if let Some(ticket) = active.take() {
            hide(app, gate, ticket.id);
        }
    }
}

pub fn publish(app: &AppHandle, gate: &Arc<Gate>, ticket: Ticket, label: &str, body: &str) {
    if !gate.valid(ticket) {
        return;
    }
    let content = popup::Content::new(label, body);
    let gate = gate.clone();
    let _ = app.run_on_main_thread(move || {
        // Hold this lock until ShowWindow so a release cannot invalidate a ticket between
        // rechecking it and showing. A release queued during this call immediately hides it.
        let Ok(active) = gate.active.lock() else {
            return;
        };
        let Some(ticket) = active.filter(|current| current.id == ticket.id) else {
            return;
        };
        if !gate.unlocked.load(Ordering::Acquire) || !valid_input(ticket) {
            return;
        }
        if popup::show(content) {
            gate.shown.store(ticket.id, Ordering::Release);
            crate::metrics::record("reveal_shown", ticket.started.elapsed());
        }
    });
}

pub fn begin(
    app: &AppHandle,
    actor: &Actor,
    source: Source,
    file_owner: Option<isize>,
) -> Option<u32> {
    let (ticket, old) = actor.gate.start(source)?;
    if let Some(old) = old {
        hide(app, &actor.gate, old);
    }
    if file_owner.is_some_and(|owner| ticket.focus.window != owner) {
        end(app, &actor.gate, ticket.id);
        return None;
    }
    let gate = actor.gate.clone();
    let monitor_app = app.clone();
    let monitor = thread::Builder::new()
        .name("aigis-held-view".into())
        .spawn(move || {
            // This short-lived guard checks only the active key chord and original focus.
            // No idle keyboard, clipboard, or screen polling.
            while gate.valid(ticket) {
                thread::sleep(Duration::from_millis(12));
            }
            end(&monitor_app, &gate, ticket.id);
        });
    if monitor.is_err() {
        end(app, &actor.gate, ticket.id);
        return None;
    }
    if matches!(source, Source::File { .. }) {
        if actor.enqueue(move |engine| engine.show_staged(ticket)) {
            return Some(ticket.id);
        }
        end(app, &actor.gate, ticket.id);
        return None;
    }

    let actor = actor.clone();
    let read_app = app.clone();
    let _ = thread::Builder::new()
        .name("aigis-view-source".into())
        .spawn(move || {
            let packet = match source {
                Source::Selection { .. } => read_selection(&actor.gate, ticket)
                    .and_then(|raw| wire::decode_text(&raw).map_err(|_| SelectionError::Format))
                    .map_err(|error| {
                        #[cfg(feature = "local-diagnostics")]
                        crate::metrics::record(
                            match error {
                                SelectionError::Unsupported => "selection_D01",
                                SelectionError::Empty => "selection_D02",
                                SelectionError::FocusChanged => "selection_canceled",
                                SelectionError::Timeout => "selection_timeout",
                                SelectionError::Format => "selection_D10",
                                _ => "selection_unavailable",
                            },
                            ticket.started.elapsed(),
                        );
                        error.hint(&crate::clipboard_hint(&read_app))
                    }),
                Source::Clipboard { .. } | Source::ClipboardButton { .. } => {
                    read_clipboard(&actor.gate, ticket)
                        .and_then(|raw| wire::decode_text(&raw).map_err(|_| ()))
                        .map_err(|_| {
                            "剪贴板中没有格式正确的 AT2 密文。请重新复制整条密文。".to_owned()
                        })
                }
                Source::File { .. } => unreachable!(),
            };
            if !actor.gate.valid(ticket) {
                return;
            }
            match packet {
                Ok(packet) => {
                    if !actor.enqueue(move |engine| engine.show_packet(ticket, packet)) {
                        publish(
                            &read_app,
                            &actor.gate,
                            ticket,
                            "暂不可查看",
                            "正在处理其他操作，请重新按住快捷键。",
                        );
                    }
                }
                Err(message) => {
                    publish(&read_app, &actor.gate, ticket, "无法查看", &message);
                }
            }
        });
    Some(ticket.id)
}

fn read_selection(gate: &Arc<Gate>, ticket: Ticket) -> Result<String, SelectionError> {
    if !gate.valid(ticket) || gate.selecting.swap(true, Ordering::AcqRel) {
        return Err(SelectionError::Busy);
    }
    let (send, receive) = mpsc::sync_channel(1);
    let uia = gate.clone();
    if thread::Builder::new()
        .name("aigis-uia".into())
        .spawn(move || {
            let result = platform::selected_text(ticket.focus, || {
                if ticket.started.elapsed() >= SELECTION_LIMIT {
                    Err(SelectionError::Timeout)
                } else if !uia.valid(ticket) {
                    Err(SelectionError::FocusChanged)
                } else {
                    Ok(())
                }
            });
            uia.selecting.store(false, Ordering::Release);
            let _ = send.send(result);
        })
        .is_err()
    {
        gate.selecting.store(false, Ordering::Release);
        return Err(SelectionError::Provider);
    }
    let remaining = SELECTION_LIMIT.saturating_sub(ticket.started.elapsed());
    let result = receive.recv_timeout(remaining).map_err(|err| match err {
        mpsc::RecvTimeoutError::Timeout => SelectionError::Timeout,
        mpsc::RecvTimeoutError::Disconnected => SelectionError::Provider,
    })?;
    if ticket.started.elapsed() >= SELECTION_LIMIT {
        return Err(SelectionError::Timeout);
    }
    result
}

fn read_clipboard(gate: &Gate, ticket: Ticket) -> Result<String, ()> {
    if !gate.valid(ticket) || gate.reading_clipboard.swap(true, Ordering::AcqRel) {
        return Err(());
    }
    let result = platform::clipboard_read();
    gate.reading_clipboard.store(false, Ordering::Release);
    result
}
