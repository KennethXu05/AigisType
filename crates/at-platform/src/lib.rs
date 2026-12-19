//! Windows user-scoped protection and platform integration.

#[cfg(all(windows, feature = "dpapi"))]
pub mod dpapi;
