//! Modarr: one window for Twitch and YouTube chat, with the tools to moderate both.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod auth;
mod emotes;
mod files;
#[cfg(windows)]
mod install;
mod line;
mod minimal;
mod model;
mod signin;
mod store;
#[cfg(test)]
mod tests_app;
#[cfg(test)]
mod tests_net;
mod theme;
mod twitch;
mod update;
mod view;
mod youtube;

use app::{App, Message};
use iced::{Task, window};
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

/// Deletes everything that Modarr keeps on this PC. The sign-ins go first: they matter most.
#[cfg(windows)]
fn forget() -> model::Outcome<()> {
    for name in model::Platform::ALL.map(model::Platform::key).into_iter().chain([app::GOOGLE_SECRET]) { vault().save(name, None)?; }
    fs::remove_dir_all(folder()).map_err(|e| model::Failure::new(format!("Could not delete the history: {e}")))
}

fn boot() -> (App, Task<Message>) {
    let (store, problem) = match store::Store::open(&folder().join("modarr.db")) {
        Ok(store) => (store, None),
        Err(e) => (store::Store::in_memory(), Some(format!("History and notes will not be saved: {e}"))),
    };
    (App::new(store, vault(), problem), Task::batch(FONTS.map(|f| iced::font::load(f).map(|_| Message::Fonts)).into_iter().chain([Task::done(Message::LookForUpdate(false)), iced::system::theme().map(Message::SystemTheme)])))
}

/// Windows looks for system files such as dwmapi.dll beside the .exe first. People run Modarr from
/// Downloads, where any website can leave a file with that name. This has Windows look only in its own folder.
#[cfg(windows)]
mod only_system_dlls {
    const SYSTEM32: u16 = 0x800;
    #[repr(C, align(8))]
    pub struct LoadConfig([u16; 56]);
    /// For the DLLs that load before `main`. Windows reads this table from the .exe itself: its size
    /// comes first, and DependentLoadFlags is at byte 78.
    #[used]
    #[unsafe(no_mangle)]
    pub static _load_config_used: LoadConfig = { let mut table = [0; 56]; table[0] = 112; table[39] = SYSTEM32; LoadConfig(table) };

    #[link(name = "kernel32")]
    unsafe extern "system" { fn SetDefaultDllDirectories(flags: u32) -> i32; }
    /// For the ones that load later, such as the graphics drivers.
    pub fn from_now_on() {
        // SAFETY: a plain Windows call that takes a number and touches no memory of ours.
        unsafe { SetDefaultDllDirectories(SYSTEM32.into()); }
    }
}

fn main() -> iced::Result {
    #[cfg(windows)]
    only_system_dlls::from_now_on();
    let _ = fs::create_dir_all(folder());
    // Two copies would use up each other's Twitch sign-in, so the second one leaves.
    let lock = fs::File::create(folder().join("lock"));
    // After an update, the old copy is just closing.
    let tries = if std::env::args().any(|a| a == update::WAIT) { 100 } else { 1 };
    let is_taken = |file: &fs::File| (0..tries).all(|n| {
        if n > 0 { std::thread::sleep(Duration::from_millis(100)); }
        matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
    });
    let is_running = lock.as_ref().is_ok_and(is_taken);
    #[cfg(windows)]
    if std::env::args().any(|a| a == install::UNINSTALL) {
        install::uninstall(is_running, || { drop(lock); forget() });
        return Ok(());
    }
    if is_running { return Ok(()); }
    update::tidy();
    #[cfg(windows)]
    install::refresh();
    iced::application(boot, App::update, view::view)
        .title("Modarr")
        .theme(|app: &App| app.iced_theme.clone())
        .default_font(view::REGULAR)
        .subscription(App::subscription)
        .window(window::Settings {
            size: app::FULL, min_size: Some((380.0, 420.0).into()),
            icon: window::icon::from_rgba(ICON.to_vec(), 64, 64).ok(), ..window::Settings::default()
        })
        .run()
}
