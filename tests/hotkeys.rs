use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Fake(RefCell<Vec<Chord>>);
impl Registry for Fake {
    fn set(&self, chord: Chord, enabled: bool) -> bool {
        let mut live = self.0.borrow_mut();
        match (enabled, live.iter().position(|k| *k == chord)) {
            (true, None) => live.push(chord),
            (false, Some(index)) => {
                live.remove(index);
            }
            _ => return false,
        }
        true
    }
}

#[test]
fn defaults_and_supported_physical_codes() {
    let default = defaults(false);
    assert_eq!(default.map(|k| k.key), *b"KEDV");
    assert_eq!(
        default.map(|k| k.mods),
        if cfg!(target_os = "macos") {
            [10, 10, 11, 10]
        } else {
            [3; 4]
        }
    );
    assert_eq!(
        defaults(true),
        default.map(|k| Chord {
            mods: k.mods | SHIFT,
            ..k
        })
    );
    for key in (b'A'..=b'Z').chain(b'0'..=b'9').chain(112..=123) {
        for mods in 0..=15 {
            assert_eq!(
                Chord { key, mods }.shortcut().is_ok(),
                key >= 112 || mods & !SHIFT != 0
            );
        }
    }
    for (key, mods) in [(b'Z', 16), (13, 1), (0, 3), (124, 0)] {
        assert!(Chord { key, mods }.shortcut().is_err());
    }
    assert!(validate(&[default[0]; 4]).is_err());
}

#[test]
fn swaps_full_chord_routing_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let registry = Fake::default();
    let config = Hotkeys::start(&registry, root.path(), false, false);
    let mut keys = defaults(false);
    keys.swap(0, 1);
    keys[2] = Chord {
        key: b'7',
        mods: CTRL,
    };
    keys[3] = Chord {
        key: b'7',
        mods: CTRL | SHIFT,
    };
    config.save(&registry, keys).unwrap();
    for (action, k) in ACTIONS.into_iter().zip(keys) {
        assert_eq!(config.lookup(&k.shortcut().unwrap()), Some((action, k)));
    }
    assert_eq!(registry.0.borrow().len(), 4);
    assert_eq!(
        Hotkeys::start(&Fake::default(), root.path(), false, false)
            .settings()
            .keys,
        keys
    );
    assert_eq!(
        Hotkeys::start(&Fake::default(), root.path(), true, false)
            .settings()
            .keys,
        defaults(true)
    );
}

#[test]
fn partial_conflict_and_io_failure_roll_back() {
    let root = tempfile::tempdir().unwrap();
    let registry = Fake::default();
    let config = Hotkeys::start(&registry, root.path(), false, false);
    let old = defaults(false);
    config.save(&registry, old).unwrap();
    let mut keys = old;
    keys[0] = Chord { key: 112, mods: 0 };
    keys[1] = Chord {
        key: 123,
        mods: ALT,
    };
    assert!(registry.set(keys[1], true));
    assert!(config.save(&registry, keys).is_err());
    assert!(registry.set(keys[1], false));
    assert_eq!(*registry.0.borrow(), old);
    assert_eq!(load(&config.path, keys), (old, false));
    std::fs::remove_file(&config.path).unwrap();
    std::fs::create_dir(&config.path).unwrap();
    assert!(config.save(&registry, keys).is_err());
    assert_eq!(config.settings().keys, old);
    assert_eq!(registry.0.borrow().len(), 4);
    assert!(old.iter().all(|k| registry.0.borrow().contains(k)));
}

#[test]
fn recover_invalid_file_or_occupied_key_and_respect_disabled_mode() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("hotkeys.json"), b"[]").unwrap();
    let registry = Fake::default();
    let keys = defaults(false);
    assert!(registry.set(keys[2], true));
    let config = Hotkeys::start(&registry, root.path(), false, false);
    assert!(config.settings().invalid_keys);
    assert_eq!(config.settings().conflicts, ["D"]);
    assert!(config.lookup(&keys[2].shortcut().unwrap()).is_none());
    assert!(registry.set(keys[2], false));
    config.save(&registry, keys).unwrap();
    assert!(!config.settings().invalid_keys && config.settings().conflicts.is_empty());
    let empty = Fake::default();
    let disabled = Hotkeys::start(&empty, root.path(), false, true);
    disabled.save(&empty, defaults(true)).unwrap();
    assert!(disabled
        .lookup(&defaults(true)[0].shortcut().unwrap())
        .is_none());
    assert!(empty.0.borrow().is_empty());
}
