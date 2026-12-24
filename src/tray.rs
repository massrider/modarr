//! Modarr's icon in the notification area, by the clock. A click opens Modarr, a right-click offers Quit,
//! and go-live news shows as a Windows notification from it. It runs on a thread of its own, with the
//! hidden window that Windows sends the icon's clicks to.
use std::sync::{Mutex, atomic::{AtomicIsize, AtomicU32, Ordering}};
use iced::futures::channel::mpsc::UnboundedSender;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
                NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos,
                GetMessageW, GetSystemMetrics, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
                RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WNDCLASSW,
            },
        },
    },
    core::{PCWSTR, w},
};

/// What was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click { Open, Quit }

/// Found by a second copy, which then asks this one to show itself instead of starting.
const CLASS: PCWSTR = w!("ModarrTray");
/// The icon's clicks.
const CALLBACK: u32 = WM_APP + 1;
/// A second copy asking for the window.
const SHOW: u32 = WM_APP + 2;
/// Enter or space on the icon. The windows crate leaves it out: it is NIN_SELECT | NINF_KEY.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const OPEN: usize = 1;
const QUIT: usize = 2;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ICON: AtomicIsize = AtomicIsize::new(0);
/// Explorer sends this when it starts again, and every icon has to be added anew.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CLICKS: Mutex<Option<UnboundedSender<Click>>> = Mutex::new(None);

/// Puts the icon by the clock and sends its clicks until Modarr closes. Returns at once.
pub fn start(clicks: UnboundedSender<Click>) {
    *CLICKS.lock().unwrap() = Some(clicks);
    std::thread::spawn(|| {
        // SAFETY: plain Windows calls; every text is fixed, and the window lives as long as this thread.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else { return };
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
            // The .exe's own icon, resource 1, at the size Windows uses there.
            let icon = LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR);
            ICON.store(icon.map_or(0, |i| i.0 as isize), Ordering::Relaxed);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(answer), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() });
            // Hidden and never shown. Not a message-only window: those miss Explorer's TaskbarCreated.
            let Ok(window) = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Modarr"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(module.into()), None) else { return };
            WINDOW.store(window.0 as isize, Ordering::Relaxed);
            add();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    });
}

fn data() -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: HWND(WINDOW.load(Ordering::Relaxed) as _), uID: 1, ..Default::default() }
}

fn copy(into: &mut [u16], text: &str) {
    // One short of the end, which stays the closing zero.
    let room = into.len() - 1;
    for (place, unit) in into.iter_mut().zip(text.encode_utf16().take(room)) { *place = unit; }
}

fn add() {
    let mut icon = NOTIFYICONDATAW {
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP, uCallbackMessage: CALLBACK, hIcon: HICON(ICON.load(Ordering::Relaxed) as _), ..data()
    };
    copy(&mut icon.szTip, "Modarr");
    // SAFETY: the data is whole and lives through each call.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &icon);
        // Version 4 tells left, right and keyboard apart.
        icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &icon);
    }
}

/// A Windows notification from the icon. Silent: Modarr plays the sound itself, so that it is heard
/// even when Windows holds notifications back, as it does during games.
pub fn notify(title: &str, text: &str) {
    if WINDOW.load(Ordering::Relaxed) == 0 { return; }
    let mut note = NOTIFYICONDATAW { uFlags: NIF_INFO, dwInfoFlags: NIIF_USER | NIIF_NOSOUND, hBalloonIcon: HICON(ICON.load(Ordering::Relaxed) as _), ..data() };
    copy(&mut note.szInfoTitle, title);
    copy(&mut note.szInfo, text);
    // SAFETY: the data is whole and lives through the call.
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &note) };
}

/// Takes the icon away. Without this it stays by the clock until the pointer passes over it.
pub fn remove() {
    if WINDOW.load(Ordering::Relaxed) == 0 { return; }
    // SAFETY: as above.
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data()) };
}

/// Asks the copy that is running to show its window. False when there is none to ask.
pub fn wake_running() -> bool {
    // SAFETY: fixed text; posting to a window of another process passes no memory.
    unsafe { FindWindowW(CLASS, None).is_ok_and(|window| PostMessageW(Some(window), SHOW, WPARAM(0), LPARAM(0)).is_ok()) }
}

fn send(click: Click) {
    if let Some(clicks) = &*CLICKS.lock().unwrap() { let _ = clicks.unbounded_send(click); }
}

extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        CALLBACK => match (l.0 & 0xffff) as u32 {
            // Windows sends both the mouse-up and NIN_SELECT for one click, Wine only the first. Opening twice does no harm.
            WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => send(Click::Open),
            WM_CONTEXTMENU => menu(window),
            _ => {}
        },
        SHOW => send(Click::Open),
        _ if message != 0 && message == TASKBAR_CREATED.load(Ordering::Relaxed) => add(),
        // SAFETY: what Windows passed, passed back.
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

fn menu(window: HWND) {
    // SAFETY: the menu is made, shown and destroyed here; its texts are fixed.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open Modarr"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit Modarr"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open after a click somewhere else.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, at.x, at.y, Some(0), window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match chosen.0 as usize { OPEN => send(Click::Open), QUIT => send(Click::Quit), _ => {} }
    }
}
