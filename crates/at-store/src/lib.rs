//! AT2 encrypted profiles and contact management.

#[cfg(all(windows, feature = "windows"))]
mod profile;
#[cfg(all(windows, feature = "windows"))]
mod sqlite;
#[cfg(all(windows, feature = "windows"))]
mod vault;

#[cfg(all(windows, feature = "windows"))]
pub use profile::*;
#[cfg(all(windows, feature = "windows"))]
pub use sqlite::version as sqlite_version;
