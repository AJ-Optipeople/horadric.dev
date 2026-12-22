//! The Windows folder picker.

use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

/// Asks for a folder, starting in `start`. None when cancelled. Runs a modal
/// loop, so the caller must not hold anything the message handlers need.
pub fn pick_folder(owner: HWND, start: Option<&Path>) -> Option<PathBuf> {
    pick_folder_for(owner, start, "Start a Horadric session in", "Start session")
}

/// [`pick_folder`] with its own title and button, for a folder picked for
/// something other than starting a session.
pub fn pick_folder_for(
    owner: HWND,
    start: Option<&Path>,
    title: &str,
    button: &str,
) -> Option<PathBuf> {
    if let Some(picked) = crate::acting::folder(title) {
        return picked;
    }
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
        let _ = dialog.SetOkButtonLabel(&HSTRING::from(button));
        if let Some(dir) = start.filter(|d| crate::folders::can_start(d).is_ok()) {
            let item: windows::core::Result<IShellItem> =
                SHCreateItemFromParsingName(&HSTRING::from(dir.as_os_str()), None);
            if let Ok(item) = item {
                let _ = dialog.SetFolder(&item);
            }
        }
        // An owner that is not visible is fine: it only makes the dialog
        // modal to it. Cancelling is reported as an error.
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}
