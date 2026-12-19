//! Replacement for desktop-hotkeys.ps1: Win+1/2/3 -> desktop 1/2/3, Win+` -> previous desktop, Win+E -> our file manager,
//! (with the topbar running Win+1..9 are its app buttons and the desktops are Win+Ctrl+1..3) Win+D -> show desktop,
//! Win+M -> minimize all, Win+Shift+M -> restore them, Win+Home -> minimize all but the front window, Win+I -> Settings.
//! Win+E/D/M/Shift+M/Home/I are done here, not left to Explorer: with topbar (and rust-explorer)
//! Explorer's taskbar is hidden or gone and it stops answering them although it still holds the hotkeys.
//! No undocumented COM: the current desktop comes from the registry, switching sends Ctrl+Win+Left/Right
//! (Win is already held by the user). shortcut: relies on the system shortcuts being enabled.
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed};
use windows_sys::Win32::{Foundation::*, System::{LibraryLoader::GetModuleHandleW, Registry::*}, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

static PREV: AtomicUsize = AtomicUsize::new(usize::MAX);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static MODS: AtomicU32 = AtomicU32::new(0); // Win / Ctrl held, from the hook's own events (see `mods`)
static HELD: AtomicU32 = AtomicU32::new(0); // the Win+letter key still down: auto-repeat must not toggle the desktop again and again

/// (current index, desktop count) from the registry.
fn desktops() -> Option<(usize, usize)> {
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops\0".encode_utf16().collect();
    let get = |name: &str| -> Option<Vec<u8>> {
        let n: Vec<u16> = format!("{name}\0").encode_utf16().collect();
        let mut buf = vec![0u8; 1024];
        let mut len = buf.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), n.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        (r == 0).then(|| { buf.truncate(len as usize); buf })
    };
    index_in(&get("VirtualDesktopIDs")?, &get("CurrentVirtualDesktop")?)
}

fn index_in(ids: &[u8], cur: &[u8]) -> Option<(usize, usize)> {
    let i = ids.chunks_exact(16).position(|c| c == cur)?;
    Some((i, ids.len() / 16))
}

fn tap(vk: u16, up: bool) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 };
    i
}

fn send(keys: &[INPUT]) {
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Win+E: rust-explorer when it is installed (the newest of its copies), else Explorer.
/// Null std handles: this process has no console (FreeConsole) and a child that inherits the invalid ones fails to start.
fn open_files() {
    use std::{path::PathBuf, process::{Command, Stdio}};
    let mine = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"plugin-launcher\bin\rust-explorer.exe"));
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("rust-explorer.exe"));
    let installed = std::env::var_os("ProgramFiles").map(|b| PathBuf::from(b).join(r"rust-explorer\rust-explorer.exe"));
    // not installed: Explorer, whatever copies lie around (a stale user-folder one opened windows without an icon);
    // installed: the newest copy wins, so a stale one in the user's folder never shadows it (two bar buttons, old UI)
    let copies = if installed.as_ref().is_some_and(|p| p.is_file()) { vec![installed, mine, beside] } else { vec![] };
    let exe = copies.into_iter().flatten().filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p))).max().map(|(_, p)| p).unwrap_or_else(|| "explorer.exe".into());
    let _ = Command::new(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn open_settings() {
    rustshell_common::settings::open("ms-settings:");
}

/// What Win+<key> does here instead of in Explorer. `shift` distinguishes Win+M from Win+Shift+M.
fn win_action(vk: u32, shift: bool) -> Option<fn()> {
    match (vk, shift) {
        (0x45, false) => Some(open_files),   // E
        (0x44, _) => Some(rustshell_common::desktop::toggle), // D (Shift+D is not ours, but swallowing both keeps Explorer out)
        (0x49, false) => Some(open_settings), // I
        (0x4D, false) => Some(rustshell_common::desktop::minimize_all), // M
        (0x4D, true) => Some(rustshell_common::desktop::restore_all),   // Shift+M
        (0x24, false) => Some(rustshell_common::desktop::minimize_others), // Home
        _ => None,
    }
}

/// Modifier bits after one key event: LWin 1, RWin 2, LCtrl 4, RCtrl 8, LShift 16, RShift 32. GetAsyncKeyState cannot be
/// used: it reads 0 here while another app is in front (Win+D then worked only on the desktop). Injected events count too:
/// topbar swallows the real Win release and sends a synthetic one.
fn mods(m: u32, vk: u32, down: bool) -> u32 {
    let bit = match vk as u16 { VK_LWIN => 1, VK_RWIN => 2, VK_LCONTROL => 4, VK_RCONTROL => 8, VK_LSHIFT => 16, VK_RSHIFT => 32, _ => return m };
    if down { m | bit } else { m & !bit }
}

fn go(target: usize) {
    let Some((cur, count)) = desktops() else { return };
    if target == cur || target >= count { return }
    PREV.store(cur, Relaxed);
    let key = if target > cur { VK_RIGHT } else { VK_LEFT };
    for _ in 0..cur.abs_diff(target) {
        send(&[tap(VK_CONTROL, false), tap(key, false), tap(key, true), tap(VK_CONTROL, true)]);
    }
}

unsafe extern "system" fn hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let k = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        let m = mods(MODS.load(Relaxed), k.vkCode, w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize);
        MODS.store(m, Relaxed);
        let win = m & 3 != 0;
        if (w == WM_KEYUP as usize || w == WM_SYSKEYUP as usize) && HELD.load(Relaxed) == k.vkCode {
            HELD.store(0, Relaxed); // also when Win was let go first
        }
        if let (Some(act), true) = (win_action(k.vkCode, m & 48 != 0), win && k.flags & LLKHF_INJECTED == 0) {
            // swallow it so Explorer's own handler (if it still answers) does not act as well
            if w == WM_KEYDOWN as usize && HELD.swap(k.vkCode, Relaxed) != k.vkCode {
                send(&[tap(0xE8, false), tap(0xE8, true)]); // Win release must not open Start
                std::thread::spawn(act);
            }
            return 1;
        }
        // with the topbar running Win+1..9 belong to its app buttons (like the Windows taskbar): desktops are Win+Ctrl+1..3 then
        let bar = unsafe { !FindWindowW("topbar\0".encode_utf16().collect::<Vec<u16>>().as_ptr(), std::ptr::null()).is_null() };
        let ctrl = m & 12 != 0;
        let id = match k.vkCode { 0x31..=0x33 if !bar || ctrl => Some(k.vkCode as usize - 0x31), 0xC0 => Some(usize::MAX), _ => None };
        if let (Some(id), true, false) = (id, win, k.flags & LLKHF_INJECTED != 0) {
            if w == WM_KEYDOWN as usize {
                // unassigned key tap stops Win release from opening Start; switching runs off the hook thread
                send(&[tap(0xE8, false), tap(0xE8, true)]);
                std::thread::spawn(move || go(if id == usize::MAX { PREV.load(Relaxed) } else { id }));
            }
            return 1;
        }
    }
    unsafe { CallNextHookEx(HOOK.load(Relaxed) as _, n, w, l) }
}

pub fn run() -> i32 {
    let set = || unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0) };
    let h = set();
    if h.is_null() { eprintln!("hook failed"); return 1 }
    HOOK.store(h as isize, Relaxed);
    // Windows silently drops a slow low-level hook: set it again now and then
    unsafe { SetTimer(std::ptr::null_mut(), 0, 30_000, None) };
    let mut m: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) } > 0 {
        if m.message == WM_TIMER {
            // shortcut: a release lost to a hook timeout would leave Win "held"; cleared here when no key is down at all
            if (0..4).all(|i| unsafe { GetAsyncKeyState([VK_LWIN, VK_RWIN, VK_LCONTROL, VK_RCONTROL][i] as i32) } >= 0) { MODS.store(0, Relaxed); }
            let new = set();
            if !new.is_null() {
                unsafe { UnhookWindowsHookEx(HOOK.swap(new as isize, Relaxed) as _) };
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_index() {
        let ids = [[1u8; 16], [2; 16], [3; 16]].concat();
        assert_eq!(super::index_in(&ids, &[2; 16]), Some((1, 3)));
        assert_eq!(super::index_in(&ids, &[9; 16]), None);
    }

    #[test]
    fn tracks_modifiers() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let m = super::mods(0, VK_LWIN as u32, true);
        assert_eq!(super::mods(m, 0x44, true), 1); // D leaves it alone
        assert_eq!(super::mods(super::mods(m, VK_RCONTROL as u32, true), VK_LWIN as u32, false), 8);
    }
}
