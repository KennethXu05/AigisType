use super::*;
use serde_json::json;

#[test]
fn daily_checks_persist_and_manual_checks_override() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    assert!(enabled(dir));
    assert_eq!(claim(dir, 100, false).unwrap(), 0);
    assert_eq!(claim(dir, 110, false).unwrap(), DAY - 10);
    assert_eq!(claim(dir, 100 + DAY, false).unwrap(), 0);
    toggle(dir, false).unwrap();
    assert!(!enabled(dir));
    assert_eq!(claim(dir, 100 + 2 * DAY, false).unwrap(), DAY);
    assert_eq!(claim(dir, 100 + 2 * DAY, true).unwrap(), 0);
    assert!(!enabled(dir));
    toggle(dir, true).unwrap();
    assert_eq!(claim(dir, 102 + 2 * DAY, false).unwrap(), DAY - 2);
    assert_eq!(claim(dir, 10, false).unwrap(), 0);
}
#[test]
fn only_public_beta_tags_ordered_by_version() {
    let list = json!([
    {"tag_name":"v0.4.10-beta","prerelease":true,"draft":false},
    {"tag_name":"v0.4.2-beta","prerelease":true,"draft":false},
    {"tag_name":"v1.0.0-beta","prerelease":true,"draft":true},
    {"tag_name":"v2.0.0-beta","prerelease":false,"draft":false},
    {"tag_name":"v3.0.0","prerelease":false,"draft":false}
    ]);
    assert_eq!(newest(&list).unwrap().unwrap(), Version::new(0, 4, 10));
    for bad in [
        "v0.4.1",
        "v1.0.0-rc-beta",
        "v1.0.0+else-beta",
        "v0.4.1-beta/abc",
    ] {
        assert!(beta_version(bad).is_none());
    }
    assert!(newest(&json!({})).is_err());
    assert!(!newer(&Version::new(0, 4, 1), &Version::new(0, 4, 0)));
}
#[test]
fn installation_requires_one_instance() {
    let temp = tempfile::tempdir().unwrap();
    let first = open_lock(temp.path(), "running.lock").unwrap();
    let second = open_lock(temp.path(), "running.lock").unwrap();
    first.lock_shared().unwrap();
    second.lock_shared().unwrap();
    first.unlock().unwrap();
    assert!(first.try_lock().is_err());
    drop(second);
    first.try_lock().unwrap();
}
#[test]
fn embedded_beta_key_and_invalid_signature() {
    let key = String::from_utf8(STANDARD.decode(KEY.trim()).unwrap()).unwrap();
    minisign_verify::PublicKey::decode(&key).unwrap();
    assert!(signed_manifest(b"{}", b"bad", KEY, "0.4.1").is_err());
}
