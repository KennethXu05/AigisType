#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "ci-smoke")),
    windows_subsystem = "windows"
)]

mod engine;
mod hotkeys;
use hotkeys::{Bindings, Hotkeys};
mod metrics;
mod outbound;
#[cfg(windows)]
mod popup;
mod updates;
mod view;
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as platform;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::{self as platform, popup};

use engine::{Actor, CreatedInvite, Preview, Result, Snapshot};
use std::{path::PathBuf, sync::Arc};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, EventTarget, Manager, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Shortcut, ShortcutState};

fn from_main(window: &WebviewWindow) -> Result<()> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("此窗口无权执行该操作。".into())
    }
}

fn show_main(app: &AppHandle, from_key: bool) {
    if let Some(main) = app.get_webview_window("main") {
        if let Some(actor) = app.try_state::<Actor>() {
            let owner = platform::owner(&main).ok();
            let origin = platform::focus()
                .map(|f| f.window)
                .filter(|w| from_key && Some(*w) != owner);
            actor.outbound.reset(origin);
        }
        #[cfg(target_os = "macos")]
        let _ = app.show();
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
        let _ = app.emit_to(EventTarget::webview_window("main"), "aigis-open", ());
    }
}

#[tauri::command]
async fn snapshot(window: WebviewWindow, actor: State<'_, Actor>) -> Result<Snapshot> {
    from_main(&window)?;
    actor.request(|engine| engine.snapshot()).await
}

#[tauri::command]
async fn unlock(window: WebviewWindow, actor: State<'_, Actor>, create: bool) -> Result<()> {
    from_main(&window)?;
    let epoch = actor
        .gate
        .lock_epoch
        .load(std::sync::atomic::Ordering::Acquire);
    actor
        .request(move |engine| engine.unlock(create, epoch))
        .await
}

#[tauri::command]
fn lock(window: WebviewWindow, app: AppHandle, actor: State<'_, Actor>) -> Result<()> {
    from_main(&window)?;
    actor.force_lock(&app);
    Ok(())
}

#[tauri::command]
fn activity(window: WebviewWindow, actor: State<'_, Actor>) -> Result<()> {
    from_main(&window)?;
    actor.enqueue(|engine| {
        let _ = engine.touch();
    });
    Ok(())
}

async fn pick(window: WebviewWindow, save_name: Option<&str>) -> Result<Option<PathBuf>> {
    let save_name = save_name.map(str::to_owned);
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = window
            .dialog()
            .file()
            .add_filter("AigisType 密文", &["aigis"]);
        #[cfg(windows)]
        {
            dialog = dialog.set_parent(&window);
        }
        #[cfg(target_os = "macos")]
        if save_name.as_deref() == Some("AT2-密文.aigis") {
            // A sheet attached to the hidden contacts window cannot receive input.
            window
                .app_handle()
                .show()
                .map_err(|_| "无法显示文件对话框。")?;
        } else {
            dialog = dialog.set_parent(&window);
        }
        #[cfg(windows)]
        if let Some(directory) = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        {
            dialog = dialog.set_directory(directory);
        }
        let selected = match save_name {
            Some(name) => dialog.set_file_name(&name).blocking_save_file(),
            None => dialog.blocking_pick_file(),
        };
        selected
            .map(|file| file.into_path().map_err(|_| "仅支持本地文件。".to_owned()))
            .transpose()
    })
    .await
    .map_err(|_| "文件对话框不可用。".to_owned())?
}

#[tauri::command]
async fn new_invite(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    replace: Option<String>,
) -> Result<Option<CreatedInvite>> {
    from_main(&window)?;
    let Some(file) = pick(window, Some("AT2-邀请.aigis")).await? else {
        return Ok(None);
    };
    actor
        .request(move |engine| engine.new_invite(file, replace))
        .await
        .map(Some)
}

#[tauri::command]
async fn resend(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    hid: String,
    response: bool,
) -> Result<bool> {
    from_main(&window)?;
    let Some(file) = pick(
        window,
        Some(if response {
            "AT2-应答.aigis"
        } else {
            "AT2-邀请.aigis"
        }),
    )
    .await?
    else {
        return Ok(false);
    };
    let h = engine::id(&hid)?;
    actor
        .request(move |engine| engine.resend(h, response, file))
        .await?;
    Ok(true)
}

#[tauri::command]
async fn import_file(window: WebviewWindow, actor: State<'_, Actor>) -> Result<Option<Preview>> {
    from_main(&window)?;
    let Some(file) = pick(window, None).await? else {
        return Ok(None);
    };
    actor
        .request(move |engine| engine.stage_file(file))
        .await
        .map(Some)
}

#[tauri::command]
async fn accept_import(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    invitation: bool,
    replace: Option<String>,
) -> Result<bool> {
    from_main(&window)?;
    let file = if invitation {
        let Some(path) = pick(window, Some("AT2-应答.aigis")).await? else {
            return Ok(false);
        };
        Some(path)
    } else {
        None
    };
    actor
        .request(move |engine| engine.import_control(file, replace))
        .await?;
    Ok(true)
}

#[tauri::command]
async fn confirm(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    hid: String,
    same: bool,
    alias: String,
) -> Result<()> {
    from_main(&window)?;
    let h = engine::id(&hid)?;
    actor
        .request(move |engine| engine.confirm(h, same, alias))
        .await
}

#[tauri::command]
async fn rename(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    identity: String,
    alias: String,
    pinned: bool,
    groups: Vec<String>,
) -> Result<()> {
    from_main(&window)?;
    let identity = engine::id(&identity)?;
    actor
        .request(move |engine| engine.rename(identity, alias, pinned, groups))
        .await
}

#[tauri::command]
async fn revoke(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    identity: String,
    sid: String,
) -> Result<()> {
    from_main(&window)?;
    let identity = engine::id(&identity)?;
    let sid = engine::id(&sid)?;
    actor
        .request(move |engine| engine.revoke(identity, sid))
        .await
}

#[tauri::command]
async fn compose_message(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    sid: String,
    revision: u64,
    body: String,
) -> Result<String> {
    use std::sync::atomic::Ordering;
    let text = engine::SecretText::new(body);
    from_main(&window)?;
    let gate = actor.gate.clone();
    let epoch = gate.lock_epoch.load(Ordering::Acquire);
    if !gate.unlocked.load(Ordering::Acquire) {
        return Err("请先解锁。".into());
    }
    let target = at_store::Target {
        sid: engine::id(&sid)?,
        revision,
    };
    let owner = platform::owner(&window).map_err(|_| "联系人窗口不可用")?;
    let version = platform::clipboard_version();
    let output = if engine::choose_file(text.as_str())? {
        Some(
            pick(window, Some("AigisType.aigis"))
                .await?
                .ok_or("已取消保存，未生成密文。")?,
        )
    } else {
        None
    };
    actor
        .request(move |engine| engine.compose(target, text, output, owner, version, epoch))
        .await
}

#[tauri::command]
async fn select_recipient(
    window: WebviewWindow,
    actor: State<'_, Actor>,
    sid: String,
    revision: u64,
) -> Result<()> {
    from_main(&window)?;
    let target = at_store::Target {
        sid: engine::id(&sid)?,
        revision,
    };
    actor.request(move |engine| engine.arm(target)).await?;
    if hide_main(&window).is_err() {
        actor.outbound.reset(None);
        return Err("无法收起联系人窗口，请重试。".into());
    }
    Ok(())
}

#[tauri::command]
fn hide_contacts(window: WebviewWindow, actor: State<'_, Actor>) -> Result<()> {
    from_main(&window)?;
    actor.outbound.reset(None);
    hide_main(&window).map_err(|_| "无法收起窗口。".to_owned())
}

fn hide_main(window: &WebviewWindow) -> tauri::Result<()> {
    #[cfg(windows)]
    return window.hide();
    #[cfg(target_os = "macos")]
    window.app_handle().hide()
}

#[tauri::command]
async fn restore_backup(window: WebviewWindow, actor: State<'_, Actor>) -> Result<()> {
    from_main(&window)?;
    {
        let epoch = actor
            .gate
            .lock_epoch
            .load(std::sync::atomic::Ordering::Acquire);
        let path = tauri::async_runtime::spawn_blocking(move || {
            window
                .dialog()
                .file()
                .set_parent(&window)
                .add_filter("AigisType 本机加密备份", &["sqlite"])
                .blocking_pick_file()
        })
        .await
        .map_err(|_| "无法打开选择窗口。")?
        .ok_or("已取消恢复。")?
        .into_path()
        .map_err(|_| "仅允许本机文件。")?;
        actor
            .request(move |engine| engine.restore(path, epoch))
            .await
    }
}

#[tauri::command]
fn request_accessibility(window: WebviewWindow) -> Result<()> {
    from_main(&window)?;
    #[cfg(target_os = "macos")]
    platform::request_accessibility();
    Ok(())
}

#[tauri::command]
fn begin_file_view(
    window: WebviewWindow,
    app: AppHandle,
    actor: State<'_, Actor>,
    keyboard: bool,
    clipboard: Option<bool>,
) -> Result<Option<u32>> {
    from_main(&window)?;
    let owner = platform::owner(&window).map_err(|_| "查看窗口不可用。")?;
    Ok(view::begin(
        &app,
        &actor,
        if cfg!(target_os = "macos") && clipboard == Some(true) {
            view::Source::ClipboardButton { keyboard }
        } else {
            view::Source::File { keyboard }
        },
        Some(owner),
    ))
}

#[tauri::command]
fn end_file_view(
    window: WebviewWindow,
    app: AppHandle,
    actor: State<'_, Actor>,
    id: u32,
) -> Result<()> {
    from_main(&window)?;
    view::end(&app, &actor.gate, id);
    Ok(())
}

#[tauri::command]
fn window_ready(window: WebviewWindow) -> Result<()> {
    from_main(&window)?;
    window
        .state::<Hotkeys>()
        .editing
        .store(false, std::sync::atomic::Ordering::Release);
    metrics::ready();
    #[cfg(feature = "ci-smoke")]
    {
        let app = window.app_handle().clone();
        let actor = app.state::<Actor>().inner().clone();
        tauri::async_runtime::spawn(async move {
            updates::smoke::run(&app).await;
            if cfg!(target_os = "macos") || std::env::var_os("AT_MEASURE_OPEN").is_some() {
                engine::smoke::measure_open(&app).await;
            }
            if let Err(err) = actor.request(engine::smoke::run).await {
                eprintln!("Desktop smoke failed: {err}");
                app.exit(1);
            } else {
                println!(
                    "PASS WebView IPC, desktop pairing, both directions, lock and resumed sends"
                );
                app.exit(0);
            }
        });
    }
    Ok(())
}

#[tauri::command]
fn edit_hotkeys(
    window: WebviewWindow,
    app: AppHandle,
    actor: State<'_, Actor>,
    open: bool,
) -> Result<()> {
    from_main(&window)?;
    app.state::<Hotkeys>()
        .editing
        .store(open, std::sync::atomic::Ordering::Release);
    if open {
        view::clear_all(&app, &actor.gate);
        actor.outbound.reset(None);
    }
    Ok(())
}

#[tauri::command]
async fn save_hotkeys(window: WebviewWindow, app: AppHandle, keys: Bindings) -> Result<()> {
    from_main(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = app.state::<Hotkeys>();
        if !settings.editing() {
            return Err("请先打开快捷键设置。".into());
        }
        let result = settings.save(&app, keys);
        engine::changed(&app);
        result
    })
    .await
    .map_err(|_| "快捷键保存失败。".to_owned())?
}

fn clipboard_hint(app: &AppHandle) -> String {
    let settings = app.state::<Hotkeys>().settings();
    if settings.conflicts.iter().any(|id| id == "V") {
        return "新设置的剪贴板查看键（请先解决快捷键冲突）".into();
    }
    settings.keys[3].label()
}

fn shortcut_handler(
    app: &AppHandle,
    key: &Shortcut,
    event: tauri_plugin_global_shortcut::ShortcutEvent,
) {
    let Some(actor) = app.try_state::<Actor>() else {
        return;
    };
    let settings = app.state::<Hotkeys>();
    let Some((action, chord)) = settings.lookup(key) else {
        return;
    };
    // A registered chord may be intercepted before the webview sees keydown.
    if settings.editing() {
        if event.state() == ShortcutState::Pressed {
            let _ = app.emit_to(
                EventTarget::webview_window("main"),
                "aigis-key-preview",
                chord,
            );
        }
        return;
    }
    let (key, mods) = (chord.key, chord.mods);
    let source = match action {
        "D" => Some(view::Source::Selection { key, mods }),
        "V" => Some(view::Source::Clipboard { key, mods }),
        _ => None,
    };
    #[cfg(target_os = "macos")]
    if source.is_some() {
        platform::key_event(key, mods, event.state() == ShortcutState::Pressed);
    }
    if event.state() == ShortcutState::Released {
        if let Some(source) = source {
            view::release(app, &actor.gate, source);
        }
        return;
    }
    if let Some(source) = source {
        #[cfg(feature = "local-diagnostics")]
        if matches!(source, view::Source::Selection { .. }) {
            metrics::record("selection_hotkey", std::time::Duration::ZERO);
        }
        if actor
            .gate
            .unlocked
            .load(std::sync::atomic::Ordering::Acquire)
        {
            #[cfg(target_os = "macos")]
            if matches!(source, view::Source::Selection { .. })
                && !platform::focus().is_some_and(platform::Focus::stable)
            {
                let fallback = clipboard_hint(app);
                popup::notice(app, format!("无法读取选区。请复制密文，按住 {fallback}"));
                return;
            }
            let started = view::begin(app, &actor, source, None);
            if cfg!(target_os = "macos") && started.is_none() {
                popup::notice(app, "请按住完整组合键，或在联系人窗口按住查看密文".into());
            }
        } else {
            show_main(app, true);
        }
    } else if action == "E" {
        if actor
            .gate
            .unlocked
            .load(std::sync::atomic::Ordering::Acquire)
        {
            outbound::start(app, &actor);
        } else {
            show_main(app, true);
        }
    } else if action == "K" {
        show_main(app, true);
    }
}

fn tray(app: &AppHandle, profile: &std::path::Path) -> tauri::Result<()> {
    let shortcuts = MenuItem::with_id(app, "shortcuts", "快捷键设置…", true, None::<&str>)?;
    let contacts = MenuItem::with_id(app, "contacts", "联系人与导入", true, None::<&str>)?;
    let lock = MenuItem::with_id(app, "lock", "立即锁定", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "锁定并退出", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "检查更新…", true, None::<&str>)?;
    let automatic = updates::setup(app, profile)?;
    let menu = Menu::with_items(
        app,
        &[&contacts, &shortcuts, &lock, &update, &automatic, &quit],
    )?;
    let mut builder = TrayIconBuilder::with_id("aigis-tray")
        .menu(&menu)
        .tooltip("AigisType")
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_tray_icon_event(|tray, event| {
            if cfg!(windows)
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                show_main(tray.app_handle(), false);
            }
        })
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "contacts" => show_main(app, false),
            "shortcuts" => {
                show_main(app, false);
                let _ = app.emit_to(EventTarget::webview_window("main"), "aigis-shortcuts", ());
            }
            "lock" => {
                if let Some(actor) = app.try_state::<Actor>() {
                    actor.force_lock(app);
                }
            }
            "update" => {
                updates::start(app, true);
            }
            "auto-update" => updates::switch(app, &automatic),
            "quit" if updates::installing() => {
                app.dialog().message("正在安装更新，请稍候。").show(|_| {});
            }
            "quit" => {
                if let Some(actor) = app.try_state::<Actor>() {
                    actor.force_lock(app);
                }
                app.exit(0);
            }
            _ => {}
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

fn local(url: &tauri::Url) -> bool {
    (url.scheme() == "tauri" && url.host_str() == Some("localhost"))
        || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost"))
}

fn main() {
    #[cfg(feature = "ci-smoke")]
    std::panic::set_hook(Box::new(|info| {
        if let Some(location) = info.location() {
            eprintln!(
                "Desktop smoke failed: {} line {}",
                location.file(),
                location.line()
            );
        }
        std::process::exit(1);
    }));
    let started = std::time::Instant::now();
    let mut profile = String::from("default");
    let mut shift = cfg!(feature = "local-diagnostics");
    let mut no_hotkeys = false;
    let mut hidden = false;
    for arg in std::env::args().skip(1) {
        if let Some(name) = arg.strip_prefix("--profile=") {
            if !name.is_empty()
                && name.len() <= 32
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            {
                profile = name.to_owned();
            } else {
                return;
            }
        } else if arg == "--shift-hotkeys" {
            shift = true;
        } else if arg == "--start-hidden" {
            hidden = true;
        } else if arg == "--no-hotkeys" {
            no_hotkeys = true;
        } else {
            return;
        }
    }
    #[cfg(target_os = "macos")]
    let root = platform::profile_dir(&profile).expect("macOS user home directory");
    #[cfg(windows)]
    let root = {
        let exe = std::env::current_exe().expect("executable path");
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        if exe.with_file_name("installed.flag").is_file() {
            let Some(local) = local.filter(|p| p.is_absolute()) else {
                return;
            };
            if exe.parent() != Some(local.join("Programs/AigisType").as_path()) {
                return;
            }
            local.join("AigisType/data").join(&profile)
        } else {
            exe.with_file_name("data").join(&profile)
        }
    };
    #[cfg(feature = "ci-smoke")]
    let root = {
        // Never run fixture operations on an existing account or profile.
        let _ = root;
        let scratch =
            PathBuf::from(std::env::var_os("AT_SMOKE_DIR").expect("isolated test directory"))
                .join("fresh");
        std::fs::create_dir(&scratch).expect("new synthetic profile only");
        scratch
    };
    metrics::start(&root, started);
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(shortcut_handler)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            snapshot,
            unlock,
            lock,
            activity,
            new_invite,
            resend,
            import_file,
            accept_import,
            confirm,
            rename,
            revoke,
            compose_message,
            select_recipient,
            hide_contacts,
            begin_file_view,
            end_file_view,
            window_ready,
            request_accessibility,
            edit_hotkeys,
            save_hotkeys,
            restore_backup,
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            app.handle()
                .plugin(tauri_plugin_updater::Builder::new().build())?;
            std::fs::create_dir_all(&root)?;
            let label = if profile == "default" {
                "AigisType".to_owned()
            } else {
                format!("AigisType · {profile}")
            };
            #[cfg(windows)]
            let webview_data = root.join("webview");
            let main = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title(label)
                .inner_size(512.0, 650.0)
                .min_inner_size(410.0, 440.0)
                .center()
                .visible(!hidden && !cfg!(all(windows, feature = "ci-smoke")))
                .devtools(false)
                .on_navigation(local);
            #[cfg(windows)]
            let main = main.data_directory(webview_data);
            #[cfg(target_os = "macos")]
            let main = main.incognito(true);
            let main = main.build()?;
            popup::initialize()?;
            app.manage(Hotkeys::start(app.handle(), &root, shift, no_hotkeys));
            let actor =
                Actor::spawn(root.clone(), app.handle().clone()).map_err(std::io::Error::other)?;
            let lock_app = app.handle().clone();
            let lock_actor = actor.clone();
            if !platform::watch_session(
                platform::owner(&main)?,
                Arc::new(move || lock_actor.force_lock(&lock_app)),
            ) {
                // No unattended unlocked profile when the OS cannot deliver session lock notifications.
                return Err(std::io::Error::other("session notifications unavailable").into());
            }
            app.manage(actor);
            tray(app.handle(), &root)?;
            let handle = app.handle().clone();
            main.on_window_event(move |event| match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = handle.emit_to(
                        EventTarget::webview_window("main"),
                        "aigis-close-request",
                        (),
                    );
                }
                WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. })
                    if paths.len() == 1 =>
                {
                    if let Some(actor) = handle.try_state::<Actor>() {
                        let path = paths[0].clone();
                        let app = handle.clone();
                        actor.enqueue(move |engine| match engine.stage_file(path) {
                            Ok(preview) => {
                                let _ = app.emit_to(
                                    EventTarget::webview_window("main"),
                                    "aigis-import",
                                    preview,
                                );
                            }
                            Err(error) => {
                                let _ = app.emit_to(
                                    EventTarget::webview_window("main"),
                                    "aigis-error",
                                    error,
                                );
                            }
                        });
                    }
                }
                _ => {}
            });
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(actor) = handle.try_state::<Actor>() {
                    actor.force_lock(handle);
                }
            }
        }),
        Err(error) => {
            if cfg!(feature = "ci-smoke") {
                eprintln!("Desktop initialization failed: {error}");
                std::process::exit(1);
            }
            platform::startup_error(&error.to_string());
        }
    }
}
