//! AT2 encrypted profiles and contact management.
#![cfg(feature = "profiles")]

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("Encrypted profiles require Windows or macOS system protection.");

mod profile;
mod sqlite;
mod vault;

pub use profile::*;
pub use sqlite::version as sqlite_version;
