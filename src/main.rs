#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]
mod cache;
#[cfg(windows)]
mod device;
#[cfg(windows)]
mod imaging;
mod lovingcool;
mod media;
mod model;
#[cfg(windows)]
mod play;
mod portable;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    if let Err(e) = shell::run() {
        shell::error(&format!("{e:#}"))
    }
}
#[cfg(not(windows))]
fn main() {
    println!("RustyPanel requires Windows 10 or 11.");
}
#[cfg(windows)]
mod sensors;

#[cfg(windows)]
mod profile_editor;
#[cfg(windows)]
mod recovery;

#[cfg(windows)]
mod preview;
