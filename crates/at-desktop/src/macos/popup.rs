use crate::engine::SecretText;

unsafe extern "C" {
    fn at_init_panel() -> bool;
    fn at_show(title: *const u8, title_len: usize, body: *const u8, body_len: usize) -> bool;
    fn at_hide();
}

pub struct Content {
    title: SecretText,
    body: SecretText,
}

impl Content {
    pub fn new(title: &str, body: &str) -> Self {
        Self {
            title: SecretText::new(title.to_owned()),
            body: SecretText::new(body.to_owned()),
        }
    }
}

pub fn initialize() -> std::io::Result<()> {
    unsafe { at_init_panel() }
        .then_some(())
        .ok_or_else(|| std::io::Error::other("NSPanel unavailable"))
}

pub fn notice(app: &tauri::AppHandle, message: String) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        use tauri::Manager;
        if handle
            .try_state::<crate::engine::Actor>()
            .is_some_and(|actor| {
                actor
                    .gate
                    .unlocked
                    .load(std::sync::atomic::Ordering::Acquire)
            })
        {
            show(Content::new(&message, ""));
        }
    });
}

pub fn show(content: Content) -> bool {
    let title = content.title.as_str();
    let body = content.body.as_str();
    // SAFETY: the AppKit call runs synchronously on the event thread and copies both slices.
    unsafe { at_show(title.as_ptr(), title.len(), body.as_ptr(), body.len()) }
}

pub fn hide() {
    unsafe {
        at_hide();
    }
}
