//! Native destinations for the Focus dial.

use std::path::PathBuf;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Place {
    Home,
    Desktop,
    Downloads,
    Documents,
    Music,
    Pictures,
    Videos,
}

#[cfg(windows)]
pub fn known(place: Place) -> Result<PathBuf, String> {
    native::known(place).map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn pick() -> Result<Option<PathBuf>, String> {
    native::pick().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn known(_: Place) -> Result<PathBuf, String> {
    Err("Known folders require Windows".into())
}

#[cfg(not(windows))]
pub fn pick() -> Result<Option<PathBuf>, String> {
    Err("The folder picker requires Windows".into())
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::{
        core::{Result, PWSTR},
        Win32::{
            Foundation::{ERROR_CANCELLED, E_POINTER, HANDLE},
            System::{Com::*, Threading::GetCurrentThreadId},
            UI::{
                Shell::*,
                WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO},
            },
        },
    };

    /// Caller transfers ownership of a NUL-terminated Shell task allocation.
    unsafe fn take_path(text: PWSTR) -> Result<PathBuf> {
        if text.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: copy the full Windows path before freeing it, including
        // any unpaired UTF-16 surrogates in the file system name.
        let path = OsString::from_wide(unsafe { text.as_wide() });
        unsafe { CoTaskMemFree(Some(text.0.cast())) };
        Ok(path.into())
    }

    pub(super) fn known(place: Place) -> Result<PathBuf> {
        let id = match place {
            Place::Home => FOLDERID_Profile,
            Place::Desktop => FOLDERID_Desktop,
            Place::Downloads => FOLDERID_Downloads,
            Place::Documents => FOLDERID_Documents,
            Place::Music => FOLDERID_Music,
            Place::Pictures => FOLDERID_Pictures,
            Place::Videos => FOLDERID_Videos,
        };
        // SAFETY: the GUID is valid for this call. A null token uses the
        // current user's actual folder, including any Shell redirection.
        unsafe {
            take_path(SHGetKnownFolderPath(
                &id,
                KF_FLAG_DEFAULT,
                HANDLE::default(),
            )?)
        }
    }

    pub(super) fn pick() -> Result<Option<PathBuf>> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: balance both S_OK and S_FALSE on this same thread.
                unsafe { CoUninitialize() };
            }
        }
        // SAFETY: this synchronous UI call stays on one STA thread. Only
        // successful initializations install a guard, and all COM objects
        // drop before it, including on errors and cancellation.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let _apartment = Apartment;
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_DONTADDTORECENT,
            )?;
            let mut ui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(GetCurrentThreadId(), &mut ui)?;
            match dialog.Show(ui.hwndActive) {
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
                Err(e) => Err(e),
                Ok(()) => {
                    take_path(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?).map(Some)
                }
            }
        }
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn profile_is_an_absolute_folder() {
        let path = known(Place::Home).expect("resolve the current user profile");
        assert!(path.is_absolute() && path.is_dir());
    }
}
