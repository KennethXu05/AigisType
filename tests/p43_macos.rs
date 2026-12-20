use super::*;

#[test]
fn profiles_live_under_the_user_support_directory() {
    let a = profile_dir("Alice").unwrap();
    let b = profile_dir("Bob").unwrap();
    assert!(a.is_absolute() && a.ends_with("Library/Application Support/AigisType/Alice"));
    assert_ne!(a, b);
}

#[test]
fn cancelled_selection_never_enters_ax_and_non_packets_never_write() {
    let stale = Focus::default();
    assert_eq!(draft(stale, || Err(FocusChanged)), Err(FocusChanged));
    assert_eq!(selected_text(stale, || Err(Timeout)), Err(Timeout));
    assert!(clipboard_write(0, "fixture", 0).is_err());
    assert!(clipboard_write(0, &format!("AT2.{}", "a".repeat(1497)), 0).is_err());
    assert!(Unsupported.hint(true).contains("⌥⇧⌘V"));
    assert!(Unsupported.hint(false).contains("⌥⌘V"));
}
