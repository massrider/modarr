//! Modarr: one window for Twitch and YouTube chat, with the tools to moderate both.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod auth;
mod emotes;
mod files;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod tray;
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
    // Cancelled with Twitch and Google first, as Sign out does: a copy that someone took would go on working.
    // Each app needs its client ID for that. If the PC is offline they are still deleted here.
    let secrets = vault();
    let store = store::Store::open(&folder().join("modarr.db")).ok();
    let id = |key: &str| store.as_ref().and_then(|s| s.get(key)).unwrap_or_default();
    let (twitch, youtube) = (app::twitch_app(&id("twitchClientId"), &secrets), app::google(&id("googleClientId"), &secrets));
    // The history file is deleted below, so it must be closed by then.
    drop(store);
    if let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
        let _ = runtime.block_on(async { tokio::join!(twitch.sign_out(), youtube.sign_out()) });
    }
    for name in model::Platform::ALL.map(model::Platform::key).into_iter().chain([app::GOOGLE_SECRET, app::TWITCH_SECRET]) { vault().save(name, None)?; }
    fs::remove_dir_all(folder()).map_err(|e| model::Failure::new(format!("Could not delete the history: {e}")))
}

/// Whether this copy may run. Two copies would use up each other's Twitch sign-in, so only one may.
enum Claim {
    /// Held until Modarr closes.
    Mine(#[allow(dead_code)] fs::File),
    Taken,
    /// No lock could be made anywhere, so there is no telling.
    Unknown,
}
/// Locks the first of `places` where a lock can be made. `tries` gives a copy that is closing time to go.
fn claim(places: &[PathBuf], tries: u32) -> Claim {
    for place in places {
        let Ok(file) = fs::File::create(place) else { continue };
        for n in 0..tries {
            if n > 0 { std::thread::sleep(Duration::from_millis(100)); }
            match file.try_lock() {
                Ok(()) => return Claim::Mine(file),
                Err(fs::TryLockError::WouldBlock) if n + 1 == tries => return Claim::Taken,
                Err(fs::TryLockError::WouldBlock) => {}
                Err(fs::TryLockError::Error(_)) => break,
            }
        }
    }
    Claim::Unknown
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
    // After an update, the old copy is just closing.
    let tries = if std::env::args().any(|a| a == update::WAIT) { 100 } else { 1 };
    let lock = claim(&[folder().join("lock"), std::env::temp_dir().join("Modarr.lock")], tries);
    #[cfg(windows)]
    if std::env::args().any(|a| a == install::UNINSTALL) {
        install::uninstall(matches!(lock, Claim::Taken), || { drop(lock); forget() });
        return Ok(());
    }
    match lock {
        Claim::Mine(_) => {}
        // Opened again from the Start menu while it sits in the tray: the copy that runs shows itself.
        Claim::Taken => {
            #[cfg(windows)]
            tray::wake_running();
            return Ok(());
        }
        Claim::Unknown => {
            #[cfg(windows)]
            install::tell("Modarr could not make sure that it is open only once, so it did not start. Two copies would sign each other out of Twitch. Windows did not let it write to its own folder or to the folder for temporary files.");
            return Ok(());
        }
    }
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
            icon: window::icon::from_rgba(ICON.to_vec(), 64, 64).ok(),
            // Closing waits for a sign-in renewal under way. See `App::leave`.
            exit_on_close_request: false,
            // Started by Windows at sign-in: straight to the tray.
            visible: !std::env::args().any(|a| a == app::MINIMIZED),
            ..window::Settings::default()
        })
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_copy_runs_and_a_folder_that_cannot_be_written_is_no_way_round_it() {
        let dir = std::env::temp_dir().join(format!("modarr-lock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (here, nowhere) = (dir.join("lock"), dir.join("no/such/folder/lock"));
        let first = claim(std::slice::from_ref(&here), 1);
        assert!(matches!(first, Claim::Mine(_)));
        assert!(matches!(claim(std::slice::from_ref(&here), 2), Claim::Taken));
        assert!(matches!(claim(&[nowhere.clone(), here.clone()], 1), Claim::Taken), "the second place is checked as well");
        assert!(matches!(claim(&[nowhere.clone(), dir.join("other")], 1), Claim::Mine(_)));
        assert!(matches!(claim(&[nowhere], 1), Claim::Unknown));
        drop(first);
        assert!(matches!(claim(&[here], 1), Claim::Mine(_)), "free once the first copy has closed");
        fs::remove_dir_all(dir).unwrap();
    }
}
