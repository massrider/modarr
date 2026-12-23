//! Windows' own boxes for picking a file to open or a place to save one.
use crate::model::{Failure, Outcome};

/// The window the box belongs to, so that it stays in front of it, also when Modarr stays on top.
pub type Owner = Option<isize>;

pub fn owner(window: &dyn iced::window::Window) -> Owner {
    use iced::window::raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() { RawWindowHandle::Win32(h) => Some(h.hwnd.get()), _ => None }
}

/// The bytes of a theme file, or nothing when the box was closed. Files that are too big are not read.
pub async fn open(owner: Owner) -> Outcome<Option<Vec<u8>>> {
    let path = blocking(move || windows::pick(owner, None)).await?;
    let Some(path) = path else { return Ok(None) };
    let size = std::fs::metadata(&path).map_err(read_failed)?.len();
    if size > crate::theme::LARGEST_FILE as u64 { return Err(Failure::new("That file is too big to be a theme.")); }
    std::fs::read(&path).map(Some).map_err(read_failed)
}

/// False when the box was closed.
pub async fn save(owner: Owner, name: String, contents: String) -> Outcome<bool> {
    let path = blocking(move || windows::pick(owner, Some(&name))).await?;
    let Some(path) = path else { return Ok(false) };
    std::fs::write(&path, contents).map(|()| true).map_err(|e| Failure::new(format!("Could not save the theme: {e}")))
}

fn read_failed(e: std::io::Error) -> Failure { Failure::new(format!("Could not read that file: {e}")) }

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Outcome<T> + Send + 'static) -> Outcome<T> {
    tokio::task::spawn_blocking(work).await.map_err(|_| Failure::new("The file box closed unexpectedly."))?
}

#[cfg(windows)]
mod windows {
    use super::Owner;
    use crate::model::{Failure, Outcome};
    use std::{ffi::c_void, path::PathBuf};
    use windows::{
        Win32::{
            Foundation::{ERROR_CANCELLED, HWND},
            System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            UI::Shell::{Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, SIGDN_FILESYSPATH},
        },
        core::{HRESULT, HSTRING, Interface, w},
    };

    /// Opens a file when `save_as` is none, and saves under that name otherwise.
    pub fn pick(owner: Owner, save_as: Option<&str>) -> Outcome<Option<PathBuf>> {
        let failed = |e: windows::core::Error| Failure::new(format!("Windows did not show the file box: {e}"));
        // SAFETY: COM is started on this thread for this call only, and what Windows hands back is copied before it is freed.
        unsafe {
            let ours = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let result = (|| {
                let dialog: IFileDialog = match save_as {
                    None => CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?.cast()?,
                    Some(name) => {
                        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
                        dialog.SetFileName(&HSTRING::from(format!("{name}.json")))?;
                        dialog.cast()?
                    }
                };
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Modarr theme"), pszSpec: w!("*.json") }, COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") }])?;
                dialog.SetDefaultExtension(w!("json"))?;
                dialog.SetTitle(if save_as.is_some() { w!("Save the theme") } else { w!("Import a theme") })?;
                if let Err(e) = dialog.Show(owner.map(|h| HWND(h as *mut c_void))) {
                    return if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) { Ok(None) } else { Err(e) };
                }
                let found = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = PathBuf::from(HSTRING::from_wide(found.as_wide()).to_os_string());
                CoTaskMemFree(Some(found.as_ptr().cast::<c_void>()));
                Ok(Some(path))
            })();
            if ours { CoUninitialize(); }
            result.map_err(failed)
        }
    }
}

#[cfg(not(windows))]
mod windows {
    use super::Owner;
    use crate::model::{Failure, Outcome};
    pub fn pick(_: Owner, _: Option<&str>) -> Outcome<Option<std::path::PathBuf>> { Err(Failure::new("Themes are imported and saved on Windows.")) }
}
