#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "selection_check/windows.rs"]
mod check;

fn main() {
    #[cfg(windows)]
    check::run();
    #[cfg(not(windows))]
    eprintln!("This diagnostic requires Windows UI Automation.");
}
