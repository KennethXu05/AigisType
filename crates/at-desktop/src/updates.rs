//! Beta updates are controlled by native menus. No URL, key, or install path comes from IPC.
use crate::engine::Actor;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{menu::CheckMenuItem, AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_updater::{Update, UpdaterExt};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

const RELEASES: &str = "https://api.github.com/repos/KennethXu05/AigisType/releases?per_page=30";
const BASE: &str = "https://github.com/KennethXu05/AigisType/releases/download";
const KEY: &str = include_str!("../beta.pub");
const TARGET: &str = if cfg!(windows) {
    "windows-x86_64"
} else if cfg!(target_arch = "aarch64") {
    "darwin-aarch64"
} else {
    "darwin-x86_64"
};
const FILE: &str = if cfg!(windows) {
    "AigisType-Windows-x64.tar.gz"
} else if cfg!(target_arch = "aarch64") {
    "AigisType-macOS-arm64.app.tar.gz"
} else {
    "AigisType-macOS-x86_64.app.tar.gz"
};
const LIMIT: u64 = 128 * 1024 * 1024;
const DAY: u64 = 24 * 60 * 60;
const INVALID: &str = "更新清单或签名无效，未安装。";
const NETWORK: &str = "无法获取更新，请检查网络后重试。";
static BUSY: AtomicBool = AtomicBool::new(false);
static INSTALLING: AtomicBool = AtomicBool::new(false);
type Outcome<T> = Result<T, &'static str>;

pub fn installing() -> bool {
    INSTALLING.load(Ordering::Acquire)
}

struct Settings {
    dir: PathBuf,
    wake: mpsc::Sender<()>,
    instance: Mutex<Option<File>>,
}
fn enabled(dir: &Path) -> bool {
    matches!(dir.join("disabled").try_exists(), Ok(false))
}
fn toggle(dir: &Path, on: bool) -> io::Result<()> {
    let flag = dir.join("disabled");
    if on {
        if flag.try_exists()? {
            fs::remove_file(flag)?;
        }
    } else {
        fs::write(flag, b"off")?;
    }
    Ok(())
}
fn open_lock(dir: &Path, name: &str) -> io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(name))
}
fn claim(dir: &Path, now: u64, manual: bool) -> io::Result<u64> {
    let lock = open_lock(dir, "schedule.lock")?;
    lock.lock()?;
    if !manual && !enabled(dir) {
        return Ok(DAY);
    }
    let stamp = dir.join("last-check");
    let last = fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    if !manual {
        if let Some(time) = last.filter(|t| *t <= now && now - *t < DAY) {
            return Ok(DAY - (now - time));
        }
    }
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    write!(file, "{now}")?;
    file.as_file().sync_all()?;
    file.persist(stamp).map_err(|e| e.error)?;
    Ok(0)
}

pub fn setup(app: &AppHandle, profile: &Path) -> tauri::Result<CheckMenuItem<tauri::Wry>> {
    let dir = profile
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)
        .map_err(io::Error::from)?
        .join(".updates");
    fs::create_dir_all(&dir)?;
    let instance = open_lock(&dir, "running.lock")?;
    instance.lock_shared()?;
    let item = CheckMenuItem::with_id(
        app,
        "auto-update",
        "自动检查更新（每天）",
        true,
        enabled(&dir),
        None::<&str>,
    )?;
    let (wake, rx) = mpsc::channel();
    app.manage(Settings {
        dir,
        wake,
        instance: Mutex::new(Some(instance)),
    });
    if !cfg!(feature = "ci-smoke") {
        let handle = app.clone();
        std::thread::Builder::new()
            .name("aigis-update".into())
            .spawn(move || {
                let mut wait = Duration::from_secs(15);
                loop {
                    match rx.recv_timeout(wait) {
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(()) => {
                            wait = Duration::from_secs(1);
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    wait = Duration::from_secs(start(&handle, false));
                }
            })?;
    }
    Ok(item)
}

pub fn switch(app: &AppHandle, item: &CheckMenuItem<tauri::Wry>) {
    let state = app.state::<Settings>();
    let requested = item.is_checked().unwrap_or(false);
    if toggle(&state.dir, requested).is_err() {
        app.dialog()
            .message("无法保存更新偏好，请检查目录权限。")
            .show(|_| {});
    }
    let _ = item.set_checked(enabled(&state.dir));
    let _ = state.wake.send(());
}

fn newer(current: &Version, next: &Version) -> bool {
    next > current && next.pre.is_empty() && next.build.is_empty()
}

fn beta_version(tag: &str) -> Option<Version> {
    let text = tag.strip_prefix('v')?.strip_suffix("-beta")?;
    let version = Version::parse(text).ok()?;
    (version.pre.is_empty() && version.build.is_empty() && version.to_string() == text)
        .then_some(version)
}

fn newest(list: &Value) -> Outcome<Option<Version>> {
    Ok(list
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == true)
        .filter_map(|r| beta_version(r["tag_name"].as_str()?))
        .max())
}

fn release_url(version: &str, file: &str) -> String {
    format!("{BASE}/v{version}-beta/{file}")
}
fn package_url(version: &str) -> String {
    release_url(version, FILE)
}

fn builder(app: &AppHandle, key: &str) -> tauri_plugin_updater::UpdaterBuilder {
    app.updater_builder()
        .pubkey(key.trim())
        .target(TARGET)
        .timeout(Duration::from_secs(20))
        .version_comparator(|current, release| newer(&current, &release.version))
}

fn advertised_size(update: &Update) -> Option<u64> {
    let package = &update.raw_json["platforms"][TARGET];
    let expected = package_url(&update.version);
    if package["url"].as_str()? != expected || update.download_url.as_str() != expected {
        return None;
    }
    package["size"].as_u64().filter(|s| (1..=LIMIT).contains(s))
}

fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

fn authenticated(update: &Update, bytes: &[u8]) -> bool {
    advertised_size(update) == Some(bytes.len() as u64)
        && update.verify(bytes).is_ok()
        && update.raw_json["platforms"][TARGET]["sha256"] == sha256(bytes)
}

fn signed_manifest(data: &[u8], sig: &[u8], key: &str, version: &str) -> Outcome<Value> {
    fn decode(s: &str) -> Outcome<String> {
        String::from_utf8(STANDARD.decode(s.trim()).map_err(|_| INVALID)?).map_err(|_| INVALID)
    }
    let public = minisign_verify::PublicKey::decode(&decode(key)?).map_err(|_| INVALID)?;
    let signature = minisign_verify::Signature::decode(&decode(
        std::str::from_utf8(sig).map_err(|_| INVALID)?,
    )?)
    .map_err(|_| INVALID)?;
    public.verify(data, &signature, true).map_err(|_| INVALID)?;
    let value: Value = serde_json::from_slice(data).map_err(|_| INVALID)?;
    if value["channel"] != "beta" || value["version"] != version || value["product"] != "AigisType"
    {
        return Err(INVALID);
    }
    Ok(value)
}

fn client() -> Outcome<reqwest::Client> {
    // Match the crypto provider used by the pinned Tauri updater.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .https_only(true)
        .user_agent("AigisType-beta-updater")
        .redirect(reqwest::redirect::Policy::limited(4))
        .connect_timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| NETWORK)
}
async fn get(client: &reqwest::Client, url: &str, limit: u64, seconds: u64) -> Outcome<Vec<u8>> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(seconds))
        .send()
        .await
        .map_err(|_| NETWORK)?;
    if !response.status().is_success() {
        return Err(NETWORK);
    }
    if response.content_length().is_some_and(|n| n > limit) {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if (bytes.len() + chunk.len()) as u64 > limit {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn discover(app: &AppHandle, client: &reqwest::Client) -> Outcome<Option<Update>> {
    let json = get(client, RELEASES, 2 * 1024 * 1024, 25).await?;
    let list: Value = serde_json::from_slice(&json).map_err(|_| INVALID)?;
    let version = newest(&list)?.ok_or(INVALID)?;
    if !newer(&app.package_info().version, &version) {
        return Ok(None);
    }
    let version = version.to_string();
    let url = release_url(&version, "latest.json");
    let data = get(client, &url, 65536, 25).await?;
    let sig = get(client, &format!("{url}.sig"), 4096, 25).await?;
    let manifest = signed_manifest(&data, &sig, KEY, &version)?;
    let updater = builder(app, KEY)
        .endpoints(vec![url.parse().map_err(|_| INVALID)?])
        .and_then(|b| b.build())
        .map_err(|_| INVALID)?;
    updater.restore_update(manifest).map_err(|_| INVALID)
}

fn install(update: &Update, bytes: &[u8], root: &Path, approved: bool) -> bool {
    if !approved || !authenticated(update, bytes) {
        return false;
    }
    #[cfg(windows)]
    {
        windows::install(root, update, bytes).is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        let _ = root;
        mac::install(update, bytes)
    }
}

fn exclusive(app: &AppHandle, update: &Update, bytes: &[u8]) -> Outcome<()> {
    let state = app.state::<Settings>();
    let mut guard = state.instance.lock().map_err(|_| INVALID)?;
    let instance = guard.take().ok_or(INVALID)?;
    instance.unlock().map_err(|_| INVALID)?;
    if instance.try_lock().is_err() {
        let _ = instance.lock_shared();
        *guard = Some(instance);
        return Err("请退出其他 AigisType 实例后重试。");
    }
    let result = (|| {
        let path = std::env::current_exe().map_err(|_| INVALID)?;
        #[cfg(windows)]
        if path.file_name().and_then(|s| s.to_str()) != Some("AigisType.exe") {
            return Err("请从完整的 AigisType 安装或便携目录运行更新。");
        }
        #[cfg(target_os = "macos")]
        if !path.ends_with("AigisType.app/Contents/MacOS/AigisType") {
            return Err("请从已安装的 AigisType.app 运行更新。");
        }
        if !install(update, bytes, path.parent().ok_or(INVALID)?, true) {
            return Err("签名、文件或安装目录检查失败。请确认目录可写并重试。");
        }
        Ok(())
    })();
    let _ = instance.unlock();
    let _ = instance.lock_shared();
    *guard = Some(instance);
    result
}

async fn check(app: &AppHandle, manual: bool) -> Outcome<Option<&'static str>> {
    let http = client()?;
    let Some(update) = discover(app, &http).await? else {
        return Ok(manual.then_some("当前已是最新测试版。"));
    };
    let size = advertised_size(&update).ok_or(INVALID)?;
    if !manual && !enabled(&app.state::<Settings>().dir) {
        return Ok(None);
    }
    let notes = update.raw_json["notes"]
        .as_str()
        .ok_or(INVALID)?
        .chars()
        .take(700)
        .collect::<String>();
    let message = format!(
        "发现 v{}-beta（{:.2} MiB）\n\n{}\n\n确认后将锁定资料库、下载、验签、安装并重启。未完成的配对将取消，请先保存工作。\n\n现在更新吗？",
        update.version, size as f64 / 1048576.0, notes
    );
    let handle = app.clone();
    let approved = tauri::async_runtime::spawn_blocking(move || {
        handle
            .dialog()
            .message(message)
            .title("AigisType · 测试版更新")
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    })
    .await
    .map_err(|_| "无法显示更新确认。")?;
    if !approved {
        return Ok(None);
    }
    INSTALLING.store(true, Ordering::Release);
    let actor = app.state::<Actor>().inner().clone();
    actor.force_lock(app);
    actor
        .request(|e| {
            e.lock();
            Ok(())
        })
        .await
        .map_err(|_| "无法锁定资料库，请重试。")?;
    let bytes = get(&http, update.download_url.as_str(), size, 180).await?;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || exclusive(&handle, &update, &bytes))
        .await
        .map_err(|_| INVALID)??;
    app.restart()
}

pub fn start(app: &AppHandle, manual: bool) -> u64 {
    if BUSY.swap(true, Ordering::AcqRel) {
        if manual {
            app.dialog().message("更新检查正在进行中。").show(|_| {});
        }
        return 60;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let delay = claim(&app.state::<Settings>().dir, now, manual);
    if !matches!(delay, Ok(0)) {
        BUSY.store(false, Ordering::Release);
        if manual {
            app.dialog()
                .message("无法保存检查时间，请检查资料目录权限。")
                .show(|_| {});
        }
        return delay.unwrap_or(DAY);
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = check(&app, manual).await;
        let installing = INSTALLING.swap(false, Ordering::AcqRel);
        BUSY.store(false, Ordering::Release);
        let message = match result {
            Ok(msg) => msg,
            Err(e) if manual || installing => Some(e),
            Err(_) => None,
        };
        if let Some(text) = message {
            app.dialog().message(text).title("AigisType").show(|_| {});
        }
    });
    DAY
}

#[cfg(feature = "ci-smoke")]
#[path = "../../../tests/p44_update.rs"]
pub mod smoke;

#[cfg(test)]
#[path = "../../../tests/p441_update.rs"]
mod tests;
