//! Profile-local shortcut settings. Never hold the dispatch lock during an OS call.
use crate::engine::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut};

pub const ACTIONS: [&str; 4] = ["K", "E", "D", "V"];
const NAMES: [&str; 4] = ["选择联系人", "框选加密", "框选查看", "剪贴板查看"];
const CTRL: u8 = 1;
const ALT: u8 = 2;
const SHIFT: u8 = 4;
const SUPER: u8 = 8;

// Physical letter/digit positions use ASCII, function keys use 112..=123.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Chord {
    pub key: u8,
    pub mods: u8,
}
pub type Bindings = [Chord; 4];

impl Chord {
    fn name(self) -> Result<String> {
        match self.key {
            b'A'..=b'Z' | b'0'..=b'9' => Ok(char::from(self.key).to_string()),
            112..=123 => Ok(format!("F{}", self.key - 111)),
            _ => Err("请选择字母、数字或 F1–F12。".into()),
        }
    }

    fn shortcut(self) -> Result<Shortcut> {
        let key = self
            .name()?
            .parse::<Shortcut>()
            .map_err(|_| "不支持此按键。")?
            .key;
        if self.mods > 15 || (self.key < 112 && self.mods & (CTRL | ALT | SUPER) == 0) {
            return Err("字母和数字需要搭配 Ctrl、Alt 或系统键。".into());
        }
        let mut mods = Modifiers::empty();
        for (bit, flag) in [
            (CTRL, Modifiers::CONTROL),
            (ALT, Modifiers::ALT),
            (SHIFT, Modifiers::SHIFT),
            (SUPER, Modifiers::SUPER),
        ] {
            if self.mods & bit != 0 {
                mods |= flag;
            }
        }
        Ok(Shortcut::new(Some(mods), key))
    }

    pub fn label(self) -> String {
        let names = if cfg!(target_os = "macos") {
            ["⌃", "⌥", "⇧", "⌘"]
        } else {
            ["Ctrl+", "Alt+", "Shift+", "Win+"]
        };
        let mut label = String::new();
        for (i, name) in names.iter().enumerate() {
            if self.mods & (1 << i) != 0 {
                label.push_str(name);
            }
        }
        label + &self.name().unwrap_or_default()
    }
}

fn defaults(shift: bool) -> Bindings {
    let base =
        ALT | if cfg!(target_os = "macos") {
            SUPER
        } else {
            CTRL
        } | if shift { SHIFT } else { 0 };
    (*b"KEDV").map(|key| Chord {
        key,
        mods: base
            | if cfg!(target_os = "macos") && key == b'D' {
                CTRL
            } else {
                0
            },
    })
}

fn validate(keys: &Bindings) -> Result<()> {
    for (i, key) in keys.iter().enumerate() {
        key.shortcut()?;
        if let Some(j) = keys[..i].iter().position(|other| other == key) {
            return Err(format!(
                "「{}」和「{}」不能使用同一快捷键。",
                NAMES[j], NAMES[i]
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Serialize)]
pub struct Settings {
    pub keys: Bindings,
    pub defaults: Bindings,
    pub conflicts: Vec<String>,
    pub no_hotkeys: bool,
    pub invalid_keys: bool,
}

pub struct Hotkeys {
    path: PathBuf,
    current: Mutex<Settings>,
    saving: Mutex<()>,
    pub editing: AtomicBool,
}

pub trait Registry {
    fn set(&self, chord: Chord, enabled: bool) -> bool;
}

impl Registry for AppHandle {
    fn set(&self, chord: Chord, enabled: bool) -> bool {
        let Ok(key) = chord.shortcut() else {
            return false;
        };
        if enabled {
            self.global_shortcut().register(key).is_ok()
        } else {
            self.global_shortcut().unregister(key).is_ok()
        }
    }
}

fn load(path: &Path, fallback: Bindings) -> (Bindings, bool) {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) => return (fallback, e.kind() != io::ErrorKind::NotFound),
    };
    let mut bytes = vec![];
    if file.take(4097).read_to_end(&mut bytes).is_ok() && bytes.len() <= 4096 {
        if let Ok(keys) = serde_json::from_slice::<Bindings>(&bytes) {
            if validate(&keys).is_ok() {
                return (keys, false);
            }
        }
    }
    (fallback, true)
}

fn store(path: &Path, keys: &Bindings) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(&mut file, keys)?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

impl Hotkeys {
    pub fn start(registry: &impl Registry, root: &Path, shift: bool, disabled: bool) -> Self {
        let path = root.join(if shift {
            "hotkeys-shift.json"
        } else {
            "hotkeys.json"
        });
        let defaults = defaults(shift);
        let (keys, invalid_keys) = load(&path, defaults);
        let mut conflicts = vec![];
        for (action, key) in ACTIONS.iter().zip(keys) {
            if !disabled && !registry.set(key, true) {
                conflicts.push((*action).to_owned());
            }
        }
        Self {
            path,
            current: Mutex::new(Settings {
                keys,
                defaults,
                conflicts,
                no_hotkeys: disabled,
                invalid_keys,
            }),
            saving: Mutex::new(()),
            editing: AtomicBool::new(false),
        }
    }

    pub fn settings(&self) -> Settings {
        self.current.lock().unwrap().clone()
    }

    pub fn lookup(&self, shortcut: &Shortcut) -> Option<(&'static str, Chord)> {
        let settings = self.current.lock().unwrap();
        if settings.no_hotkeys {
            return None;
        }
        ACTIONS.into_iter().zip(settings.keys).find(|(id, chord)| {
            !settings.conflicts.iter().any(|name| name == id)
                && chord.shortcut().is_ok_and(|key| key == *shortcut)
        })
    }

    pub fn save(&self, registry: &impl Registry, keys: Bindings) -> Result<()> {
        validate(&keys)?;
        let _guard = self
            .saving
            .try_lock()
            .map_err(|_| "请等待上一次保存完成。")?;
        let mut state = self.settings();
        let live: Vec<_> = state
            .keys
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !state.no_hotkeys && !state.conflicts.iter().any(|s| s == ACTIONS[*i]))
            .collect();
        let mut added = Vec::new();
        let mut removed = Vec::new();
        let result = (|| {
            // Keep shared registrations (including swaps). Acquire new ones first.
            for (i, key) in keys.iter().copied().enumerate() {
                if state.no_hotkeys || live.iter().any(|(_, k)| *k == key) {
                    continue;
                }
                if !registry.set(key, true) {
                    return Err(format!(
                        "「{}」的 {} 已被占用或系统不支持，请换一组。",
                        NAMES[i],
                        key.label()
                    ));
                }
                added.push(key);
            }
            for &(i, key) in &live {
                if keys.contains(&key) {
                    continue;
                }
                if !registry.set(key, false) {
                    return Err(format!("无法释放 {}，请重试。", key.label()));
                }
                removed.push((i, key));
            }
            store(&self.path, &keys)
                .map_err(|_| "无法保存快捷键，请检查资料库目录的写入权限。".to_owned())
        })();
        if let Err(message) = result {
            let mut incomplete = false;
            for key in added {
                incomplete |= !registry.set(key, false);
            }
            for (i, key) in removed {
                if !registry.set(key, true) {
                    state.conflicts.push(ACTIONS[i].to_owned());
                    incomplete = true;
                }
            }
            if incomplete {
                *self.current.lock().unwrap() = state;
                return Err(format!("{message} 部分快捷键未能恢复，请重启后检查。"));
            }
            return Err(message);
        }
        state.keys = keys;
        state.conflicts.clear();
        state.invalid_keys = false;
        *self.current.lock().unwrap() = state;
        Ok(())
    }

    pub fn editing(&self) -> bool {
        self.editing.load(Ordering::Acquire)
    }
}

#[cfg(test)]
#[path = "../../../tests/hotkeys.rs"]
mod tests;
