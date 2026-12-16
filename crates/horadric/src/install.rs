//! `horadric install`: makes Horadric an app like any other.
//!
//! Copies both binaries to `%LOCALAPPDATA%\Programs\Horadric`, where per user
//! apps live, then from there: puts the folder on the user's `PATH` so
//! `horadric` works in any new terminal, adds a Start menu shortcut so Windows
//! search finds it, points Explorer's "Open in Horadric" and Start with
//! Windows at the installed copy, and installs the Claude Code hooks. No
//! admin rights anywhere. `horadric uninstall` takes all of it back out, and
//! leaves the saved sessions in `%APPDATA%\Horadric`.

use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{w, Interface, HSTRING};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_EXPAND_SZ, RRF_NOEXPAND,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use horadric_core::release;
use horadric_ui::explorer;

pub const BINARIES: [&str; 2] = ["horadric.exe", "horadricw.exe"];

/// Copies Parakeet's runtime ([`release::EXTRAS`]) from `from` into
/// `dir`, each one that is there and matches its pinned hash, and says
/// what it did for the log. Never an error: without the DLLs dictation
/// stays on Whisper, which is no reason to stop an install. One already
/// in place with the right hash is left alone, and one replaced is moved
/// aside first under [`old_name`] and added to `moved`, as `reload` does
/// with the binaries, so a rollback puts it back and a DLL held loaded
/// (which can be renamed but not overwritten) does not stop it.
pub fn place_runtime(from: &Path, dir: &Path, moved: &mut Vec<&'static str>) -> Vec<String> {
    place(from, dir, &release::EXTRAS, moved)
}

fn place(
    from: &Path,
    dir: &Path,
    extras: &[release::Extra],
    moved: &mut Vec<&'static str>,
) -> Vec<String> {
    let mut said = Vec::new();
    for &extra in extras {
        let name = extra.name;
        let src = from.join(name);
        let dst = dir.join(name);
        let Ok(bytes) = fs::read(&src) else {
            if !dst.is_file() {
                said.push(format!(
                    "{name} is not beside the build, so dictation stays on Whisper \
                     (tools\\onnxruntime\\fetch.ps1 -To {} puts it there)",
                    from.display()
                ));
            }
            continue;
        };
        if !hash_is(&bytes, extra.sha256) {
            said.push(format!(
                "{name} beside the build is not the pinned one, left out"
            ));
            continue;
        }
        if fs::read(&dst).is_ok_and(|b| hash_is(&b, extra.sha256)) {
            continue;
        }
        let old = dir.join(old_name(name));
        let aside = dst.exists();
        if aside {
            let _ = fs::remove_file(&old);
            if let Err(e) = fs::rename(&dst, &old) {
                said.push(format!(
                    "{name} not replaced, moving the old one aside: {e}"
                ));
                continue;
            }
        }
        match fs::copy(&src, &dst) {
            Ok(_) => {
                if aside {
                    moved.push(name);
                }
                said.push(format!("{name} put in place"));
            }
            Err(e) => {
                // The old one serves better than none.
                if aside {
                    let _ = fs::remove_file(&dst);
                    let _ = fs::rename(&old, &dst);
                }
                said.push(format!("{name} not copied: {e}"));
            }
        }
    }
    said
}

fn hash_is(bytes: &[u8], sha256: &str) -> bool {
    horadric_ui::update::sha256(bytes).is_ok_and(|h| release::hex(&h) == sha256)
}

/// `horadric.exe` becomes `horadric.old.exe`, `DirectML.dll`
/// `DirectML.old.dll`: the extension stays, so nothing takes the old one
/// for another kind of file.
pub fn old_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}.old.{ext}"),
        _ => format!("{name}.old"),
    }
}

/// Where the installed copy lives.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("Horadric"))
}

fn shortcut() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        PathBuf::from(d)
            .join(r"Microsoft\Windows\Start Menu\Programs")
            .join("Horadric.lnk")
    })
}

pub fn install(running: bool) -> Result<PathBuf, String> {
    // A running Horadric holds its executable open, so the copy would fail
    // half way.
    if running {
        return Err(
            "Horadric is running. Quit it from the tray icon first, then install again.".into(),
        );
    }
    let dir = dir().ok_or("cannot find %LOCALAPPDATA%")?;
    let from = std::env::current_exe().map_err(|e| e.to_string())?;
    let from = from.parent().ok_or("cannot find this binary's folder")?;
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !same_dir(from, &dir) {
        for name in BINARIES {
            let src = from.join(name);
            if !src.is_file() {
                return Err(format!("{} not found (build it first)", src.display()));
            }
            fs::copy(&src, dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
        for line in place_runtime(from, &dir, &mut Vec::new()) {
            println!("{line}");
        }
    }
    let horadricw = dir.join("horadricw.exe");

    set_user_path(|path| path_with(path, &dir.to_string_lossy()))?;
    let link = shortcut().ok_or("cannot find %APPDATA%")?;
    make_shortcut(&link, &horadricw)?;
    explorer::install(&horadricw)?;
    horadric_ui::autostart::enable_at(&horadricw);
    Ok(dir)
}

pub fn uninstall(running: bool) -> Result<(), String> {
    if running {
        return Err(
            "Horadric is running. Quit it from the tray icon first, then uninstall again.".into(),
        );
    }
    let dir = dir().ok_or("cannot find %LOCALAPPDATA%")?;
    set_user_path(|path| path_without(path, &dir.to_string_lossy()))?;
    if let Some(link) = shortcut() {
        let _ = fs::remove_file(link);
    }
    explorer::uninstall()?;
    horadric_ui::autostart::disable();
    // Running from the installed copy, it can not delete itself. The rest of
    // the folder goes, and the caller says what is left.
    let runtime = release::EXTRAS.map(|e| e.name);
    for name in BINARIES.iter().chain(&runtime) {
        let _ = fs::remove_file(dir.join(name));
        let _ = fs::remove_file(dir.join(old_name(name)));
    }
    let _ = fs::remove_dir(&dir);
    Ok(())
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// `PATH` with `dir` appended, or None when it is already there.
pub fn path_with(path: &str, dir: &str) -> Option<String> {
    if split(path).any(|p| same_entry(p, dir)) {
        return None;
    }
    let mut out = path.trim_end_matches(';').to_string();
    if !out.is_empty() {
        out.push(';');
    }
    out.push_str(dir);
    Some(out)
}

/// `PATH` without `dir`, or None when it was not there.
pub fn path_without(path: &str, dir: &str) -> Option<String> {
    if !split(path).any(|p| same_entry(p, dir)) {
        return None;
    }
    Some(
        split(path)
            .filter(|p| !same_entry(p, dir))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

fn split(path: &str) -> impl Iterator<Item = &str> {
    path.split(';').filter(|p| !p.trim().is_empty())
}

fn same_entry(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// Rewrites the user's own `PATH`, the one under `HKEY_CURRENT_USER`, and
/// tells running programs so Explorer hands the new one to new terminals.
fn set_user_path(change: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let current = read_user_path();
    let Some(new) = change(&current) else {
        return Ok(());
    };
    let data: Vec<u16> = new.encode_utf16().chain([0]).collect();
    unsafe {
        let e = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            w!("Path"),
            REG_EXPAND_SZ.0,
            Some(data.as_ptr() as *const _),
            (data.len() * 2) as u32,
        );
        if e != ERROR_SUCCESS {
            return Err(format!("could not update PATH: error {}", e.0));
        }
        let env = w!("Environment");
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(env.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            3000,
            None,
        );
    }
    Ok(())
}

/// The user `PATH` as stored, with `%VARIABLES%` left unexpanded so writing
/// it back does not freeze them.
fn read_user_path() -> String {
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            w!("Path"),
            flags,
            None,
            None,
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return String::new();
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        let mut size = (buf.len() * 2) as u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            w!("Path"),
            flags,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }
}

fn make_shortcut(link: &Path, target: &Path) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        shell
            .SetPath(&HSTRING::from(target.as_os_str()))
            .map_err(|e| e.to_string())?;
        let _ = shell.SetDescription(w!("Every coding agent session as a tile on your desktop"));
        let _ = shell.SetIconLocation(&HSTRING::from(target.as_os_str()), 0);
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let _ = shell.SetWorkingDirectory(&HSTRING::from(home));
        }
        let file: IPersistFile = shell.cast().map_err(|e| e.to_string())?;
        if let Some(parent) = link.parent() {
            let _ = fs::create_dir_all(parent);
        }
        file.Save(&HSTRING::from(link.as_os_str()), true)
            .map_err(|e| format!("Start menu shortcut: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_once_and_keeps_the_rest() {
        let dir = r"C:\Users\me\AppData\Local\Programs\Horadric";
        assert_eq!(
            path_with(r"C:\bin;%USERPROFILE%\tools;", dir).unwrap(),
            format!(r"C:\bin;%USERPROFILE%\tools;{dir}")
        );
        assert_eq!(path_with("", dir).unwrap(), dir);
        let with_it = format!(r"C:\bin;{}\", dir.to_uppercase());
        assert_eq!(path_with(&with_it, dir), None);
    }

    #[test]
    fn the_old_file_keeps_its_extension() {
        assert_eq!(old_name("horadric.exe"), "horadric.old.exe");
        assert_eq!(old_name("horadricw.exe"), "horadricw.old.exe");
        assert_eq!(old_name("DirectML.dll"), "DirectML.old.dll");
        assert_eq!(old_name("horadric"), "horadric.old");
    }

    #[test]
    fn the_runtime_goes_in_only_when_it_is_the_pinned_one() {
        let root = std::env::temp_dir().join(format!("horadric-runtime-{}", std::process::id()));
        let (from, dir) = (root.join("build"), root.join("installed"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let mut moved = Vec::new();

        // Missing beside the build: said, and nothing else happens.
        let said = place_runtime(&from, &dir, &mut moved);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(moved.is_empty());

        // Not the pinned bytes: left out, the installed one kept.
        fs::write(from.join("DirectML.dll"), b"evil").unwrap();
        fs::write(dir.join("DirectML.dll"), b"old").unwrap();
        let said = place_runtime(&from, &dir, &mut moved);
        assert!(said[0].contains("not the pinned"), "{said:?}");
        assert!(moved.is_empty());
        assert_eq!(fs::read(dir.join("DirectML.dll")).unwrap(), b"old");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_runtime_moves_the_old_aside_and_a_same_one_stays() {
        let root =
            std::env::temp_dir().join(format!("horadric-runtime-new-{}", std::process::id()));
        let (from, dir) = (root.join("build"), root.join("installed"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let pin = |bytes: &[u8]| -> &'static str {
            Box::leak(release::hex(&horadric_ui::update::sha256(bytes).unwrap()).into_boxed_str())
        };
        let extras = [
            release::Extra {
                name: "a.dll",
                sha256: pin(b"new a"),
            },
            release::Extra {
                name: "b.dll",
                sha256: pin(b"b"),
            },
        ];
        fs::write(from.join("a.dll"), b"new a").unwrap();
        fs::write(dir.join("a.dll"), b"old a").unwrap();
        fs::write(from.join("b.dll"), b"b").unwrap();
        fs::write(dir.join("b.dll"), b"b").unwrap();

        let mut moved = Vec::new();
        place(&from, &dir, &extras, &mut moved);
        assert_eq!(moved, ["a.dll"], "only the changed one moves");
        assert_eq!(fs::read(dir.join("a.dll")).unwrap(), b"new a");
        assert_eq!(fs::read(dir.join("a.old.dll")).unwrap(), b"old a");
        assert!(!dir.join("b.old.dll").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn removes_only_its_own_entry() {
        let dir = r"C:\Horadric";
        assert_eq!(
            path_without(r"C:\a;c:\horadric\;C:\b", dir).unwrap(),
            r"C:\a;C:\b"
        );
        assert_eq!(path_without(r"C:\a", dir), None);
    }
}
