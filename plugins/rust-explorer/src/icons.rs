//! The macOS theme's own icon set.
//!
//! Everywhere else the shell paints the icons: its system image lists for the windows and the left pane, its stock icons for
//! This PC and the Recycle Bin. Under the macOS (and Auto) style those pictures are replaced by a set of Big Sur style tiles
//! — the computer, the control panel, the bin, the network, a folder, a text page, a picture, an archive, Notepad, the
//! calculator and a terminal — while anything the set has no picture for keeps the shell's own.
//!
//! The set is matched by *system image index*, the number the shell hands out for a path (`SHGFI_SYSICONINDEX`). Every lookup
//! that carries a path also learns "this index is a folder / a .txt / Notepad", and the shell's own image lists are then
//! patched **in place** at that index (through COM, so their size, their growth and their index space stay the shell's).
//! Everything downstream — the icon views, the left pane, This PC, the bin — keeps using the shell's indexes and simply
//! paints them the new way.
//!
//! The pictures are `.ico` files under `assets/icons`, compiled into the binary (16 / 32 / 48 / 64 px bitmaps plus a 128 px
//! PNG): `CreateIconFromResourceEx` picks the size nearest the one asked for, so a 125 % screen does not stretch a 16 px one.

#![allow(unsafe_op_in_unsafe_fn)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::{Controls::*, Shell::*, WindowsAndMessaging::*};

// ---------- the art ----------

/// key -> the .ico itself, in the order the keys are matched below
const ART: &[(&str, &[u8])] = &[
    ("thispc", include_bytes!("../assets/icons/thispc.ico")),
    ("controlpanel", include_bytes!("../assets/icons/controlpanel.ico")),
    ("trash", include_bytes!("../assets/icons/trash.ico")),
    ("trash-full", include_bytes!("../assets/icons/trash-full.ico")),
    ("network", include_bytes!("../assets/icons/network.ico")),
    ("folder", include_bytes!("../assets/icons/folder.ico")),
    ("txt", include_bytes!("../assets/icons/txt.ico")),
    ("image", include_bytes!("../assets/icons/image.ico")),
    ("zip", include_bytes!("../assets/icons/zip.ico")),
    ("notepad", include_bytes!("../assets/icons/notepad.ico")),
    ("calculator", include_bytes!("../assets/icons/calculator.ico")),
    ("terminal", include_bytes!("../assets/icons/terminal.ico")),
];

/// The same address the shell answers `SHGetImageList` for (IID_IImageList), spelled for the COM call that hands back the
/// image lists.
const IID_IMAGE_LIST: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x46EB_5926_582E_4017_9FDF_E899_8DAA_0950);

/// The style this set belongs to. The shell's own pictures are used under every other one.
pub fn on() -> bool { rustshell_common::style::style().mac_like() }

fn art(key: &str) -> Option<&'static [u8]> {
    ART.iter().find(|(k, _)| *k == key).map(|(_, b)| *b)
}

/// The image inside a multi-size .ico nearest to `px`: the exact one when the file has it, else the closest, a bigger one
/// winning a tie (it shrinks better than a small one grows).
fn frame(ico: &'static [u8], px: i32) -> Option<&'static [u8]> {
    if ico.len() < 6 + 16 { return None; }
    let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best: Option<(i32, usize, usize)> = None; // (side, offset, length)
    for i in 0..n {
        let e = ico.get(6 + i * 16..6 + i * 16 + 16)?;
        let side = if e[0] == 0 { 256 } else { e[0] as i32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let better = match best {
            None => true,
            Some((s, _, _)) => (side != px, (side - px).abs(), -side) < (s != px, (s - px).abs(), -s),
        };
        if better { best = Some((side, off, len)); }
    }
    let (_, off, len) = best?;
    ico.get(off..off + len)
}

thread_local! {
    /// The icons already built for a (key, size) pair: one HICON per size, never destroyed until the process ends.
    static BUILT: std::cell::RefCell<HashMap<(&'static str, i32), isize>> = std::cell::RefCell::new(HashMap::new());
}

/// A key's picture at `px` pixels square. The HICON belongs to this module: callers draw it and leave it alone.
pub unsafe fn hicon(key: &'static str, px: i32) -> Option<HICON> {
    let px = px.max(8);
    if let Some(h) = BUILT.with_borrow(|m| m.get(&(key, px)).copied()) { return (h != 0).then_some(h as HICON); }
    let bytes = frame(art(key)?, px)?;
    let h = CreateIconFromResourceEx(bytes.as_ptr(), bytes.len() as u32, 1, 0x0003_0000, px, px, LR_DEFAULTCOLOR);
    BUILT.with_borrow_mut(|m| { m.insert((key, px), h as isize); });
    (!h.is_null()).then_some(h)
}

/// A throw-away copy of a key's picture, for callers that own an HICON and destroy it when the state changes (the Recycle
/// Bin's window closes, or the bin fills up).
pub unsafe fn copy_icon(key: &'static str, px: i32) -> Option<HICON> {
    let h = hicon(key, px)?;
    let c = CopyImage(h as _, IMAGE_ICON, px, px, 0) as HICON;
    (!c.is_null()).then_some(c)
}

/// Draws a key's picture straight onto `dc` at `x`,`y` in a `px` square. False when the set has no picture for the path —
/// the callers then keep drawing what the shell gave them (This PC's known folders, whose indexes the 48 px shell list does
/// not even hold).
pub unsafe fn draw_path(dc: HDC, p: &Path, dir: bool, x: i32, y: i32, px: i32) -> bool {
    if !on() { return false; }
    let Some(h) = key_path(p, dir).and_then(|k| hicon(k, px)) else { return false };
    DrawIconEx(dc, x, y, h, px, px, 0, std::ptr::null_mut(), DI_NORMAL);
    true
}

// ---------- what each index stands for ----------

/// The bin's picture: a full bin and an empty one are two different shell icons, so the state is asked, not guessed.
fn bin_key() -> &'static str {
    if crate::BIN_FULL.load(std::sync::atomic::Ordering::Relaxed) == 2 { "trash-full" } else { "trash" }
}

/// The applications the set has a picture for, by the program's own name (no ".exe", lower case).
fn app_key(stem: &str) -> Option<&'static str> {
    match stem {
        "notepad" => Some("notepad"),
        "calc" => Some("calculator"),
        "cmd" | "powershell" | "pwsh" | "wt" | "conhost" | "windowsterminal" | "openconsole" => Some("terminal"),
        "explorer" => Some("thispc"),
        "control" => Some("controlpanel"),
        _ => None,
    }
}

/// The set's key for a path, `dir` saying it is a folder (the rows carry that, not every path is on disk).
pub fn key_path(p: &Path, dir: bool) -> Option<&'static str> {
    // a drive keeps the shell's picture: the volume's own, which the set has no tile for
    let s = p.as_os_str().to_string_lossy();
    let b = s.as_bytes();
    if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') { return None; }
    // the shell's own namespaces arrive as their address in the last part of the path
    if let Some(n) = p.file_name() {
        let n = n.to_string_lossy();
        if n.starts_with("::{") || n.starts_with('{') {
            let upper = n.to_uppercase();
            return if upper.contains("20D04FE0-3AEA-1069-A2D8-08002B30309D") { Some("thispc") }
                else if upper.contains("F02C1A0D-BE21-4350-88B0-7367FC96EF3C") { Some("network") }
                else if upper.contains("645FF040-5081-101B-9F08-00AA002F954E") { Some(bin_key()) }
                else if upper.contains("26EE0668-A00A-44D7-9371-BEB064C98683") || upper.contains("21EC2020-3AEA-1069-A2DD-08002B30309D") { Some("controlpanel") }
                else { None }; // any other shell namespace (libraries, cloud folders) keeps the shell's picture
        }
    }
    if dir { return Some("folder"); }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "csv" | "json" | "xml" | "yaml" | "yml" | "toml" | "rs" | "c" | "h"
        | "cpp" | "hpp" | "py" | "js" | "ts" | "html" | "htm" | "css" | "bat" | "ps1" | "sh" | "lua" | "rhai" => Some("txt"),
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "psd" | "raw" | "heic" => Some("image"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "cab" | "iso" => Some("zip"),
        "exe" => p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).and_then(|s| app_key(&s)),
        _ => None,
    }
}

// ---------- index -> key, and the shell's lists patched in place ----------

fn map() -> &'static Mutex<HashMap<i32, &'static str>> {
    static M: OnceLock<Mutex<HashMap<i32, &'static str>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `IImageList::ReplaceIcon`, called straight off the object's vtable: the shell hands its lists out as COM objects
/// (`SHGetImageList`) and the crate has no bindings for that interface, but the slot is stable — IUnknown's three entries,
/// then `Add`, then `ReplaceIcon` (Slot 4). The object stays the shell's: it is never released here.
type ReplaceIconFn = unsafe extern "system" fn(*mut core::ffi::c_void, i32, HICON, *mut i32) -> i32;

/// Puts a key's picture at `index` in the shell's lists. The lists are the shell's own objects: they keep the size they
/// were made with and the index space everything else already speaks (the left pane and the small/list/details views read
/// the 16 px one, the icon views the 48 px one, the 32 px one sits between).
unsafe fn patch(index: i32, key: &'static str) {
    if index < 0 { return; }
    for shil in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE] {
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        if SHGetImageList(shil as i32, &IID_IMAGE_LIST, &mut p) < 0 || p.is_null() { continue; }
        let side = match shil { SHIL_SMALL => 16, SHIL_LARGE => 32, _ => 48 };
        let Some(pic) = hicon(key, side) else { continue };
        let vtbl = *(p as *const *const *const core::ffi::c_void);
        let replace: ReplaceIconFn = std::mem::transmute_copy(&*vtbl.add(4));
        let mut out = 0i32;
        // a miss (an index this list has not grown to yet) is nothing to undo: that row keeps the shell's picture
        let _ = replace(p, index, pic, &mut out);
    }
}

/// Remembers that the shell's image `index` is this kind of thing and paints that index in the shell's own lists.
/// Called wherever a path and its system index meet.
pub fn learn(index: i32, key: &'static str) {
    if !on() || index < 0 || key.is_empty() { return; }
    let Ok(mut m) = map().lock() else { return };
    if m.get(&index) == Some(&key) { return; }
    m.insert(index, key);
    drop(m);
    unsafe { patch(index, key) };
}

/// `learn` for a path: the shell's index of that path, remembered as the kind of thing the set has a picture for.
pub fn learn_path(index: i32, p: &Path, dir: bool) {
    if let Some(key) = key_path(p, dir) { learn(index, key); }
}

/// The picture the set has for a system index, at `px` pixels: None when this index is nothing the set covers.
pub unsafe fn icon_at(index: i32, px: i32) -> Option<HICON> {
    if !on() { return None; }
    let key = map().lock().ok().and_then(|m| m.get(&index).copied())?;
    hicon(key, px)
}
