//! Modarr: one window for Twitch and YouTube chat, with the tools to moderate both.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod auth;
mod model;
mod signin;
mod store;
#[cfg(test)]
mod tests_app;
#[cfg(test)]
mod tests_net;
mod twitch;
mod update;
mod view;
mod youtube;

use app::{App, Message};
use iced::{Task, Theme, window};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};

const ICON: &[u8] = include_bytes!("../assets/modarr-64.rgba");
pub const FONTS: [&[u8]; 2] = [include_bytes!("../assets/AtkinsonNext-Regular.ttf"), include_bytes!("../assets/AtkinsonNext-Bold.ttf")];

/// Where history and settings live: %APPDATA%\Modarr on Windows.
fn folder() -> PathBuf {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("XDG_DATA_HOME")).map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Modarr")
}

fn vault() -> Arc<dyn auth::Vault> {
    #[cfg(windows)]
    return Arc::new(auth::SystemVault);
    #[cfg(not(windows))]
    return Arc::new(auth::MemoryVault::default());
}

fn boot() -> (App, Task<Message>) {
    let (store, problem) = match store::Store::open(&folder().join("modarr.db")) {
        Ok(store) => (store, None),
        Err(e) => (store::Store::in_memory(), Some(format!("History and notes will not be saved: {e}"))),
    };
    (App::new(store, vault(), problem), Task::batch(FONTS.map(|f| iced::font::load(f).map(|_| Message::Fonts)).into_iter().chain([Task::done(Message::LookForUpdate(false))])))
}

fn main() -> iced::Result {
    let _ = fs::create_dir_all(folder());
    // Two copies would use up each other's Twitch sign-in, so the second one leaves.
    let lock = fs::File::create(folder().join("lock"));
    // After an update, the old copy is just closing.
    let tries = if std::env::args().any(|a| a == update::WAIT) { 100 } else { 1 };
    let is_taken = |file: &fs::File| (0..tries).all(|n| {
        if n > 0 { std::thread::sleep(Duration::from_millis(100)); }
        matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
    });
    if lock.as_ref().is_ok_and(is_taken) { return Ok(()); }
    update::tidy();
    iced::application(boot, App::update, view::view)
        .title("Modarr")
        .theme(|_: &App| Theme::Dark)
        .default_font(view::REGULAR)
        .subscription(App::subscription)
        .window(window::Settings {
            size: app::FULL, min_size: Some((380.0, 420.0).into()),
            icon: window::icon::from_rgba(ICON.to_vec(), 64, 64).ok(), ..window::Settings::default()
        })
        .run()
}
