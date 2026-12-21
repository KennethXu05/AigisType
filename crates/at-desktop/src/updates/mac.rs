use super::*;
use std::io::Read;
// Authentication comes first. Then check signed contents, not only the manifest's label.
fn compatible(update: &Update, bytes: &[u8]) -> bool {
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

pub(super) fn install(update: &Update, bytes: &[u8]) -> bool {
    compatible(update, bytes) && update.install(bytes).is_ok()
}
