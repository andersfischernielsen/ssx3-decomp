//! The launcher's icon (`icon/icon.svg`, rendered by `icon/render.py`) wherever the system does
//! not take it from the package: the macOS app carries `AppIcon.icns` and shows it everywhere.
//!
//! - Windows: the executable carries `icon.ico` (`build.rs`), which Explorer shows; the window is
//!   given the same icon, since Rune's window class names none.
//! - Linux: a window's icon comes from the desktop entry whose name matches its app id, so the
//!   launcher installs one for itself, with `icon.png`, under the user's data folder.

use std::path::Path;

/// The app id windows report (Wayland `app_id`, X11 `WM_CLASS`), and the desktop entry's name.
pub const APP_ID: &str = "ssx3-launcher";

/// Gives a newly made window the executable's icon (Windows only).
pub fn on_window(window: &rune::WindowHandle) {
    #[cfg(windows)]
    let _ = window.with_raw_handle(|handle| {
        if let rune::raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
            win32::set_icon(w.hwnd.get());
        }
    });
    #[cfg(not(windows))]
    let _ = window;
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    const IMAGE_ICON: u32 = 1;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CXSMICON: i32 = 49;
    /// The icon's resource id in `build.rs`'s resource script.
    const RESOURCE: usize = 1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn LoadImageW(
            instance: *mut c_void,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn SendMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
    }

    pub fn set_icon(window: isize) {
        for (slot, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            // SAFETY: plain Win32 calls on this process's module and a live window; the resource
            // id is passed the MAKEINTRESOURCE way, and a missing icon is a null handle.
            unsafe {
                let size = GetSystemMetrics(metric);
                let module = GetModuleHandleW(std::ptr::null());
                let icon = LoadImageW(module, RESOURCE as *const u16, IMAGE_ICON, size, size, 0);
                if !icon.is_null() {
                    SendMessageW(window, WM_SETICON, slot, icon as isize);
                }
            }
        }
    }
}

/// Installs the desktop entry and icon that give the launcher's window its icon (Linux only).
/// Best effort: without them the window shows the desktop's generic icon.
pub fn install_desktop_entry() {
    #[cfg(target_os = "linux")]
    if let (Some(data), Ok(exe)) = (dirs::data_dir(), std::env::current_exe()) {
        let files = [
            (
                data.join("applications").join(format!("{APP_ID}.desktop")),
                desktop_entry(&exe).into_bytes(),
            ),
            (
                data.join("icons/hicolor/256x256/apps")
                    .join(format!("{APP_ID}.png")),
                include_bytes!("../icon/icon.png").to_vec(),
            ),
        ];
        for (path, bytes) in files {
            if std::fs::read(&path).ok().as_deref() != Some(&bytes[..]) {
                let _ = path
                    .parent()
                    .map(std::fs::create_dir_all)
                    .transpose()
                    .and_then(|_| std::fs::write(&path, &bytes));
            }
        }
    }
}

/// The freedesktop entry that starts the launcher at `exe`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=SSX 3 Launcher\n\
         Comment=Build and play SSX 3 from your own disc\n\
         Exec={}\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Game;\n\
         StartupWMClass={APP_ID}\n",
        exec_quoted(exe)
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// `path` as one argument of a desktop entry's `Exec` key: double-quoted with `"`, `` ` ``, `$`
/// and `\` escaped, then `%` doubled and `\` escaped again for the string value it sits in. The
/// spec reads the string value first, so a literal `$` is `\\$` and a literal `\` is `\\\\`.
fn exec_quoted(path: &Path) -> String {
    let mut quoted = String::from("\"");
    for c in path.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted.replace('\\', "\\\\").replace('%', "%%")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_entry_quotes_the_executable_and_names_the_app_id() {
        // What GLib reads back from this line is the path itself.
        let entry = desktop_entry(Path::new("/home/me/My Games/100% $sx\"3\\/ssx3-launcher"));
        assert!(
            entry.contains(
                "\nExec=\"/home/me/My Games/100%% \\\\$sx\\\\\"3\\\\\\\\/ssx3-launcher\"\n"
            )
        );
        assert!(entry.contains("\nIcon=ssx3-launcher\n"));
        assert!(entry.contains("\nStartupWMClass=ssx3-launcher\n"));
    }
}
