#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]

mod app;
mod cloudflared;
mod config;
mod core;
mod fonts;
mod i18n;
mod service_owner;
mod theme;

mod tray;
mod winutil;

#[cfg(feature = "gui")]
fn main() -> eframe::Result {
    let _ = i18n::init("auto");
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
