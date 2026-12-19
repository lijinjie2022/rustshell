// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Show desktop without Explorer: the Win+D / Win+M family. Used by reshell (keyboard hook) and rs-shell (when it is the
//! shell).
//!
//! Windows semantics these follow:
//!   Win+D          toggle: minimize everything on screen, press again to bring the same windows back
//!   Win+M          minimize everything on screen, remember it, do nothing when nothing is left to minimize
//!   Win+Shift+M    restore the windows Win+M (or Win+D) hid
//!   Win+Home       minimize every window except the one in front
//! Nothing is ever minimized twice or restored twice: a window the user had already minimized by hand is not in the
//! collected set, so neither Win+M nor Win+Shift+M touches it (same as Explorer).
use std::sync::Mutex;
use windows_sys::{
    core::BOOL,
    Win32::{Foundation::{HWND, LPARAM}, Graphics::Dwm::DwmGetWindowAttribute, UI::WindowsAndMessaging::*},
};

static HIDDEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Win+D: anything open on screen means "minimize": after a window was brought back by hand the old list must not turn the
/// next press into a silent "restore".
pub fn toggle() {
    let v = visible();
    if v.is_empty() {
        restore_hidden();
    } else {
        hide(v);
    }
}

/// Win+M: minimize everything, remembering it for Win+Shift+M. Already minimised windows are left alone, and pressing it
/// twice does not restore anything (Win+Shift+M is the restore key, as in Explorer).
pub fn minimize_all() {
    let v = visible();
    if !v.is_empty() {
        hide(v);
    }
}

/// Win+Home: minimize every window except the foreground one (Aero-Shake's keyboard twin). The foreground window stays,
/// so it is not part of what Win+Shift+M brings back.
pub fn minimize_others() {
    let front = unsafe { GetForegroundWindow() } as isize;
    let v: Vec<isize> = visible().into_iter().filter(|&h| h != front && h != 0).collect();
    if !v.is_empty() {
        hide(v);
    }
}

/// Win+Shift+M: bring back the windows the show-desktop keys hid.
pub fn restore_all() {
    restore_hidden();
}

fn hide(v: Vec<isize>) {
    unsafe { v.iter().for_each(|&h| { ShowWindow(h as HWND, SW_MINIMIZE); }); }
    *HIDDEN.lock().unwrap() = v;
}

fn restore_hidden() {
    let mut hid = HIDDEN.lock().unwrap();
    unsafe {
        hid.iter().for_each(|&h| {
            if IsWindow(h as HWND) != 0 {
                ShowWindow(h as HWND, SW_RESTORE);
            }
        });
    }
    hid.clear();
}

/// Every window a user could see and would expect to disappear: no tool windows (topbar, the desktop, tray hosts), no
/// owned dialogs, no cloaked UWP ghosts, nothing already minimised.
fn visible() -> Vec<isize> {
    let mut v: Vec<isize> = vec![];
    unsafe { EnumWindows(Some(collect), &mut v as *mut _ as LPARAM) };
    v
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe {
        let mut cloaked = 0u32; // DWMWA_CLOAKED: UWP ghosts that are "visible" but not on screen
        DwmGetWindowAttribute(h, 14, &mut cloaked as *mut _ as _, 4);
        let tool = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0; // topbar, desktop, tray hosts
        if IsWindowVisible(h) != 0 && IsIconic(h) == 0 && !tool && cloaked == 0 && GetWindow(h, GW_OWNER).is_null() && GetWindowTextLengthW(h) > 0 && !is_desktop(h) {
            (*(lp as *mut Vec<isize>)).push(h as isize);
        }
        1
    }
}

/// The desktop itself (Explorer's, or the rust-explorer one, which also registers as "Progman") must never be minimized.
fn is_desktop(h: HWND) -> bool {
    let mut cls = [0u16; 32];
    let n = unsafe { GetClassNameW(h, cls.as_mut_ptr(), cls.len() as i32) } as usize;
    is_desktop_class(&String::from_utf16_lossy(&cls[..n]))
}

fn is_desktop_class(c: &str) -> bool {
    matches!(c, "Progman" | "WorkerW")
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_classes() {
        assert!(super::is_desktop_class("Progman"));
        assert!(!super::is_desktop_class("Notepad"));
    }
}
