#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]

mod app;
mod cloudflared;
mod config;
mod core;
mod fonts;
mod theme;

mod tray;
mod winutil;

#[cfg(feature = "gui")]
fn main() -> eframe::Result {
    #[cfg(windows)]
    {
        if let Some(code) = winutil::service_helper_if_requested() {
            std::process::exit(code);
        }
        if winutil::already_running() {
            return Ok(());
        }
    }
    app::run()
}

#[cfg(not(feature = "gui"))]
fn main() {}
