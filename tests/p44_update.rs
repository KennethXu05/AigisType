use super::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

pub async fn run(app: &AppHandle) {
    let root = PathBuf::from(std::env::var_os("AT_SMOKE_DIR").unwrap()).join("upgrade");
    #[cfg(target_os = "macos")]
    let path = root.join("AigisType.app/Contents/MacOS/AigisType");
    #[cfg(windows)]
    let path = root.join("portable/AigisType.exe");
    let dest = path.parent().unwrap();
    #[cfg(windows)]
    let witness = dest.join("THIRD-PARTY.md");
    #[cfg(target_os = "macos")]
    let witness = path.clone();
    let key = fs::read_to_string(root.join("test.pub")).unwrap();
    let bytes = fs::read(root.join("package.tar.gz")).unwrap();
    let data = fs::read(root.join("latest.json")).unwrap();
    let signature = fs::read(root.join("latest.json.sig")).unwrap();
    let mut next = app.package_info().version.clone();
    next.patch += 1;
    let version = next.to_string();
    let manifest = signed_manifest(&data, &signature, &key, &version).unwrap();
    assert!(signed_manifest(&data, &signature, KEY, &version).is_err());
    let mut damaged_data = data.clone();
    damaged_data.push(b' ');
    assert!(signed_manifest(&damaged_data, &signature, &key, &version).is_err());
    let http = client().unwrap();
    if let Some(dir) = std::env::var_os("AT_RELEASE_VERIFY") {
        let dir = PathBuf::from(dir);
        let current = env!("CARGO_PKG_VERSION");
        let data = fs::read(dir.join("latest.json")).unwrap();
        let signature = fs::read(dir.join("latest.json.sig")).unwrap();
        let verified = signed_manifest(&data, &signature, KEY, current).unwrap();
        for (target, name) in [
            ("windows-x86_64", "AigisType-Windows-x64.tar.gz"),
            ("darwin-aarch64", "AigisType-macOS-arm64.app.tar.gz"),
            ("darwin-x86_64", "AigisType-macOS-x86_64.app.tar.gz"),
        ] {
            let entry = &verified["platforms"][target];
            let blob = fs::read(dir.join(name)).unwrap();
            assert_eq!(entry["size"], blob.len());
            assert_eq!(entry["sha256"], sha256(&blob));
            assert_eq!(entry["url"], release_url(current, name));
            let validator = builder(app, KEY)
                .target(target)
                .version_comparator(|_, _| true)
                .endpoints(vec![release_url(current, "latest.json").parse().unwrap()])
                .unwrap()
                .build()
                .unwrap();
            let update = validator.restore_update(verified.clone()).unwrap().unwrap();
            update.verify(&blob).unwrap();
            if target == TARGET {
                assert!(authenticated(&update, &blob));
            }
        }
        if std::env::var_os("AT_LIVE_VERIFY").is_some() {
            let public = get(&http, RELEASES, 2 * 1024 * 1024, 25).await.unwrap();
            let list = serde_json::from_slice(&public).unwrap();
            assert_eq!(newest(&list).unwrap().unwrap(), app.package_info().version);
            assert_eq!(
                get(&http, &release_url(current, "latest.json"), 65536, 25)
                    .await
                    .unwrap(),
                data
            );
            assert_eq!(
                get(&http, &release_url(current, "latest.json.sig"), 4096, 25)
                    .await
                    .unwrap(),
                signature
            );
            assert!(discover(app, &http).await.unwrap().is_none());
        }
        println!("PASS release metadata and all three signed packages");
    }
    let config = builder(app, key.trim())
        .executable_path(&path)
        .endpoints(vec!["https://127.0.0.1:1/latest.json".parse().unwrap()])
        .unwrap()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    assert!(config.check().await.is_err());
    for version in [env!("CARGO_PKG_VERSION"), "0.3.0", "99.0.0-beta.1"] {
        let mut old = manifest.clone();
        old["version"] = json!(version);
        assert!(config.restore_update(old).unwrap().is_none());
    }
    let mut wrong = manifest.clone();
    wrong["platforms"] = json!({"darwin-other": manifest["platforms"][TARGET]});
    assert!(config.restore_update(wrong).is_err());
    let mut bad = manifest.clone();
    bad["platforms"][TARGET]["signature"] = json!("invalid");
    let damaged = config.restore_update(bad).unwrap().unwrap();
    assert!(!install(&damaged, &bytes, dest, true));
    let mut relabeled = manifest.clone();
    relabeled["version"] = json!("99.0.1");
    relabeled["platforms"][TARGET]["url"] = json!(package_url("99.0.1"));
    assert!(config
        .restore_update(relabeled)
        .unwrap()
        .unwrap()
        .verify(&bytes)
        .is_err());
    let wrong: Value = serde_json::from_slice(&fs::read(root.join("wrong.json")).unwrap()).unwrap();
    let mismatch = config.restore_update(wrong).unwrap().unwrap();
    let wrong_bytes = fs::read(root.join("wrong.tar.gz")).unwrap();
    mismatch.verify(&wrong_bytes).unwrap();
    assert!(!install(&mismatch, &wrong_bytes, dest, true));
    let valid = config.restore_update(manifest).unwrap().unwrap();
    assert!(!install(&valid, &bytes, dest, false));
    assert_eq!(fs::read(&witness).unwrap(), b"previous");
    assert!(install(&valid, &bytes, dest, true));
    #[cfg(windows)]
    {
        assert_eq!(fs::read(&witness).unwrap(), b"updated");
        assert_eq!(fs::read(dest.join("data/sentinel")).unwrap(), b"unchanged");
    }
    assert!(fs::metadata(&path).unwrap().len() > 10000);
    println!("PASS signed updater: offline, unchanged, downgrade, channel, architecture, signature, version, cancel and install");
}
