//! Only the native menu can start an update. Never accept URLs or keys from IPC.
use crate::engine::Actor;
use std::{
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

const FEED: &str = "https://github.com/KennethXu05/AigisType/releases/latest/download/latest.json";
const BASE: &str = "https://github.com/KennethXu05/AigisType/releases/download";
const TARGET: &str = if cfg!(target_arch = "aarch64") {
    "darwin-aarch64"
} else {
    "darwin-x86_64"
};
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x86_64"
};
const LIMIT: u64 = 128 * 1024 * 1024;
static BUSY: AtomicBool = AtomicBool::new(false);

fn builder(app: &AppHandle, key: &str) -> tauri_plugin_updater::UpdaterBuilder {
    app.updater_builder()
        .pubkey(key)
        .target(TARGET)
        .timeout(Duration::from_secs(20))
        .version_comparator(|current, release| {
            release.version > current && release.version.pre.is_empty()
        })
}

fn package_url(version: &str) -> String {
    format!("{BASE}/v{version}/AigisType-macOS-{ARCH}.app.tar.gz")
}

fn advertised_size(update: &Update) -> Option<u64> {
    let package = &update.raw_json["platforms"][TARGET];
    let expected = package_url(&update.version);
    if package["url"].as_str()? != expected || update.download_url.as_str() != expected {
        return None;
    }
    package["size"].as_u64().filter(|n| (1..=LIMIT).contains(n))
}

// Authentication comes first. Then check signed contents, not only the manifest's label.
fn compatible(update: &Update, bytes: &[u8]) -> bool {
    if advertised_size(update) != Some(bytes.len() as u64) || update.verify(bytes).is_err() {
        return false;
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let Ok(entries) = tar.entries() else {
        return false;
    };
    let mut info = false;
    let mut exe = false;
    let mut signature = false;
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for file in entries {
        let Ok(mut file) = file else {
            return false;
        };
        let Ok(path) = file.path() else {
            return false;
        };
        let path = path.into_owned();
        let Ok(relative) = path.strip_prefix("AigisType.app/Contents") else {
            return false;
        };
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !file.header().entry_type().is_file()
            || !seen.insert(path.clone())
        {
            return false;
        }
        total = total.saturating_add(file.size());
        if total > LIMIT || seen.len() > 128 {
            return false;
        }
        match relative.to_str() {
            Some("Info.plist") if file.size() <= 65536 => {
                let mut data = Vec::new();
                if file.read_to_end(&mut data).is_err() {
                    return false;
                }
                let Ok(plist::Value::Dictionary(values)) = plist::from_bytes::<plist::Value>(&data)
                else {
                    return false;
                };
                info = [
                    ("CFBundleIdentifier", "com.aigistype.preview"),
                    ("CFBundleExecutable", "AigisType"),
                    ("CFBundleShortVersionString", update.version.as_str()),
                ]
                .into_iter()
                .all(|(k, v)| values.get(k).and_then(plist::Value::as_string) == Some(v));
            }
            Some("MacOS/AigisType") => {
                let mut header = [0; 16];
                let cpu: u32 = if cfg!(target_arch = "aarch64") {
                    0x0100000c
                } else {
                    0x01000007
                };
                exe = file.header().mode().is_ok_and(|m| m & 0o111 != 0)
                    && file.read_exact(&mut header).is_ok()
                    && header[..4] == 0xfeedfacfu32.to_le_bytes()
                    && header[4..8] == cpu.to_le_bytes()
                    && header[12..] == 2u32.to_le_bytes();
            }
            Some("_CodeSignature/CodeResources") => signature = file.size() > 0,
            Some(s) if s.starts_with("Resources/") => {}
            _ => return false,
        }
    }
    info && exe && signature
}

fn approved_install(update: &Update, bytes: &[u8], approved: bool) -> bool {
    approved && compatible(update, bytes) && update.install(bytes).is_ok()
}

async fn check(app: &AppHandle, updater: Updater) -> Result<&'static str, &'static str> {
    let Some(mut update) = updater
        .check()
        .await
        .map_err(|_| "无法获取更新，请检查网络和发布清单。")?
    else {
        return Ok("当前已是最新稳定版。");
    };
    let size = advertised_size(&update).ok_or("此更新与当前系统或发布渠道不匹配。")?;
    let message = format!(
        "下载并安装 AigisType {}（{:.1} MiB）？请先完成配对。更新需要锁定资料库并重启。",
        update.version,
        size as f64 / 1048576.0
    );
    let handle = app.clone();
    let approved = tauri::async_runtime::spawn_blocking(move || {
        handle
            .dialog()
            .message(message)
            .title("AigisType")
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    })
    .await
    .map_err(|_| "无法显示更新确认。")?;
    if !approved {
        return Ok("已取消更新。");
    }
    let actor = app.state::<Actor>().inner().clone();
    if actor.gate.unlocked.load(Ordering::Acquire) {
        return Err("请先锁定资料库，再检查更新。");
    }
    update.timeout = Some(Duration::from_secs(120));
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|_| "下载或签名验证失败，未安装更新。")?;
    actor.force_lock(app);
    if !tauri::async_runtime::spawn_blocking(move || approved_install(&update, &bytes, approved))
        .await
        .unwrap_or(false)
    {
        return Err("更新包验证或安装失败，请保留现有版本。");
    }
    app.restart()
}

pub fn start(app: &AppHandle) {
    let Some(key) = option_env!("AIGIS_UPDATE_PUBLIC_KEY").filter(|k| !k.is_empty()) else {
        app.dialog()
            .message("开发预览版没有配置正式更新公钥，未联网。")
            .show(|_| {});
        return;
    };
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let built = builder(&app, key)
            .endpoints(vec![FEED.parse().unwrap()])
            .and_then(|b| b.build());
        let message = match built {
            Ok(updater) => check(&app, updater).await.unwrap_or_else(|msg| msg),
            Err(_) => "更新配置不可用。",
        };
        BUSY.store(false, Ordering::Release);
        app.dialog()
            .message(message)
            .title("AigisType")
            .show(|_| {});
    });
}

#[cfg(feature = "ci-smoke")]
#[path = "../../../tests/p44_update.rs"]
pub mod smoke;
