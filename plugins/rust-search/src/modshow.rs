// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Opening a mod's window from outside the launcher (`rs-launcher --show <title>` and `rs-mod-show.exe <title>`, which a
//! dock pin starts). A mod window lives in the launcher's process, so a request is all a shortcut can deliver: the title
//! goes to a file (a message cannot carry it — the caller may run with a normal token while the launcher is elevated) and
//! a message tells the launcher to read it on its own thread, where a window can be created.
use std::ptr::null;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};

/// wParam/lParam unused: the title waits in [`file`]. The launcher lets it through UIPI with `ChangeWindowMessageFilterEx`.
pub const WM_MODSHOW: u32 = WM_APP + 32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Where a caller leaves the window title for the running launcher.
pub fn file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustShell").join("mod-show.txt")
}

/// Asks the running launcher to open that window, starting one if none is up. 0 = asked, 1 = nobody to ask.
pub fn show(title: &str) -> i32 {
    if let Some(dir) = file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file(), title);
    let cls = wide("rs_launcher");
    let mut started = false;
    for _ in 0..50 {
        let h = unsafe { FindWindowW(cls.as_ptr(), null()) };
        if !h.is_null() {
            unsafe { PostMessageW(h, WM_MODSHOW, 0, 0) };
            return 0;
        }
        if !started {
            started = true;
            // rs-mod-show.exe sits next to the launcher; run from --show this already is the launcher itself
            let exe = std::env::current_exe().ok().map(|p| p.with_file_name("rs-launcher.exe")).filter(|p| p.is_file());
            let exe = exe.or_else(|| std::env::current_exe().ok());
            if let Some(exe) = exe {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new(exe).creation_flags(0x0000_0008 | 0x0000_0200).spawn(); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    1
}

/// The launcher's side: the title a caller left, taken away so a stale one is never read twice.
#[allow(dead_code)] // only the launcher reads it; rs-mod-show.exe has no use for it
pub fn take_title() -> String {
    let t = std::fs::read_to_string(file()).unwrap_or_default();
    let _ = std::fs::remove_file(file());
    t.trim().to_string()
}
