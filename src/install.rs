//! Making Modarr a normal Windows app: its own folder, the Start menu (which is what Windows Search
//! looks through) and the list of installed apps. For this person only, so it needs no administrator.
use crate::app::MINIMIZED;
use crate::model::{Failure, Outcome};
use crate::update::{VERSION, WAIT};
use std::{ffi::c_void, fs, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command};
use windows::{
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile},
            Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW},
        },
        Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT},
        UI::{
            Shell::{FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_System, IShellLinkW, KF_FLAG_CREATE, SHGetKnownFolderPath, ShellLink},
            WindowsAndMessaging::{IDCANCEL, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNOCANCEL, MESSAGEBOX_STYLE, MessageBoxW},
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, w},
};

/// What Windows starts Modarr with when someone uninstalls it.
pub const UNINSTALL: &str = "--uninstall";
const LISTED_AS: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Modarr");
/// What Windows starts when this person signs in.
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

const NO_WINDOW: u32 = 0x0800_0000;

fn failed(e: impl std::fmt::Display) -> Failure { Failure::new(format!("Windows did not allow it: {e}")) }

fn known(folder: &GUID) -> Outcome<PathBuf> {
    // SAFETY: Windows gives back text that ends in a zero, which is copied before it is freed.
    unsafe {
        let found = SHGetKnownFolderPath(folder, KF_FLAG_CREATE, None).map_err(failed)?;
        let path = PathBuf::from(HSTRING::from_wide(found.as_wide()).to_os_string());
        CoTaskMemFree(Some(found.as_ptr().cast::<c_void>()));
        Ok(path)
    }
}
/// Where Windows has apps go that belong to one person.
fn home() -> Outcome<PathBuf> { Ok(known(&FOLDERID_LocalAppData)?.join(r"Programs\Modarr")) }
fn shortcut() -> Outcome<PathBuf> { Ok(known(&FOLDERID_Programs)?.join("Modarr.lnk")) }

/// Whether this copy is the installed one.
pub fn is_installed() -> bool {
    let same = || Some(fs::canonicalize(std::env::current_exe().ok()?).ok()? == fs::canonicalize(home().ok()?.join("Modarr.exe")).ok()?);
    same().unwrap_or(false)
}

/// Copies this program to its own folder, tells Windows about it and starts it there. The caller then closes this copy.
pub fn install_and_start() -> Outcome<()> {
    let exe = install(&std::env::current_exe().map_err(failed)?)?;
    Command::new(exe).arg(WAIT).spawn().map(drop).map_err(failed)
}

fn install(from: &Path) -> Outcome<PathBuf> {
    let home = home()?;
    let (exe, new) = (home.join("Modarr.exe"), home.join("Modarr.new"));
    fs::create_dir_all(&home).map_err(failed)?;
    fs::write(&new, fs::read(from).map_err(failed)?).map_err(failed)?;
    fs::rename(&new, &exe).map_err(failed)?;
    add_shortcut(&exe, &shortcut()?).map_err(failed)?;
    list(&exe).map_err(failed)?;
    Ok(exe)
}

fn add_shortcut(exe: &Path, at: &Path) -> windows::core::Result<()> {
    // SAFETY: plain COM calls, on a thread that is set up for them and released again.
    unsafe {
        let ours = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let done = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe))?;
            link.SetDescription(w!("Moderate Twitch and YouTube live chat"))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
        })();
        if ours { CoUninitialize(); }
        done
    }
}

fn put_text(key: PCWSTR, name: PCWSTR, value: &str) -> windows::core::Result<()> {
    let data: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    // SAFETY: the length is that of the data, and Windows copies it.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(data.as_ptr().cast()), data.len() as u32) }.ok()
}

pub fn starts_with_windows() -> bool {
    // SAFETY: only asks whether the value is there; nothing is read into memory.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Modarr"), RRF_RT_REG_SZ, None, None, None) }.is_ok()
}
pub fn start_with_windows(on: bool) -> Outcome<()> {
    if on { return put_text(RUN, w!("Modarr"), &format!("\"{}\" {MINIMIZED}", std::env::current_exe().map_err(failed)?.display())).map_err(failed); }
    // SAFETY: a plain call with fixed text.
    let gone = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Modarr")) };
    if gone != ERROR_FILE_NOT_FOUND { gone.ok().map_err(failed)?; }
    Ok(())
}

/// Windows' own notification sound, as the person has set it. Returns at once.
pub fn chime() {
    // SAFETY: fixed text; ASYNC makes Windows copy what it needs.
    let _ = unsafe { PlaySoundW(w!("Notification.Default"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
}

/// Puts Modarr in Settings > Apps. Done at every start as well, because an update changes the version.
fn list(exe: &Path) -> windows::core::Result<()> {
    let put = |name: PCWSTR, kind: REG_VALUE_TYPE, data: &[u8]| {
        // SAFETY: the length is that of the data, and Windows copies it.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, LISTED_AS, name, kind.0, Some(data.as_ptr().cast()), data.len() as u32) }.ok()
    };
    let text = |name, value: &str| put(name, REG_SZ, &value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let number = |name, value: u32| put(name, REG_DWORD, &value.to_le_bytes());
    let path = exe.display().to_string();
    text(w!("DisplayName"), "Modarr")?;
    text(w!("DisplayVersion"), VERSION)?;
    text(w!("DisplayIcon"), &path)?;
    text(w!("Publisher"), "massrider")?;
    text(w!("URLInfoAbout"), "https://github.com/massrider/modarr")?;
    text(w!("UninstallString"), &format!("\"{path}\" {UNINSTALL}"))?;
    number(w!("EstimatedSize"), fs::metadata(exe).map_or(0, |m| (m.len() / 1024) as u32))?;
    number(w!("NoModify"), 1)?;
    number(w!("NoRepair"), 1)
}
pub fn refresh() {
    if is_installed() && let Ok(exe) = std::env::current_exe() { let _ = list(&exe); }
    // Installing moves the .exe, so what starts with Windows follows it.
    if starts_with_windows() { let _ = start_with_windows(true); }
}

/// A message on its own, for when Modarr cannot start.
pub fn tell(words: &str) {
    // SAFETY: both texts outlive the call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), w!("Modarr"), MB_ICONINFORMATION) };
}

fn ask(words: &str, style: MESSAGEBOX_STYLE) -> windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT {
    // SAFETY: both texts outlive the call.
    unsafe { MessageBoxW(None, &HSTRING::from(words), w!("Uninstall Modarr"), style) }
}

/// Asks what may go, then removes it. `forget` deletes the history, the settings and the sign-ins.
pub fn uninstall(is_running: bool, forget: impl FnOnce() -> Outcome<()>) {
    if !is_installed() { return; }
    if is_running { ask("Modarr is still open. Quit it (right-click its icon by the clock, then Quit Modarr), then uninstall it again.", MB_ICONINFORMATION); return; }
    let answer = ask("Also delete your chat history, notes, settings and sign-ins from this PC?\n\nYes: delete everything\nNo: remove only the app, and keep them for next time\nCancel: keep Modarr",
        MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2);
    if answer == IDCANCEL { return; }
    let done = if answer == IDYES { forget() } else { Ok(()) }.and_then(|()| remove());
    if let Err(e) = done { ask(&format!("Modarr was not removed completely. {}", e.message), MB_ICONINFORMATION); }
}

fn remove() -> Outcome<()> {
    if let Err(e) = fs::remove_file(shortcut()?) && e.kind() != std::io::ErrorKind::NotFound { return Err(failed(e)); }
    // SAFETY: a plain call with fixed text.
    let gone = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, LISTED_AS) };
    if gone != ERROR_FILE_NOT_FOUND { gone.ok().map_err(failed)?; }
    start_with_windows(false)?;
    // A program cannot delete itself while it runs, so Windows does it a moment later. The command holds
    // no paths, so nothing in someone's user name can change what it does, and it removes only our files.
    // It works from the folder above, since a folder that is in use cannot be removed.
    let above = home()?.parent().expect("it is inside Programs").to_owned();
    Command::new(known(&FOLDERID_System)?.join("cmd.exe")).current_dir(above).creation_flags(NO_WINDOW)
        .raw_arg(r#"/D /C "%SystemRoot%\System32\ping.exe -n 4 127.0.0.1 >nul & del Modarr\Modarr.exe Modarr\Modarr.old Modarr\Modarr.new & rmdir Modarr""#)
        .spawn().map(drop).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::Win32::System::{Com::STGM_READ, Registry::{RRF_RT_REG_SZ, RegGetValueW}};

    fn listed(name: PCWSTR) -> Option<String> {
        let (mut text, mut size) = ([0u16; 500], 1000);
        let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, LISTED_AS, name, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)) };
        found.is_ok().then(|| String::from_utf16_lossy(&text[..size as usize / 2 - 1]))
    }
    fn target(link: &Path) -> PathBuf {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            shell.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(link), STGM_READ).unwrap();
            let mut path = [0; 500];
            shell.GetPath(&mut path, std::ptr::null_mut(), 0).unwrap();
            String::from_utf16_lossy(&path).trim_end_matches('\0').into()
        }
    }

    /// Changes the Windows it runs on, so it is only for a throwaway one. See check.sh wintest.
    #[test]
    #[ignore = "installs for real"]
    fn installs_and_leaves_nothing_behind() {
        let from = std::env::temp_dir().join("downloaded.exe");
        fs::write(&from, "the app").unwrap();
        assert!(!is_installed());
        for _ in 0..2 { install(&from).unwrap(); }
        let (home, link) = (home().unwrap(), shortcut().unwrap());
        let exe = home.join("Modarr.exe");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "the app");
        assert_eq!(target(&link), exe);
        assert!(link.ends_with(r"Start Menu\Programs\Modarr.lnk"), "{link:?}");
        assert_eq!((listed(w!("DisplayName")).unwrap().as_str(), listed(w!("DisplayVersion")).unwrap().as_str()), ("Modarr", VERSION));
        assert_eq!(listed(w!("UninstallString")).unwrap(), format!("\"{}\" --uninstall", exe.display()));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1);

        fs::write(home.join("Modarr.old"), "left by an update").unwrap();
        remove().unwrap();
        assert!(!link.exists() && listed(w!("DisplayName")).is_none());
        for _ in 0..100 { if !home.exists() { break; } std::thread::sleep(Duration::from_millis(100)); }
        assert!(!home.exists(), "{:?}", fs::read_dir(&home).map(|d| d.flatten().map(|f| f.file_name()).collect::<Vec<_>>()));
        assert!(home.parent().unwrap().exists() && from.exists(), "it must not touch anything else");
        remove().unwrap();
    }

    #[test]
    #[ignore = "installs for real"]
    fn uninstalling_keeps_files_that_are_not_ours() {
        let home = home().unwrap();
        let from = std::env::temp_dir().join("downloaded2.exe");
        fs::write(&from, "the app").unwrap();
        install(&from).unwrap();
        fs::write(home.join("mine.txt"), "keep").unwrap();
        remove().unwrap();
        std::thread::sleep(Duration::from_secs(6));
        assert!(!home.join("Modarr.exe").exists() && home.join("mine.txt").exists());
        fs::remove_dir_all(home).unwrap();
    }
}
