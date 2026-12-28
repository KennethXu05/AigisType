use crate::{
    engine::{self, Actor, Result, SecretText},
    pick, platform, popup,
};
use at_store::Target;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, WebviewWindow};

const READ_TIMEOUT: Duration = Duration::from_millis(750);
const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Outbound {
    current: Mutex<Option<Arc<Choice>>>,
    origin: Mutex<Option<isize>>,
    busy: AtomicBool,
    reading: AtomicBool,
}

struct Choice {
    target: Target,
    label: String,
    window: Option<isize>,
    start: Instant,
}

impl Outbound {
    pub fn reset(&self, origin: Option<isize>) {
        *self.current.lock().unwrap() = None;
        *self.origin.lock().unwrap() = origin;
    }

    fn valid(&self, choice: &Arc<Choice>) -> bool {
        choice.start.elapsed() < LIFETIME
            && self
                .current
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, choice))
    }

    fn finish(&self, choice: &Arc<Choice>) {
        let mut current = self.current.lock().unwrap();
        if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, choice)) {
            *current = None;
        }
    }

    pub fn arm(&self, target: Target, label: String) {
        let window = *self.origin.lock().unwrap();
        *self.current.lock().unwrap() = Some(Arc::new(Choice {
            target,
            label,
            window,
            start: Instant::now(),
        }));
    }
}

fn draft(actor: &Actor, focus: platform::Focus) -> Result<SecretText> {
    let outbound = actor.outbound.clone();
    if outbound.reading.swap(true, Ordering::AcqRel) {
        return Err("选区仍在读取，请稍后重试".into());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let started = Instant::now();
    let worker = outbound.clone();
    let gate = actor.gate.clone();
    let spawned = std::thread::Builder::new()
        .name("aigis-draft".into())
        .spawn(move || {
            let result = platform::draft(focus, || {
                if started.elapsed() >= READ_TIMEOUT {
                    Err(platform::SelectionError::Timeout)
                } else if !gate.unlocked.load(Ordering::Acquire) || platform::focus() != Some(focus)
                {
                    Err(platform::SelectionError::FocusChanged)
                } else {
                    Ok(())
                }
            })
            .map(SecretText::new);
            worker.reading.store(false, Ordering::Release);
            let _ = tx.send(result);
        });
    if spawned.is_err() {
        outbound.reading.store(false, Ordering::Release);
        return Err("无法启动选区读取".into());
    }
    use platform::SelectionError::*;
    match rx.recv_timeout(READ_TIMEOUT) {
        Ok(Ok(text)) if started.elapsed() < READ_TIMEOUT => Ok(text),
        Ok(Err(Empty | Multiple)) => Err("请在输入框中选中一段文字".into()),
        Ok(Err(TooLong)) => Err("选区过长，最多 32,768 字节".into()),
        Ok(Err(FocusChanged)) => Err("焦点已变化，请重新框选".into()),
        Ok(Err(Unsupported | Provider | Format)) => {
            Err("无法读取选区，请在联系人旁点「写消息」".into())
        }
        _ => Err("选区读取超时，请重新框选".into()),
    }
}

async fn encrypt(
    window: WebviewWindow,
    actor: Actor,
    focus: platform::Focus,
    choice: Arc<Choice>,
) -> Result<String> {
    let owner = platform::owner(&window).map_err(|_| "联系人窗口不可用")?;
    if focus.window == owner || choice.window.is_some_and(|w| w != focus.window) {
        actor.outbound.finish(&choice);
        return Err("窗口已变化，请重新选择收件人".into());
    }
    let version = platform::clipboard_version();
    let reader = actor.clone();
    let text = tauri::async_runtime::spawn_blocking(move || draft(&reader, focus))
        .await
        .map_err(|_| "选区读取失败")??;
    if !actor.outbound.valid(&choice) || platform::focus() != Some(focus) {
        return Err("选择已失效，请重试".into());
    }
    let file = if engine::choose_file(text.as_str())? {
        Some(
            pick(window, Some("AT2-密文.aigis"))
                .await?
                .ok_or("已取消保存")?,
        )
    } else {
        None
    };
    let save = file.is_some();
    let chosen = choice.clone();
    let outbound = actor.outbound.clone();
    actor
        .request(move |engine| {
            let valid = || outbound.valid(&chosen) && (save || platform::focus() == Some(focus));
            if !valid() {
                return Err("选择已失效，请重试".into());
            }
            engine.send(chosen.target, text, file, owner, version, valid)
        })
        .await?;
    actor.outbound.finish(&choice);
    Ok(if save {
        "已保存密文文件，请清空原文再附加".into()
    } else {
        format!("✓  已加密并复制给 {}", choice.label)
    })
}

pub fn start(app: &AppHandle, actor: &Actor) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Some(focus) = platform::focus() else {
        popup::notice(app, "无法确认当前窗口，请重新框选".into());
        return;
    };
    let state = actor.outbound.clone();
    if state.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let choice = state.current.lock().unwrap().clone();
    let actor = actor.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = match choice {
            Some(c) if state.valid(&c) => encrypt(window, actor.clone(), focus, c).await,
            _ => Err("请先选择收件人".into()),
        };
        state.busy.store(false, Ordering::Release);
        if actor.gate.unlocked.load(Ordering::Acquire) {
            popup::notice(&app, result.unwrap_or_else(|message| message));
        }
    });
}
