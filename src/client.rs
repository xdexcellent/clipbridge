#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod client_net;
#[cfg(windows)]
mod client_store;
#[cfg(windows)]
mod client_win;

#[cfg(windows)]
fn main() {
    client_win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ClipBridge client requires Windows");
}
