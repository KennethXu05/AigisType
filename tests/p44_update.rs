use super::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

pub async fn run(app: &AppHandle) {
    let root = PathBuf::from(std::env::var_os("AT_SMOKE_DIR").unwrap()).join("upgrade");
    let path = root.join("AigisType.app/Contents/MacOS/AigisType");
    let key = fs::read_to_string(root.join("test.pub")).unwrap();
    let bytes = fs::read(root.join("package.tar.gz")).unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("latest.json")).unwrap()).unwrap();
    let config = builder(app, key.trim())
        .executable_path(&path)
        .endpoints(vec!["https://127.0.0.1:1/latest.json".parse().unwrap()])
        .unwrap()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    assert!(config.check().await.is_err());
    for version in ["0.4.0", "0.3.0", "0.5.0-beta.1"] {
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
    assert!(!approved_install(&damaged, &bytes, true));
    let mut relabeled = manifest.clone();
    relabeled["version"] = json!("0.4.2");
    relabeled["platforms"][TARGET]["url"] = json!(package_url("0.4.2"));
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
    assert!(!approved_install(&mismatch, &wrong_bytes, true));
    let valid = config.restore_update(manifest).unwrap().unwrap();
    assert!(!approved_install(&valid, &bytes, false));
    assert_eq!(fs::read(&path).unwrap(), b"previous");
    assert!(approved_install(&valid, &bytes, true));
    assert!(fs::metadata(&path).unwrap().len() > 10000);
    println!("PASS signed updater: offline, unchanged, downgrade, channel, architecture, signature, version, cancel and install");
}
