use std::{
    path::Path,
    time::{Duration, Instant},
};

#[cfg(feature = "local-diagnostics")]
mod local {
    use super::*;
    use std::{fs::OpenOptions, io::Write, path::PathBuf, sync::OnceLock};

    static METRICS: OnceLock<(PathBuf, Instant)> = OnceLock::new();

    pub fn start(root: &Path, started: Instant) {
        if std::fs::create_dir_all(root).is_ok() {
            let _ = METRICS.set((root.join("diagnostic-timings.csv"), started));
        }
    }

    pub fn record(event: &str, elapsed: Duration) {
        if let Some((path, started)) = METRICS.get() {
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                // Only fixed event names and durations are written.
                let _ = writeln!(
                    file,
                    "{},{},{},{}",
                    std::process::id(),
                    started.elapsed().as_micros(),
                    event,
                    elapsed.as_micros()
                );
            }
        }
    }

    pub fn ready() {
        if let Some((_, started)) = METRICS.get() {
            record("webview_ready", started.elapsed());
        }
    }
}

#[cfg(feature = "local-diagnostics")]
pub use local::*;

#[cfg(not(feature = "local-diagnostics"))]
pub fn start(_root: &Path, _started: Instant) {}
#[cfg(not(feature = "local-diagnostics"))]
pub fn record(_event: &str, _elapsed: Duration) {}
#[cfg(not(feature = "local-diagnostics"))]
pub fn ready() {}
