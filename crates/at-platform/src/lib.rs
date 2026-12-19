//! User-scoped protection and platform integration.

#[cfg(all(windows, feature = "dpapi"))]
pub mod dpapi;

#[cfg(all(windows, feature = "protection"))]
pub use dpapi as protection;

#[cfg(all(target_os = "macos", feature = "protection"))]
#[path = "keychain.rs"]
pub mod protection;
