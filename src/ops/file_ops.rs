use std::path::Path;
use std::process::Command;

/// Open a path in Windows Explorer.
/// - For directories: opens the folder.
/// - For files: opens the containing folder with the file selected.
pub fn open_in_explorer(path: &Path, is_dir: bool) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        if is_dir {
            Command::new("explorer.exe").arg(path).spawn()?;
        } else {
            // `/select,<path>` as one argument — explorer.exe parses the comma itself.
            let arg = format!("/select,{}", path.display());
            Command::new("explorer.exe").arg(arg).spawn()?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, is_dir);
        Ok(())
    }
}

/// Move a path to the OS trash/recycle bin.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

pub fn elevated() -> bool {
    #[cfg(windows)]
    unsafe {
        windows::Win32::UI::Shell::IsUserAnAdmin().as_bool()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Only invoked by the explicit restart button. UAC cancellation keeps this
/// process and any current view intact.
#[cfg(windows)]
pub fn restart_admin() -> Result<(), String> {
    use windows::{
        core::{w, HSTRING, PCWSTR},
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let exe = HSTRING::from(
        std::env::current_exe()
            .map_err(|e| e.to_string())?
            .as_os_str(),
    );
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &exe,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}
