//! Upgrade only known program files. Never move the portable data directory.
use super::*;
use std::io::{self, Read};

const FILES: [&str; 5] = [
    "libsodium.dll",
    "WebView2Loader.dll",
    "THIRD-PARTY.md",
    "QQ试用步骤.md",
    "AigisType.exe",
];

fn x64(data: &[u8], dll: bool) -> bool {
    if !data.starts_with(b"MZ") || data.len() < 64 {
        return false;
    }
    let offset = u32::from_le_bytes(data[60..64].try_into().unwrap()) as usize;
    let Some(header) = data.get(offset..offset + 26) else {
        return false;
    };
    header.starts_with(b"PE\0\0\x64\x86")
        && header[24..26] == [0x0b, 2]
        && (header[23] & 0x20 != 0) == dll
}

fn extract(bytes: &[u8], stage: &Path, version: &str) -> io::Result<()> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let mut total = 0u64;
    let mut marker = false;
    for file in archive.entries()? {
        let mut file = file?;
        total = total.saturating_add(file.size());
        if total > LIMIT || !file.header().entry_type().is_file() {
            return Err(bad());
        }
        let name = String::from_utf8(file.path_bytes().to_vec()).map_err(|_| bad())?;
        if name == "version.txt" {
            if marker || file.size() > 64 {
                return Err(bad());
            }
            let mut s = String::new();
            file.read_to_string(&mut s)?;
            if s != version {
                return Err(bad());
            }
            marker = true;
            continue;
        }
        if !FILES.contains(&name.as_str()) || file.size() == 0 {
            return Err(bad());
        }
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        if (name.ends_with(".dll") || name.ends_with(".exe"))
            && !x64(&content, name.ends_with(".dll"))
        {
            return Err(bad());
        }
        let mut output = File::create_new(stage.join(name))?;
        output.write_all(&content)?;
        output.sync_all()?;
    }
    if !marker || FILES.iter().any(|name| !stage.join(name).is_file()) {
        return Err(bad());
    }
    Ok(())
}

fn replace(
    root: &Path,
    stage: &Path,
    old: &Path,
    verify: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    // Roll back in reverse order even if a later DLL is held open. Install the EXE last.
    let mut saved = Vec::new();
    let mut placed = Vec::new();
    let result = (|| {
        for name in FILES {
            let target = root.join(name);
            if target.try_exists()? {
                if !target.symlink_metadata()?.is_file() {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                fs::rename(&target, old.join(name))?;
                saved.push(name);
            }
            fs::rename(stage.join(name), &target)?;
            placed.push(name);
        }
        verify()
    })();
    if result.is_err() {
        for name in placed.into_iter().rev() {
            let _ = fs::rename(root.join(name), stage.join(name));
        }
        for name in saved.into_iter().rev() {
            let _ = fs::rename(old.join(name), root.join(name));
        }
    }
    result
}

pub(super) fn install(root: &Path, update: &Update, bytes: &[u8]) -> io::Result<()> {
    let stage = tempfile::Builder::new()
        .prefix(".aigis-new-")
        .tempdir_in(root)?;
    extract(bytes, stage.path(), &update.version)?;
    let backup = tempfile::Builder::new()
        .prefix(".aigis-old-")
        .tempdir_in(root)?;
    // Keep all originals until the final on-disk bytes match the verified payload.
    let expected = FILES.map(|name| fs::read(stage.path().join(name)).map(|b| sha256(&b)));
    let verify = || {
        for (name, hash) in FILES.into_iter().zip(expected) {
            if hash? != sha256(&fs::read(root.join(name))?) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    };
    if let Err(e) = replace(root, stage.path(), backup.path(), verify) {
        // Leave recoverable originals in place if the OS also prevented a rollback.
        if !matches!(
            backup.path().read_dir().map(|mut entries| entries.next()),
            Ok(None)
        ) {
            let _ = backup.keep();
        }
        return Err(e);
    }
    // Windows may retain the old mapped image until exit. No old file is executed.
    let _ = backup.close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rollback_on_late_failure_leaves_program_and_profile_intact() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let stage = root.join("stage");
        let old = root.join("old");
        for dir in [&stage, &old] {
            fs::create_dir(dir).unwrap();
        }
        for name in FILES {
            fs::write(root.join(name), "original").unwrap();
            if name != "AigisType.exe" {
                fs::write(stage.join(name), "new").unwrap();
            }
        }
        fs::create_dir(root.join("data")).unwrap();
        fs::write(root.join("data/account"), "keep").unwrap();
        fs::write(root.join("installed.flag"), "installed").unwrap();
        assert!(replace(root, &stage, &old, || Ok(())).is_err());
        fs::write(stage.join("AigisType.exe"), "new").unwrap();
        assert!(replace(root, &stage, &old, || {
            assert_eq!(fs::read(root.join("AigisType.exe"))?, b"new");
            Err(io::ErrorKind::InvalidData.into())
        })
        .is_err());
        assert_eq!(fs::read(root.join("installed.flag")).unwrap(), b"installed");
        for name in FILES {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"original")
        }
        assert_eq!(fs::read(root.join("data/account")).unwrap(), b"keep");
    }
}
