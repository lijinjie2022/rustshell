// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
// rust-explorer [path]  — file manager window (Explorer replacement).
// Virtual list (LVS_OWNERDATA, only visible rows are asked for text/icon), system icons, tabs,
// IFileOperation (recycle bin / undo / elevation prompts), real shell context menu with submenus, OLE drag and drop.
// Keys: Enter open, Backspace up, F2 rename, Del recycle, Ctrl+C/X/V copy/cut/paste, Ctrl+N new folder,
// Ctrl+T/W/Tab tabs, Ctrl+M thumbnails, Ctrl+L/F4 address bar, Ctrl+F or "? terms" in the bar = instant search through the rs service, right click / Menu key = shell context menu.
// Look: topbar's palette, painted tabs / toolbar / address pill and status line (src/ui.rs), dark title bar and list.
// Clipboard is the system one (Ctrl+C/X/V interoperate with Explorer). Also: Alt+Left/Right back/forward, Alt+Up up,
// Alt+Enter properties, F5 refresh, Ctrl+H hidden files, click a column header to sort, right click on empty space = folder menu,
// middle click on a folder = open it in a new tab.
// shortcuts: std::fs listing (not FindFirstFileEx large fetch), icons are extension-based (exe/lnk/ico/url/scr
// per file) and synchronous (thumbnails: one background thread, 96px, no disk cache), internal copy/cut clipboard, silent rename errors,
// search blocks the UI while it waits for the service (no async), the service pipe is admin-only so run as admin,
// drops always land in the current folder (not on a folder row), tabs remember only the folder (no selection/scroll).
// upgrade: each of those one at a time; then register as the folder-open handler.
// rust-explorer --desktop  - the desktop for rs-shell: borderless bottom-most color-keyed window with the Desktop folders
//   (user + public) as big icons over the wallpaper it paints itself (without explorer nothing else does): reads the BMP
//   that rs-shell converts into %LOCALAPPDATA%\rs-shell\wallpaper.bmp, "fill" style, scaled once at start.
//   shortcuts: wallpaper is loaded once (changing it needs a restart), icon labels are always white, no background menu /
//   drag-to-position / auto-arrange, items from the public desktop can't be renamed.
#![windows_subsystem = "windows"]
use std::{cell::RefCell, env, fs, os::windows::fs::MetadataExt, path::{Path, PathBuf}, process::Command, ptr, sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::Relaxed}};
use rustshell_common::{t, tf};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::{DrawTextW, GetDC, GetStockObject, GetTextExtentPoint32W, GetTextMetricsW, HGDIOBJ, InvalidateRect, ReleaseDC, ScreenToClient, RedrawWindow, SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, RDW_INVALIDATE, RDW_UPDATENOW, RDW_ERASE, TEXTMETRICW, TRANSPARENT}, System::LibraryLoader::GetModuleHandleW, UI::{Controls::*, Input::KeyboardAndMouse::{GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL}, Shell::*, WindowsAndMessaging::*}};

mod zipx; // our own ZIP engine (deflate, inflate, container)
mod jobs; // our own copier, ZIP packer, ZIP/7z unpacker (background, progress in the status line)
mod shellwin; // registers the window as a shell window: "Show in folder" from other apps selects the file
mod menu; // the folder's own menu, painted in our colours
mod preview; // the picture next to the pointer over pictures and videos
mod deskmag; // the desktop icon under the pointer grows and names itself, as in the dock
mod power; // the desktop's Alt+F4: shut down, restart, sleep, sign out
mod ui; // the look: palette, painted tabs / toolbar / address pill / status line, dark theme
mod icons; // the macOS theme's own icon set: Big Sur tiles patched into the shell's image lists
mod recycle; // rust-explorer --bin: the Recycle Bin window (restore, delete, empty) without Explorer
mod thispc; // This PC drawn like Explorer's page: the folders group and the devices group, with each drive's free room
mod clash; // "already there: replace, or keep both?" before a copy or a move overwrites a name

static DESKTOP: AtomicBool = AtomicBool::new(false);
fn desk() -> bool { DESKTOP.load(Relaxed) }
/// The style the desktop was last painted in. The "style changed" broadcast can be dropped while a nested dispatch
/// holds the state, so the two-second tick compares against this and repaints what it missed. u32::MAX: never painted.
thread_local! { static PAINTED_STYLE: std::cell::Cell<u32> = const { std::cell::Cell::new(u32::MAX) }; } // style, bar opacity and shade depth the boxes were last painted with
/// `--pane`: the second window of the side-by-side view. It is the file area only -- the navigation pane, its ~330 ms of
/// shell icons and the ribbon belong to the window it was paired from -- and it takes its place from that window
/// (RX_PAIR_RECT) instead of from window.txt, so pairing never rewrites where the user keeps this window.
static PANE: AtomicBool = AtomicBool::new(false);
pub fn pane_mode() -> bool { PANE.load(Relaxed) }
/// Side by side: this window on the left half of its monitor's work area, a `--pane` window on the right half.
static PAIR: AtomicBool = AtomicBool::new(false);
static PAIR_H: AtomicIsize = AtomicIsize::new(0); // the second window's handle, sent over (WM_PAIRED) once it stands
pub fn pair_on() -> bool { PAIR.load(Relaxed) }
const CLR_NONE: isize = 0xFFFF_FFFF; // list background / text background: let the parent's wallpaper show through
thread_local! { static WALL: std::cell::Cell<(isize, i32, i32)> = const { std::cell::Cell::new((0, 0, 0)) }; } // (HBITMAP, w, h)
// The same picture's pixels: a top-down 32 bpp DIB section, B, G, R, X per pixel. The box bar is as see-through as the
// topbar, and mixing it with the wallpaper that way needs the pixel under each of its own, not a GetPixel call per pixel.
thread_local! { static WALLB: std::cell::Cell<(isize, i32, i32)> = const { std::cell::Cell::new((0, 0, 0)) }; } // (pixels, w, h)
/// The virtual screen (every monitor): x, y, width, height. The desktop window covers it so each monitor gets its wallpaper.
fn virt() -> (i32, i32, i32, i32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) }
}
/// The desktop's icon list covers every monitor (#125); the icons then keep to the monitors' areas (desk::Grid).
fn place_desk_list(list: HWND) {
    let (.., vw, vh) = virt();
    unsafe { MoveWindow(list, 0, 0, vw, vh, 1) };
    desk::relayout(list); // the bar's strips or a monitor changed
}
/// Renders the wallpaper for the current monitor layout (at start and when monitors change), freeing the old one.
fn reload_wall() {
    let (vx, vy, cw, ch) = virt();
    let (bmp, bits) = wall::load(vx, vy, cw, ch);
    let old = WALL.replace((bmp, cw, ch)).0;
    WALLB.set((bits, cw, ch));
    if old != 0 { unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(old as _) }; }
}
thread_local! {
    static WALL_STAMP: std::cell::RefCell<Option<(Option<PathBuf>, Option<std::time::SystemTime>)>> = const { std::cell::RefCell::new(None) };
}

/// Repaints the desktop when the wallpaper was changed (#188). Without explorer a change is not always announced, so the
/// desktop's 2 s timer asks too. The first call only remembers what is there.
fn follow_wallpaper(h: HWND) {    let now = rustshell_common::wallpaper::stamp();
    if WALL_STAMP.replace(Some(now.clone())).is_some_and(|old| old != now) {
        rustshell_common::wallpaper::bmp(true);
        reload_wall();
        unsafe { InvalidateRect(h, ptr::null(), 1) };
        let list = ST.with_borrow(|st| st.list);
        unsafe { InvalidateRect(list, ptr::null(), 1) };
    }
}
/// Where the file manager window was when it last closed: %APPDATA%\rust-explorer\window.txt, `max|normal left top right bottom`
/// (the restored rectangle, so un-maximizing goes back to the size it had).
fn place_file() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\window.txt")
}
fn parse_place(s: &str) -> Option<(bool, RECT)> {
    let mut it = s.split_whitespace();
    let max = match it.next()? { "max" => true, "normal" => false, _ => return None };
    let n: Vec<i32> = it.map(str::parse).collect::<Result<_, _>>().ok()?;
    let [left, top, right, bottom] = n[..] else { return None };
    (right - left >= 200 && bottom - top >= 150).then_some((max, RECT { left, top, right, bottom })) // junk or a collapsed window: default size
}
/// Whether a rectangle covers its monitor's work area: how the shell lays a full screen window out when it hands the title
/// bar over. A window there is not maximized in the system's eyes, so nothing else would ever give it its own size back.
unsafe fn fills_work(r: &RECT) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return false; }
    let (wa, f) = (mi.rcWork, ui::sc(48));
    r.left <= wa.left + ui::sc(8) && r.left >= wa.left - f
        && r.top <= wa.top + ui::sc(8) && r.top >= wa.top - f
        && r.right >= wa.right - ui::sc(8) && r.right <= wa.right + f
        && r.bottom >= wa.bottom - ui::sc(8) && r.bottom <= wa.bottom + f
}
fn save_place(h: HWND) {
    // the rectangle in screen pixels, the same space SetWindowPos takes on the way back: GetWindowPlacement answers in
    // work-area coordinates that come back scaled on a 125 %/150 % monitor, and every close grew the window by that scale
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(h, &mut r) } == 0 || r.right <= r.left || r.bottom <= r.top { return; }
    // minimized: its rectangle reads -32000 -32000, and the place to keep is the one already written (a closed minimized
    // window used to come back at the default size, or at a size grown by the restore rectangle's own space)
    if unsafe { IsIconic(h) } != 0 { return; }
    let max = unsafe { IsZoomed(h) } != 0;
    // a window the shell laid out over the whole work area is covering the screen, not sitting at a place the user chose:
    // written down, the next window would open covering the screen again and be handed over at once
    if !max && unsafe { fills_work(&r) } { return; }
    if max {
        // maximized: remember the rectangle it would be restored to, not the screen it covers
        let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if unsafe { GetWindowPlacement(h, &mut wp) } != 0 { r = wp.rcNormalPosition; }
    }
    // written the way the window is asked for its place again: at 125 %/150 % the screen pixels read here are the
    // scaled ones, and a place saved in them came back bigger by that scale on every start ("it always opens huge").
    // The corner is kept as read: the scale is applied around the work area's own origin, so only the size has to be
    // brought back, and the window then comes back where it was.
    let (l, t, rr, b) = (r.left, r.top, r.left + ui::unsc(r.right - r.left), r.top + ui::unsc(r.bottom - r.top));
    let f = place_file();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, format!("{} {} {} {} {}", if max { "max" } else { "normal" }, l, t, rr, b));
    let _ = fs::write(sort_file(), format!("{} {}", SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed) as u8));
}
/// The file manager's sort order: %APPDATA%\rust-explorer\sort.txt, `column ascending` (columns of sort_rows, 1 = ascending).
fn sort_file() -> PathBuf { place_file().with_file_name("sort.txt") }
fn parse_sort(s: &str) -> Option<(usize, bool)> {
    let (c, a) = s.trim().split_once(' ')?;
    let c: usize = c.parse().ok()?;
    (c <= 3).then_some((c, a == "1"))
}
/// The saved place, if it is still on a monitor (one may have been unplugged since).
fn saved_place() -> Option<(bool, RECT)> {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
    let (max, r) = parse_place(&fs::read_to_string(place_file()).ok()?)?;
    (!unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_null()).then_some((max, r))
}
/// Writes the window's own place down in the system's record of it, not only in window.txt. Windows keeps a restore
/// rectangle of its own, and anything that puts the window somewhere -- the shell laying it over the whole work area when it
/// takes the title bar over, a size written by an older build -- is what a minimize and a bring back from the dock land on
/// again. A placement counts its rectangle from the work area's corner, so the frame read here is written that much higher;
/// with the window already standing at that frame, showing it normal changes nothing on screen.
unsafe fn note_restore(h: HWND) {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(h, &mut r) } == 0 || r.right <= r.left || r.bottom <= r.top { return; }
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return; }
    let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return; }
    wp.rcNormalPosition = RECT {
        left: r.left - mi.rcWork.left,
        top: r.top - mi.rcWork.top,
        right: r.right - mi.rcWork.left,
        bottom: r.bottom - mi.rcWork.top,
    };
    wp.showCmd = 1; // SW_SHOWNORMAL: the rectangle and the window are written in one call
    wp.flags &= !2; // WPF_RESTORETOMAXIMIZED off: coming back gives the window its own size, not the screen
    unsafe { SetWindowPlacement(h, &wp) };
}

/// A place saved on another monitor, or under another scaling, can come back taller than the screen it opens on. Keep
/// it inside that monitor's work area: a window bigger than the screen is what "it always opens huge" looks like.
unsafe fn fit_saved(h: HWND) {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    let mut r: RECT = std::mem::zeroed();
    if unsafe { GetWindowRect(h, &mut r) } == 0 { return; }
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return; }
    let wa = mi.rcWork;
    let (ww, wh) = (wa.right - wa.left, wa.bottom - wa.top);
    let (w, ht) = (r.right - r.left, r.bottom - r.top);
    let nw = w.min(ww * 9 / 10).max(640); // never wider / taller than nine tenths of the screen
    let nh = ht.min(wh * 9 / 10).max(480);
    let inside = r.left >= wa.left && r.top >= wa.top && r.right <= wa.right && r.bottom <= wa.bottom;
    if inside && nw == w && nh == ht { return; }
    let nx = if r.left >= wa.left && r.left + nw <= wa.right { r.left } else { wa.left + (ww - nw) / 2 };
    let ny = if r.top >= wa.top && r.top + nh <= wa.bottom { r.top } else { wa.top + (wh - nh) / 2 };
    unsafe { SetWindowPos(h, 0 as _, nx, ny, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE) };
}
/// Where the window stood before it was split in two: %APPDATA%\rust-explorer\pair.txt, the same format as window.txt, so
/// that turning the switch off puts the window back exactly where it was.
fn pair_file() -> PathBuf { place_file().with_file_name("pair.txt") }
/// The work area of the monitor the window stands on (its own screen, not the whole virtual screen).
unsafe fn win_work(h: HWND) -> RECT {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 {
        return RECT { left: 0, top: 0, right: unsafe { GetSystemMetrics(SM_CXSCREEN) }, bottom: unsafe { GetSystemMetrics(SM_CYSCREEN) } };
    }
    mi.rcWork
}

/// Side by side on / off. On: this window takes the left half of its monitor, and a `--pane` window (the file area only,
/// no navigation pane) opens on the right half at the same folder, so two folders can be compared. Off: the second
/// window closes and this one goes back to the place it stood at.
unsafe fn pair_toggle(h: HWND) {
    if PAIR.load(Relaxed) { pair_close(h); return; }
    let wa = win_work(h);
    let gap = ui::sc(8).max(6);
    let mid = wa.left + (wa.right - wa.left) / 2;
    // the place to come back to: a maximized window's restore rectangle, so it comes back maximized
    let max = unsafe { IsZoomed(h) } != 0;
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if max {
        let mut wp: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if unsafe { GetWindowPlacement(h, &mut wp) } != 0 { r = wp.rcNormalPosition; }
    } else { unsafe { GetWindowRect(h, &mut r) }; }
    if r.right > r.left && r.bottom > r.top {
        if let Some(d) = pair_file().parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(pair_file(), format!("{} {} {} {} {}", if max { "max" } else { "normal" }, r.left, r.top, r.right, r.bottom));
    }
    if max { unsafe { ShowWindow(h, SW_RESTORE) }; }
    unsafe { SetWindowPos(h, 0 as _, wa.left, wa.top, (mid - gap / 2) - wa.left, wa.bottom - wa.top, SWP_NOZORDER | SWP_NOACTIVATE) };
    // the second window: the file area only, on the right half; it reads its rectangle from RX_PAIR_RECT and reports
    // itself back with RX_PAIR_TOKEN, so this window never has to hunt for it
    let (rx, rw) = (mid + gap / 2, wa.right - (mid + gap / 2));
    if let Ok(exe) = env::current_exe() {
        let dir = cur_dir();
        let mut cmd = Command::new(exe);
        cmd.arg("--pane");
        if dir.is_dir() { cmd.arg(&dir); }
        cmd.env("RX_PAIR_RECT", format!("{rx} {} {rw} {}", wa.top, wa.bottom - wa.top));
        cmd.env("RX_PAIR_TOKEN", format!("{}", h as isize));
        if cmd.spawn().is_ok() { PAIR.store(true, Relaxed); }
    }
    ui::chrome_dirty();
}

/// Ends the side-by-side view: the second window closes, this one goes back where it stood, and the switch goes off.
unsafe fn pair_close(h: HWND) {
    PAIR.store(false, Relaxed);
    let p = PAIR_H.swap(0, Relaxed);
    if p != 0 && unsafe { IsWindow(p as HWND) } != 0 { unsafe { PostMessageW(p as HWND, WM_CLOSE, 0, 0) }; }
    if let Some((max, r)) = parse_place(&fs::read_to_string(pair_file()).unwrap_or_default()) {
        unsafe { SetWindowPos(h, 0 as _, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
        if max { unsafe { ShowWindow(h, SW_SHOWMAXIMIZED) }; } else { unsafe { note_restore(h) }; }
        let _ = fs::remove_file(pair_file());
    }
    ui::chrome_dirty();
}

/// The bar's actual edge wins over a stale work area left by its previous position.
fn bar_strips(side: rustshell_common::style::Side, theme: rustshell_common::style::Style, autohide: bool, b: RECT, sh: i32) -> (i32, i32) {
    use rustshell_common::style::{Side, Style};
    if autohide || (theme == Style::Dock && side == Side::Bottom) { return (0, 0); }
    // a bar standing along the left or right edge reserves nothing above or below: it is taller than it is wide
    if b.right - b.left <= b.bottom - b.top { return (0, 0); }
    // Where the bar stands right now wins over the saved side, which can run ahead of it — a position switch writes the
    // file first and the bar re-places itself after. A top strip read off a bar still at the bottom edge is the whole
    // screen: the desk is left with no room, every box folds into the same corner, and that got saved.
    if b.bottom <= sh / 2 { (b.bottom.max(0), 0) } else { (0, (sh - b.top).max(0)) }
}

/// What the bar reserves at the top and bottom of the screen.
fn work_strips() -> (i32, i32) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) } == 0 { return (0, 0); }
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let fallback = (r.top.max(0), (sh - r.bottom).max(0));
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    if bar.is_null() { return fallback; }
    use rustshell_common::style;
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(bar, &mut b) } == 0 { return fallback; }
    bar_strips(style::side(), style::style(), style::autohide(), b, sh)
}
/// What a side bar covers on the left and right (#295).
fn desk_sides() -> (i32, i32) {
    use rustshell_common::style::{self, Side};
    let bar = unsafe { FindWindowW(w("topbar").as_ptr(), ptr::null()) };
    let mut b: RECT = unsafe { std::mem::zeroed() };
    if bar.is_null() || style::autohide() || unsafe { GetWindowRect(bar, &mut b) } == 0 { return (0, 0); }
    match style::side() {
        Side::Left => (b.right.max(0), 0),
        Side::Right => (0, (unsafe { GetSystemMetrics(SM_CXSCREEN) } - b.left).max(0)),
        _ => (0, 0),
    }
}
/// Margins of the desktop's icon list, from the bar's real size: its reserved strip (any height, top or bottom).
/// The dock style reserves nothing but floats over the bottom edge, so it gets a fixed gap while topbar runs.
fn desk_top() -> i32 { work_strips().0 + ui::sc(8) }
/// Left margin of the desktop's icons. The list draws an item's box (the icon with its label) centred on its cell,
/// and the label box is as wide as a cell: a cell at the very edge of the monitor would hang half of that slack off
/// the screen and the first column came out clipped. Half the cell-minus-icon slack plus the usual gap keeps it whole.
fn desk_left() -> i32 {
    let scale = desktop_scale() as i32;
    let cell = ui::sc((88 * scale + 50) / 100);
    let icon = ui::sc((32 * scale + 50) / 100);
    (cell - icon).div_euclid(2).max(0) + ui::sc(6)
}
fn desk_bottom() -> i32 {
    let (top, reserved) = work_strips();
    if reserved > 0 { return reserved + ui::sc(4); }
    if top > 0 { return 0; } // a top bar leaves the bottom edge available for desktop icons
    let bar_up = unsafe { !FindWindowW(w("topbar").as_ptr(), ptr::null()).is_null() };
    if bar_up && rustshell_common::style::style() == rustshell_common::style::Style::Dock { ui::sc(52) } else { ui::sc(8) }
}
const THUMB: i32 = 96;

// ---------- view modes: details, list, small / medium / large icons, tiles (the folder's "View" menu) ----------
const V_DETAILS: u8 = 0;
const V_LIST: u8 = 1;
const V_SMALL: u8 = 2;
const V_MEDIUM: u8 = 3;
const V_LARGE: u8 = 4;
const V_TILES: u8 = 5;
static VIEW: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
/// While a search shows its hits in the details list, the view the folder had before it; -1 = no search forced one.
static SEARCH_VIEW: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// The sub-items a tile shows beside its name: the type and the size, like Explorer.
static TILE_COLS: [i32; 2] = [1, 2];

fn view_file() -> PathBuf { place_file().with_file_name("view.txt") }
/// The file manager's view, %APPDATA%\rust-explorer\view.txt; details unless the file names another one.
fn view() -> u8 {
    let v = VIEW.load(Relaxed);
    if v != u8::MAX { return v; }
    let v = fs::read_to_string(view_file()).ok().map_or(V_DETAILS, |s| match s.trim() {
        "list" => V_LIST,
        "small" => V_SMALL,
        "medium" => V_MEDIUM,
        "large" => V_LARGE,
        "tiles" => V_TILES,
        _ => V_DETAILS,
    });
    VIEW.store(v, Relaxed);
    v
}
fn set_view(v: u8) {
    VIEW.store(v, Relaxed);
    let name = ["details", "list", "small", "medium", "large", "tiles"][v as usize % 6];
    let f = view_file();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, name);
}

/// The shell's own image lists (16 / 32 / 48 px): the icon views draw straight from them, so no per-icon copying.
const IID_IMAGE_LIST: windows_sys::core::GUID = windows_sys::core::GUID { data1: 0x46EB_5926, data2: 0x582E, data3: 0x4017, data4: [0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50] };
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn shell_il(kind: u32) -> isize {
    let mut p: *mut core::ffi::c_void = ptr::null_mut();
    if SHGetImageList(kind as i32, &IID_IMAGE_LIST, &mut p) < 0 || p.is_null() { return 0; }
    p as isize
}
/// Puts the list into the saved view; `again` lists the rows anew when the layout really changed (not at start-up,
/// where `load` follows right after).
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn apply_view(h: HWND, again: bool) {
    let list = ST.with_borrow(|st| st.list);
    if list.is_null() || desk() { return; }
    let v = view();
    let thumbs = v == V_LARGE;
    THUMBS.store(thumbs, Relaxed);
    ST.with_borrow_mut(|st| st.thumbs = thumbs);
    ui::row_height(list, v == V_DETAILS);
    // the image lists come first: the control takes the icon size of the normal list when the view is set
    match v {
        V_MEDIUM | V_TILES => {
            // the shell's 48 px list, so no icon is copied or resampled: cells that size, a little air around them
            let il = shell_il(SHIL_EXTRALARGE);
            if il != 0 { put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il); }
            // the cell is what gives the name its room: two rows of it and air under, so nothing is stacked on the next icon
            let (cw, ch) = ui::icon_cell(ui::sc(48), 2);
            put(list, LVM_SETICONSPACING, 0, ((ch as isize) << 16) | cw as isize);
        }
        V_LARGE => {
            // the thumbnail list is the normal list again after medium icons borrowed it
            let himl = ST.with_borrow(|st| st.himl);
            put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl);
            let (cw, ch) = ui::icon_cell(ui::sc(THUMB), 2);
            put(list, LVM_SETICONSPACING, 0, ((ch as isize) << 16) | cw as isize);
        }
        V_SMALL => {
            // Explorer's small icons are an icon view over the 16 px list: several columns, the name beside each icon
            let il = shell_il(SHIL_SMALL);
            if il != 0 { put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il); }
            // the cell is one line of name high and as wide as the longest name (ui::small_spacing, after the rows are known)
            put(list, LVM_SETICONSPACING, 0, (((ui::line_h() + ui::sc(10)) as isize) << 16) | ui::sc(200) as isize);
        }
        V_LIST => {
            let il = shell_il(SHIL_SMALL);
            if il != 0 { put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il); }
        }
        _ => {}
    }
    let kind = match v {
        V_SMALL => LV_VIEW_ICON,      // 16 px icons drawn by hand: several columns, the name beside each (see ui::small_draw)
        V_LIST => LV_VIEW_LIST,       // the same icons packed into one column, top to bottom
        V_MEDIUM | V_LARGE => LV_VIEW_ICON,
        V_TILES => LV_VIEW_TILE,
        _ => LV_VIEW_DETAILS,
    };
    put(list, LVM_SETVIEW, kind as usize, 0);
    if v != V_DETAILS { put(list, LVM_ARRANGE, 0, 0); } // 0 = LVA_DEFAULT: the cells of the new view are laid out again
    // the hands-off views paint themselves (details keeps the hand painted rows): give them the palette's colours
    let (bg, fg) = (ui::listbg(), ui::pal().text);
    for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { put(list, msg, 0, if v == V_DETAILS { CLR_NONE } else { bg as isize }); }
    put(list, LVM_SETTEXTCOLOR, 0, if v == V_DETAILS { 0x00FF_FFFF } else { fg as isize });
    if v != V_DETAILS { InvalidateRect(list, ptr::null(), 1); }
    if again && !ui::searching() { reload(h); } // a search keeps its hits: another view is only another way of showing them
    if v == V_TILES {
        // name, type and size under the icon, like Explorer's tiles: the control shows the sub-items it is told about
        // (windows-sys knows the pre-Vista LVTILEVIEWINFO, which has no column list, so the whole struct is spelled here).
        // After the rows, so a re-list does not lay them out again as plain names.
        #[repr(C)]
        struct TileInfo { cb: u32, mask: u32, flags: u32, cx: i32, cy: i32, lines: i32, margin: [i32; 4], cols: *const i32 }
        let mut tv = TileInfo { cb: size_of::<TileInfo>() as u32, mask: 3, flags: 1, cx: 0, cy: 0, lines: 2, margin: [0; 4], cols: TILE_COLS.as_ptr() };
        put(list, LVM_SETTILEVIEWINFO, 0, &mut tv as *mut _ as isize);
        put(list, LVM_ARRANGE, 0, 0);
        InvalidateRect(list, ptr::null(), 1);
    }
    // the rows asked for their pictures while the window was busy listing them: a repaint after this call fills them in
    if thumbs { unsafe { PostMessageW(h, WM_REPAINT, 0, 0) }; }
    thispc::sync(); // This PC hands the list back in the details view, and its page takes over in the tile views
}
const WM_THUMB: u32 = WM_APP + 2; // worker -> UI: wp = Box<(era, row, HBITMAP)>
/// The folder as the list was last given it: its name and its own last-write stamp. A file made there by something other
/// than this window (a compressor, a download, the shell) moves that stamp, and timer 15 asks for the listing again.
thread_local! { static DIR_SEEN: RefCell<Option<(String, Option<std::time::SystemTime>)>> = const { RefCell::new(None) }; }
static GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // bumped on every new listing; stale thumbnails are dropped
static TX: std::sync::OnceLock<std::sync::mpsc::Sender<(u32, usize, PathBuf)>> = std::sync::OnceLock::new();
const WM_GO: u32 = WM_APP + 1; // address bar: Enter (wp 13) / Esc (wp 27)
static EDIT_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static LABEL_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0); // the rename box (only one exists at a time)

/// The Recycle Bin's shell address: the name of its row on the desktop.
const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
/// This PC, Network and Control Panel: the other three shell namespaces the desktop shows as rows, next to the bin, named
/// by their shell addresses the same way. Their names are no files: nothing is deleted, renamed or copied for them.
const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const NET: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
const CP: &str = "::{26EE0668-A00A-44D7-9371-BEB064C98683}";
/// The panel items behind the Network page's two management buttons: 设备和打印机 and 网络和共享中心. Asked of the panel by
/// their own GUIDs, which is what its window shows when either is double clicked there.
const CP_DEVICES: &str = "{A8A91A66-3A7D-4424-8D24-04E180695C7A}";
const CP_NETCENTER: &str = "{8E908FC9-BECC-40F6-915B-F4CA0E70D03D}";
fn is_bin(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == BIN) }
fn is_this_pc(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == THIS_PC) }
fn is_net(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == NET) }
fn is_cp(p: &std::path::Path) -> bool { p.file_name().is_some_and(|n| n == CP) }
/// The Network folder arrives as its address too: from the desktop's own row, Start, or a shortcut.
fn net_addr(t: &str) -> bool {
    let l = t.trim_matches('"').to_lowercase();
    l.contains("f02c1a0d-be21-4350-88b0-7367fc96ef3c") || l == "shell:networkplacesfolder"
}
/// The Control Panel arrives as its address too: from the desktop's own row, Start, or a shortcut.
fn cp_addr(t: &str) -> bool {
    let l = t.trim_matches('"').to_lowercase();
    l.contains("26ee0668-a00a-44d7-9371-beb064c98683") || l == "shell:controlpanelfolder"
}
/// An item under the panel's own root: "::{26EE0668-…}\0\::{4026492F-…}". Inside the panel these pages are drawn by the
/// panel's own view (the status cards of Windows Defender Firewall, the slider of 电源选项), which this program does not
/// host: its window would list the item's rows, and most of those items hold none. Explorer draws the page itself.
fn cp_item_addr(t: &str) -> bool {
    cp_addr(t) && t.to_lowercase().matches("::{").count() > 1
}
/// A row of one of the four shell namespaces: the bin, This PC, Network and Control Panel (they are the row names). Such
/// rows are no files, so they are never selected as paths, renamed, deleted or dragged into.
fn is_ns(name: &str) -> bool { name == BIN || name == THIS_PC || name == NET || name == CP }
/// A folder the shell names by an address instead of a path on a disk: Control Panel and every namespace inside it
/// (所有控制面板项, 字体, 程序和功能, 设备和打印机 …). Its rows are the shell's items, which a worker asks for.
fn addr_view(dir: &std::path::Path) -> bool {
    let s = dir.to_string_lossy();
    s.starts_with("::") && !is_bin(dir) && !is_this_pc(dir) && !is_net(dir)
}
/// A drive root as a row name: "C:\" (the This PC view lists them like folders, the shell refuses to delete or move one).
fn is_drive_root(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 3 && b[1] == b':' && b[2] == b'\\'
}
/// What a drive root reads as: "本地磁盘 (C:)" from the volume label, "本地磁盘 (C:)" when it has none.
fn drive_title(root: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    let letter = root.chars().next().unwrap_or('?');
    let mut label = [0u16; 64];
    let ok = unsafe { GetVolumeInformationW(w(root).as_ptr(), label.as_mut_ptr(), 64, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), 0) };
    let name = if ok != 0 { wstr(label.as_ptr()) } else { String::new() };
    let base = if !name.is_empty() {
        name
    } else if unsafe { GetDriveTypeW(w(root).as_ptr()) } == 2 {
        t!("Съемный диск", "Removable Disk", ja: "リムーバブル ディスク", pt: "Disco removível", zh: "可移动磁盘").to_string()
    } else {
        t!("Локальный диск", "Local Disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘").to_string()
    };
    format!("{base} ({letter}:)")
}
/// The drives of This PC, in letter order: "C:\", "D:\"…
fn drive_roots() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|i| mask & (1 << i) != 0).filter_map(|i| {
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        matches!(unsafe { GetDriveTypeW(w(&root).as_ptr()) }, 2 | 3 | 4).then_some(root)
    }).collect()
}
/// Whether the bin holds anything: 0 not known yet, 1 empty, 2 full.
static BIN_FULL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static BIN_ASKING: AtomicBool = AtomicBool::new(false);
thread_local! { static BIN_SHOWN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) }; }
/// Whether a drive's own bin holds anything, without counting it: one `$I…` / `$R…` entry is enough to know the icon is
/// the full one. `SHQueryRecycleBinW` answers exactly, but on a bin with tens of thousands of items it takes seconds
/// (4.6 s here, 8 GB) — and the desktop asked for it every two seconds, which kept a whole core busy. This is a couple of
/// directory reads: a few microseconds, empty or not.
fn bin_has_items() -> Option<bool> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    let mut looked = false;
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        if unsafe { GetDriveTypeW(w(&root).as_ptr()) } != 3 { continue; } // DRIVE_FIXED: the bin of a removable disk is not shown
        let Ok(users) = std::fs::read_dir(format!("{root}$Recycle.Bin")) else { continue };
        looked = true;
        for u in users.flatten() {
            // the per-user folders; another user's one is locked and is skipped
            let Ok(inner) = std::fs::read_dir(u.path()) else { continue };
            if inner.flatten().any(|e| e.file_name().to_string_lossy().starts_with('$')) { return Some(true); }
        }
    }
    looked.then_some(false)
}
/// The desktop's 2 s timer: the bin icon turns empty / full when its contents change, whoever emptied or filled it.
fn follow_bin(list: HWND) {
    if !BIN_ASKING.swap(true, Relaxed) {
        std::thread::spawn(|| {
            if let Some(full) = bin_has_items() { BIN_FULL.store(if full { 2 } else { 1 }, Relaxed); }
            BIN_ASKING.store(false, Relaxed);
        });
    }
    let now = BIN_FULL.load(Relaxed);
    if now == 0 || BIN_SHOWN.replace(now) == now { return; }
    let i = ST.with_borrow_mut(|st| st.rows.iter_mut().position(|r| r.name == BIN).inspect(|&i| st.rows[i].icon = -1));
    if let Some(i) = i { put(list, LVM_REDRAWITEMS, i, i as isize); }
}
struct Row { name: String, dir: bool, size: u64, sized: bool, time: u64, icon: i32, thumb: i32, hdr: bool } // time: FILETIME ticks; sized: the size is known (folders: only once walked); thumb: -2 not asked, -1 asked, >=0 image-list index

/// Back / forward trail of visited folders (one for the whole window, not per tab).
#[derive(Default)]
struct Hist { v: Vec<PathBuf>, pos: usize }
impl Hist {
    fn visit(&mut self, p: PathBuf) {
        if self.v.get(self.pos) == Some(&p) { return; }
        self.v.truncate(self.pos + usize::from(!self.v.is_empty())); // a new visit drops the forward trail
        self.v.push(p);
        self.pos = self.v.len() - 1;
    }
    fn back(&mut self) -> Option<PathBuf> { if self.pos > 0 { self.pos -= 1; Some(self.v[self.pos].clone()) } else { None } }
    fn forward(&mut self) -> Option<PathBuf> { if self.pos + 1 < self.v.len() { self.pos += 1; Some(self.v[self.pos].clone()) } else { None } }
}

struct State { list: HWND, tab: HWND, edit: HWND, dir: PathBuf, rows: Vec<Row>, thumbs: bool, himl: isize, tabs: Vec<PathBuf>, active: usize, hist: Hist }
thread_local! {
    static ST: RefCell<State> = RefCell::new(State { list: 0 as _, tab: 0 as _, edit: 0 as _, dir: PathBuf::new(), rows: vec![], thumbs: false, himl: 0, tabs: vec![], active: 0, hist: Hist { v: vec![], pos: 0 } });
}
static SORT_COL: AtomicUsize = AtomicUsize::new(0); // 0 name, 1 size, 2 modified
static SORT_ASC: AtomicBool = AtomicBool::new(true);
static SHOW_HIDDEN: AtomicBool = AtomicBool::new(false); // Ctrl+H
static NAV: AtomicBool = AtomicBool::new(false); // loading from the back / forward trail: do not record it again
const WM_NAV: u32 = WM_APP + 3; // wp: 1 back, 2 forward, 3 properties, 4 up (sent from the message loop for Alt+key)
const WM_NAVBUILD: u32 = WM_APP + 13; // the left pane's tree, built after the window is on screen (its icons cost ~330 ms of shell start-up)
const WM_DESKCHANGED: u32 = WM_APP + 9; // something appeared or vanished on the desktop
/// The desktop follows its folders without F5 (#286).
fn watch_desktop(hw: isize) {
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    for dir in sh::desktop_dirs() {
        std::thread::spawn(move || unsafe {
            let c = FindFirstChangeNotificationW(w(&dir.to_string_lossy()).as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME);
            if c == INVALID_HANDLE_VALUE { return; }
            while WaitForSingleObject(c, INFINITE) == 0 {
                PostMessageW(hw as HWND, WM_DESKCHANGED, 0, 0);
                if FindNextChangeNotification(c) == 0 { break; }
            }
        });
    }
}
const WM_DIRSIZE: u32 = WM_APP + 7; // folder-size worker -> UI: wp = Box<(era, folder name, bytes)> (#147)
const WM_SELECT: u32 = WM_APP + 8; // wp = Box<String>: the row to select once the window is up (started with /select)
const WM_JOB: u32 = WM_APP + 5; // jobs.rs worker finished: wp = Box<Option<String>> (the error, if any)
const WM_REPAINT: u32 = WM_APP + 10; // repaint the list once the work that asked for it is done (the rows' images are resolved lazily)

fn row(name: String, m: Option<&fs::Metadata>) -> Row {
    // a folder's size is the bytes below it, which the listing does not say: that walk happens later, when it is shown
    Row { name, dir: m.is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()), sized: m.is_some_and(|m| !m.is_dir()), time: m.map_or(0, |m| m.last_write_time()), icon: -1, thumb: -2, hdr: false }
}

/// Folders first (unless "Folders first" is off in the folder's menu, #162); inside each group by the column (0 name, 1 modified, 2 type, 3 size), ties by name.
/// This PC, the Recycle Bin and Network always come first: they are shell folders, and their "::" addresses would
/// otherwise drop them behind every file in every order (Explorer keeps them on top too).
fn sort_rows(rows: &mut [Row], col: usize, asc: bool) {
    let key = |r: &Row| r.name.rsplit('\\').next().unwrap_or("").to_lowercase();
    let mixed = !desk() && mixed_marker().exists();
    let sheet = |r: &Row| !is_ns(&r.name);
    rows.sort_by(|a, b| {
        let o = match col { 1 => a.time.cmp(&b.time), 2 => type_text(&a.name, a.dir).cmp(&type_text(&b.name, b.dir)), 3 => a.size.cmp(&b.size), _ => key(a).cmp(&key(b)) };
        let dirs = if mixed { std::cmp::Ordering::Equal } else { (!a.dir).cmp(&!b.dir) };
        sheet(a).cmp(&sheet(b)).then(dirs).then(if asc { o } else { o.reverse() }).then_with(|| key(a).cmp(&key(b)))
    });
    // grouped by date: the groups are contiguous (the stable sort keeps the order above inside each one)
    if group_on() { bucket_refresh(); rows.sort_by_cached_key(|r| bucket(r.time)); }
}

// ---------- grouping by date ("Group by date" in the folder's menu): Today, Yesterday, Earlier this week, ... ----------

const DAY: i64 = 864_000_000_000; // FILETIME ticks per day
/// The date headings of "Group by date", in bucket order: shown above the rows of each group.
fn bucket_name(i: usize) -> &'static str {
    [
        t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天"),
        t!("Вчера", "Yesterday", ja: "昨日", pt: "Ontem", zh: "昨天"),
        t!("Ранее на этой неделе", "Earlier this week", ja: "今週", pt: "No início desta semana", zh: "本周早些时候"),
        t!("На прошлой неделе", "Last week", ja: "先週", pt: "Semana passada", zh: "上周"),
        t!("Ранее в этом месяце", "Earlier this month", ja: "今月", pt: "No início deste mês", zh: "本月早些时候"),
        t!("В прошлом месяце", "Last month", ja: "先月", pt: "Mês passado", zh: "上个月"),
        t!("Ранее в этом году", "Earlier this year", ja: "今年", pt: "No início deste ano", zh: "今年早些时候"),
        t!("Давно", "A long time ago", ja: "ずっと前", pt: "Há muito tempo", zh: "很久以前"),
    ][i]
}

thread_local! {
    static BCTX: std::cell::Cell<(i64, i64)> = const { std::cell::Cell::new((0, 0)) }; // (today's local day number, local - UTC in ticks)
}

/// The Network folder as the shell last answered: (shown name, parsing name, icon in the shell's large image list).
/// Asking takes seconds the first time in a process (the network is searched for devices), so a worker does it and the
/// rows here are whatever it brought back, kept fresh while the folder is open.
thread_local! {
    static NET_ROWS: std::cell::RefCell<Vec<(String, String, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}
static NET_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // a worker is asking the shell
static NET_SINCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // when it started (ms), for a stuck one
const WM_NET: u32 = WM_APP + 11; // network worker -> UI: wp = Box<Vec<(String, String, i32)>>
/// A shell address page as the shell last answered: the address it answers for, that page's own name (字体, 程序和功能),
/// and its rows (shown name, parsing name, icon in the shell's large image list, folder). Control Panel is one of these
/// pages (its 44 items), and so is every namespace inside it — without this a double click on 字体 or 程序和功能 landed in
/// a window of this program with nothing in it: the address is no folder on a disk. It only changes when software is
/// installed or removed, so one look per page per process is enough (a refresh asks again).
thread_local! {
    /// The PIDLs of pages the shell will not parse back from their address (字体 has none): activate() leaves them here, so a
/// read, a refresh or coming back to the page all list it from the item itself.
static NS_PIDL: std::cell::RefCell<Vec<(String, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };

static NS_ROWS: std::cell::RefCell<(String, String, Vec<(String, String, i32, bool, Vec<u8>)>)> = const { std::cell::RefCell::new((String::new(), String::new(), Vec::new())) };
}
static NS_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // a worker is asking the shell
static NS_SINCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // when it started (ms), for a stuck one
static NS_PEND: std::sync::Mutex<String> = std::sync::Mutex::new(String::new()); // the page a worker is asking for
const WM_NS: u32 = WM_APP + 12; // address-page worker -> UI: wp = Box<(address, name, Vec<(String, String, i32, bool, Vec<u8>)>)>
const WM_PAIRED: u32 = WM_APP + 14; // a --pane window -> the window that started it: lp = its HWND (the side-by-side view)
const WM_PAIRTOGGLE: u32 = WM_APP + 15; // the message loop -> the window: Ctrl+Shift+D, side-by-side on / off

fn mixed_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer").join("folders-mixed") }
fn group_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\group-by-date") }
static THUMBS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // thumbnail view: no headings
fn group_on() -> bool { !desk() && view() == V_DETAILS && !THUMBS.load(Relaxed) && group_marker().exists() }

/// Takes "now" and the time zone offset once, so bucket() is plain arithmetic while a folder is sorted and painted.
fn bucket_refresh() {
    use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100) as i64) + 116_444_736_000_000_000;
    let (utc, mut local) = (FILETIME { dwLowDateTime: now as u32, dwHighDateTime: (now >> 32) as u32 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
    let off = if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0 { ((local.dwHighDateTime as i64) << 32 | local.dwLowDateTime as i64) - now } else { 0 };
    BCTX.set(((now + off) / DAY, off));
}

/// Index into BUCKETS of a FILETIME (UTC ticks).
fn bucket(time: u64) -> i32 {
    let (today, off) = BCTX.get();
    match today - (time as i64 + off) / DAY {
        i64::MIN..=0 => 0,
        1 => 1,
        2..=6 => 2,
        7..=13 => 3,
        14..=29 => 4,
        30..=59 => 5,
        60..=364 => 6,
        _ => 7,
    }
}

/// A heading row ("Today", ...) before the first row of each date group. Its name starts with '?', which no file can have.
fn add_headers(rows: &mut Vec<Row>) {
    if !group_on() { return; }
    bucket_refresh();
    let mut out = Vec::with_capacity(rows.len() + 8);
    let mut last = -1;
    for r in rows.drain(..) {
        let b = bucket(r.time);
        if b != last {
            last = b;
            out.push(Row { name: format!("?{}", bucket_name(b as usize)), dir: false, size: 0, sized: false, time: 0, icon: -1, thumb: -1, hdr: true });
        }
        out.push(r);
    }
    *rows = out;
}

/// Explorer's "Type" column in short form: "File folder", "TXT file", "File".
fn type_text(name: &str, dir: bool) -> String {
    if is_drive_root(name) { return t!("Локальный диск", "Local Disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘").into(); }
    if dir { return t!("Папка с файлами", "File folder", ja: "ファイル フォルダー", pt: "Pasta de arquivos", zh: "文件夹").into(); }
    let file = name.rsplit('\\').next().unwrap_or(name);
    match file.rsplit_once('.') { Some((stem, e)) if !stem.is_empty() && !e.is_empty() => tf!("Файл {}", "{} file", ja: "{} ファイル", pt: "Arquivo {}", zh: "{} 文件", e.to_uppercase()), _ => t!("Файл", "File", ja: "ファイル", pt: "Arquivo", zh: "文件").into() }
}

/// Explorer shows file sizes in KB; the bigger ones read better in MB / GB.
fn size_text(b: u64) -> String {
    const MB: u64 = 1 << 20;
    if b < MB { format!("{} KB", b.div_ceil(1024)) } else if b < 1 << 30 { format!("{:.1} MB", b as f64 / MB as f64) } else { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) }
}

fn date_text(ft: u64) -> String {
    use windows_sys::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    if ft == 0 { return String::new(); }
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        if FileTimeToSystemTime(&f, &mut u) == 0 || SystemTimeToTzSpecificLocalTime(ptr::null(), &u, &mut l) == 0 { return String::new(); }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute)
    }
}

/// Our own tools installed by the launcher (photoview, wiztree): the exe in Program Files, None when not installed.
fn tool(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env::var_os("ProgramFiles")?).join(name).join(format!("{name}.exe"));
    p.is_file().then_some(p)
}

/// Same list as photoview's EXTS.
/// Windows' "single-click to open an item" folder option (#139): a click opens, a click on empty space goes up.
fn single_click() -> bool {
    let mut f: SHELLFLAGSTATE = unsafe { std::mem::zeroed() };
    unsafe { SHGetSettings(&mut f, SSF_DOUBLECLICKINWEBVIEW) };
    f._bitfield & 0x20 == 0 // fDoubleClickInWebView, the 6th flag
}

fn is_pic(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif"].contains(&e.to_ascii_lowercase().as_str()))
}

fn properties(path: &PathBuf) {
    let (f, v) = (w(&path.to_string_lossy()), w("properties"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = 0x0C; // SEE_MASK_INVOKEIDLIST
    sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.nShow = SW_SHOW;
    unsafe { ShellExecuteExW(&mut sei) };
}

/// New folder / new empty file with a free name ("New folder", "New folder (2)", ...); returns the name it got.
fn new_entry(dir: &PathBuf, base: &str, folder: bool) -> Option<String> {
    if zipx::split_zip(dir).is_some() { return None; }
    let (stem, ext) = match base.rsplit_once('.') { Some((s, e)) if !folder => (s.to_string(), format!(".{e}")), _ => (base.to_string(), String::new()) };
    let path = (1..).map(|n| dir.join(if n == 1 { base.to_string() } else { format!("{stem} ({n}){ext}") })).find(|p| !p.exists());
    let p = path?;
    if folder { fs::create_dir(&p) } else { fs::File::create(&p).map(drop) }.ok()?;
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// After the reload that shows it: selects the new entry `name` and opens the name box on it, as Explorer does.
fn rename_new(name: Option<String>) {
    let Some(name) = name else { return };
    select_row(&name);
    let (list, i) = ST.with_borrow(|st| (st.list, st.rows.iter().position(|r| r.name.eq_ignore_ascii_case(&name))));
    if let Some(i) = i { unsafe { edit_label(list, i) }; }
}

/// Pastes what is on the system clipboard (files copied or cut here or in any other file manager).
/// Copies and moves to another drive run in our own copier (jobs.rs: parallel on SSDs, unbuffered for big files); moves on the
/// same drive (a rename), shell items, and folders that need elevation go through the shell.
fn paste(h: HWND, dir: &PathBuf) {
    if zipx::split_zip(dir).is_some() { return; } // an archive is read-only here
    let Some((paths, cut)) = sh::clip_get() else { return };
    let Some(paths) = clash::settle(h, paths, dir) else { return }; // "replace, or keep both?"
    if paths.is_empty() { return; }
    let fast = jobs::can_fast_copy(&paths, dir) && !(cut && paths.iter().all(|p| jobs::same_volume(p, dir))) && jobs::writable(dir);
    if fast && !jobs::busy() {
        jobs::copy(h as isize, paths, dir.clone(), cut);
    } else {
        let _ = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, &paths, dir);
    }
    if cut { sh::clip_clear(); }
}

const MENU_ZIP: u32 = 0x9001;
const MENU_EXTRACT: u32 = 0x9002;
const MENU_PIN: u32 = 0x9003;
const MENU_RENAME: u32 = 0x9004;
const MENU_CMD: u32 = 0x9005;
const MENU_WALLPAPER: u32 = 0x9006; // Windows' "Set as desktop background" leads here instead
// the menu rust-explorer builds itself when the shell one cannot be had (a sick extension): the same commands, no deadlock
const MENU_OPEN: u32 = 0x9007;
const MENU_OPENAS: u32 = 0x9008;
const MENU_COPYPATH: u32 = 0x9009;
const MENU_DELETE: u32 = 0x900A;
const MENU_PROPS: u32 = 0x900B;

/// True while the window shows the inside of a .zip: read-only, its rows are no files on disk.
fn in_zip() -> bool { zipx::split_zip(&cur_dir()).is_some() }

fn warn(h: HWND, text: &str) {
    unsafe { MessageBoxW(h, w(text).as_ptr(), w("RustShell Explorer").as_ptr(), MB_ICONWARNING) };
}

/// (archive, archive paths) when every one of `paths` is something inside one and the same .zip.
fn zip_names(paths: &[PathBuf]) -> Option<(PathBuf, Vec<String>)> {
    let mut arc = None;
    let mut names = vec![];
    for p in paths {
        let (a, inner) = zipx::split_zip(p).filter(|(_, i)| !i.is_empty())?;
        if arc.get_or_insert_with(|| a.clone()) != &a { return None; }
        names.push(inner);
    }
    Some((arc?, names))
}

/// Things from an archive as real files in a temp folder: the clipboard, drag and "open with" need files on disk. One path per name.
/// Folders of earlier days are cleaned up here.
fn materialize(arc: &Path, names: &[String]) -> Result<Vec<PathBuf>, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("RustShell-zip");
    for e in fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(86_400)) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    let out = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
    zipx::extract_some(arc, names, &out)?;
    Ok(names.iter().map(|n| out.join(n.rsplit('/').next().unwrap_or(n))).collect())
}

/// `paths` as files on disk: unchanged, or taken out of the archive they are in first.
fn real_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    match zip_names(paths) {
        Some((arc, names)) => materialize(&arc, &names),
        None => Ok(paths.to_vec()),
    }
}

/// Enter / double click on a row.
unsafe fn activate(h: HWND, p: PathBuf, is_dir: bool) {
    // a row of Network: a whole shell item (a computer, a printer, a media player), opened by its parsing name. A
    // computer's name is an ordinary UNC path, so it opens in this window; anything else goes to the shell.
    if p.parent().is_some_and(is_net) {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(parse) = NET_ROWS.with_borrow(|m| m.iter().find(|(n, _, _)| *n == name).map(|(_, q, _)| q.clone())) {
            if parse.starts_with(r"\\") { load(h, PathBuf::from(parse)); } else { sh::open_parse(h as *mut std::ffi::c_void, &parse); }
        }
        return;
    }
    // a row of an address page — Control Panel's items (系统, 程序和功能, 设备管理器) and the items of a namespace inside it
    // (字体's fonts, 程序和功能's programs): a shell item, opened by its parsing name through the shell. A folder among them
    // comes back here as its own address page (字体, 程序和功能), which this program then lists
    if p.parent().is_some_and(addr_view) {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = p.parent().unwrap_or_else(|| std::path::Path::new("")).to_path_buf();
        let parse = ns_parse(&dir, &name);
        let pidl = ns_pidl(&dir, &name);
        // a folder among them is a page this program can list itself — but only when the shell really has items in it: of the
        // panel's 44 items most say "folder" and hold nothing (系统, 电源选项, 网络和共享中心, 防火墙 …), and hosting those as an
        // empty page is exactly the empty window this program used to show. So the page is read first, and an item that comes
        // back empty is handed to the shell, which opens the applet (or its dialog) the way Explorer does
        if ns_folder(&dir, &name) {
            let addr = parse.clone().unwrap_or_else(|| format!("{}\\{}", dir.display(), name));
            ui::set_note(Some(t!("Открываю…", "Opening…", ja: "開いています…", pt: "Abrindo…", zh: "正在打开…").to_string()));
            unsafe { ui::status_dirty(h) };
            let found = ns_probe(&addr, pidl.as_deref());
            ui::set_note(None);
            unsafe { ui::status_dirty(h) };
            if let Some((page, rows)) = found {
                if let Some(pidl) = pidl.clone() {
                    NS_PIDL.with_borrow_mut(|m| { m.retain(|(a, _)| *a != addr); m.push((addr.clone(), pidl)); });
                }
                NS_ROWS.with_borrow_mut(|(k, n, m)| { *k = addr.clone(); *n = page; *m = rows; });
                load(h, PathBuf::from(addr));
                return;
            }
        }
        // A page with nothing in it, or an item that is no page at all (声音, 日期和时间, 设备管理器): Windows itself opens it.
        // First the command the item's own CLSID registers (a .cpl through rundll32, colorcpl.exe, an MMC console) — that is
        // the dialog a double click in Explorer brings up — then the .cpl such a vendor applet lives in, and failing both
        // Explorer, which draws the panel page itself. 系统 has no page left in Windows 11: its applet is gone, and the shell
        // shows 设置 > 系统 > 关于 for it, so that is what opens.
        let addr = parse.clone().unwrap_or_else(|| format!("{}\\{}", dir.display(), name));
        let folder = ns_folder(&dir, &name);
        let upper = addr.to_uppercase();
        // 任务栏和导航 and 文件资源管理器选项 are only front doors in this build of Windows: both registered commands end in the
        // 设置 app (rundll32 shell32.dll,Options_RunDLL 0 and 1, which start and quit without a window of their own), and 设置
        // is a UWP app that cannot come up while this program is the shell — its process starts and never gets a window.
        // Running the command would therefore be a click with no answer, so the click says what happened instead.
        // 任务栏和导航 and 文件资源管理器选项 are only front doors in this build of Windows: both registered commands end in the
        // 设置 app, which is a UWP app that cannot come up while this program is the shell. RustShell answers both with pages
        // and menus of its own instead of a click that goes nowhere.
        if upper.contains("0DF44EAA-FF21-4412-828E-260A8728E7F1") {
            if let Some(exe) = tool("rust-settings") {
                let _ = std::process::Command::new(exe).arg("taskbar").spawn();
                return;
            }
        }
        if upper.contains("6DFD7C5C-2451-11D3-A299-00C04F8EF6AF") {
            warn(h, &t!("Пункт «Параметры проводника» разложен по меню: открытие двойным щелчком — по оболочке, папки сверху — в «Сортировке», скрытые элементы — по Ctrl+H.",
                "Explorer's own options live in the menus here: folders first sits in Sort, hidden items is Ctrl+H, and the view is the View menu.",
                ja: "エクスプローラーのオプションは各メニューにあります。フォルダーを先頭に表示は「並べ替え」、隠しファイルは Ctrl+H、表示は「表示」メニューです。",
                pt: "As opções do Explorador estão nos menus: pastas primeiro em Classificar, itens ocultos em Ctrl+H, a vista em Exibir.",
                zh: "「文件资源管理器选项」里的开关在 RustShell 里各有位置：文件夹优先在「排序」菜单里，隐藏的项目按 Ctrl+H，视图方式在「查看」菜单里。").to_string());
            return;
        }
        if !folder {
            if let Some(cmd) = last_guid(&addr).and_then(|g| clsid_open_cmd(&g)) {
                if run_cmdline(&expand_env(&cmd)) { return; }
            }
            if cpl_open(&name) { return; }
        } else if upper.contains("BB06C0E4-D293-4F75-8A90-CB05B6477EEE") {
            open_system_properties(); // 系统: Windows' own 系统属性 sheet, which is what this item stands for here
            return;
        }
        if !folder { return; } // an applet nothing can start: silence beats Explorer falling back to 文档
        if addr.starts_with("::") { explorer_open(&addr); return; }
        match pidl {
            Some(pidl) => { sh::open_pidl(h as *mut std::ffi::c_void, &pidl); }
            None => { if let Some(parse) = parse { sh::open_parse(h as *mut std::ffi::c_void, &parse); } }
        }
        return;
    }
    // a file inside a zip: a real copy in the temp folder first
    let p = match zip_names(std::slice::from_ref(&p)) {
        Some((arc, names)) if !is_dir => match materialize(&arc, &names) {
            Ok(mut v) => v.remove(0),
            Err(e) => return warn(h, &e),
        },
        _ => p,
    };
    if is_bin(&p) { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg("--bin").spawn(); }
    else if is_this_pc(&p) { // This PC is ours to show: a new window of this program, its drives listed (Explorer never comes up)
        let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(THIS_PC).spawn();
    }
    else if is_net(&p) { // Network is ours to show too: a window of this program on the shell's Network folder
        if desk() { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(NET).spawn(); }
        else { load(h, p) }
    }
    else if is_cp(&p) { // Control Panel is ours too: a window of this program on the shell's panel
        if desk() { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(CP).spawn(); }
        else { load(h, p) }
    }
    else if is_dir && desk() { let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(p).spawn(); }
    else if is_dir { load(h, p) }
    else if sh::is_portable(&p) { let _ = sh::open_portable(h, &p); } // a file on a phone: the shell copies it out and opens it
    else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && p.is_file() { load(h, p) } // a zip opens like a folder; "Extract here" is in its menu
    else if let Some(exe) = tool("photoview").filter(|_| is_pic(&p)) { let _ = std::process::Command::new(exe).arg(&p).spawn(); }
    else {
        // like Explorer: the exe starts in its own folder (games look for files next to it)
        let dir = p.parent().map(|d| w(&d.to_string_lossy()));
        let before = sh::top_windows();
        unsafe { ShellExecuteW(h, ptr::null(), w(&p.to_string_lossy()).as_ptr(), ptr::null(), dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()), SW_SHOWNORMAL) };
        // an unassociated file makes Windows show its "How do you want to open this file?" chooser, which lands partly off
        // screen without Explorer as the shell (#191): pull it back in, as the context menu's own dialogs already are
        sh::keep_on_screen(before);
    }
}

/// The menu for rows inside a zip. They are no shell items, so this is a small menu of our own.
fn zip_menu(h: HWND, paths: &[PathBuf]) {
    let id = unsafe {
        let m = CreatePopupMenu();
        let items = [
            (1usize, t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开")),
            (2, t!("Копировать", "Copy", ja: "コピー", pt: "Copiar", zh: "复制")),
            (3, t!("Извлечь сюда", "Extract here", ja: "ここに展開", pt: "Extrair aqui", zh: "解压到此处")),
        ];
        for (i, lbl) in items { AppendMenuW(m, MF_STRING, i, w(lbl).as_ptr()); }
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
        DestroyMenu(m);
        id
    };
    let Some((arc, names)) = zip_names(paths) else { return };
    match id {
        1 => if let [p] = paths {
            let is_dir = ST.with_borrow(|st| st.rows.iter().any(|r| r.dir && st.dir.join(&r.name) == *p));
            unsafe { activate(h, p.clone(), is_dir) };
        },
        2 => match materialize(&arc, &names) {
            Ok(v) => { let _ = sh::clip_set(h, &v, false); }
            Err(e) => warn(h, &e),
        },
        3 => {
            // next to the archive, in a new folder named after it; no progress yet (shortcut: fire and forget)
            let (Some(parent), Some(stem)) = (arc.parent(), arc.file_stem()) else { return };
            let out = jobs::free_name(parent, &stem.to_string_lossy(), true);
            std::thread::spawn(move || _ = zipx::extract_some(&arc, &names, &out));
        }
        _ => {}
    }
}

/// Opens a command prompt in `dir`.
fn open_cmd(dir: &Path) {
    let comspec = env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
    let _ = std::process::Command::new(comspec).current_dir(dir).spawn();
}


/// Whether the shell's own menu can be built here: 0 unknown, 1 yes, 2 it hangs. Asked apart for folders and for
/// files, because the handler that hangs may only do so for one of them; a "no" is tried again after five minutes.
static SHELL_FOLDER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static SHELL_FILE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static SHELL_CHECKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn shell_menu_ok(h: HWND, paths: &[PathBuf]) -> bool {
    let state = if paths.iter().all(|p| p.is_dir()) { &SHELL_FOLDER } else { &SHELL_FILE };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    match state.load(Relaxed) {
        1 => return true,
        2 if now.saturating_sub(SHELL_CHECKED.load(Relaxed)) < 300 => return false,
        _ => {}
    }
    let ok = sh::menu_usable(h, paths);
    state.store(if ok { 1 } else { 2 }, Relaxed);
    SHELL_CHECKED.store(now, Relaxed);
    ok
}
/// The shell menu for the selection, with our "Compress to ZIP" / "Extract here" on top.
fn item_menu(h: HWND, dir: &Path, paths: &[PathBuf]) {
    // Network's rows are devices the shell discovered: their menu is the shell's own for that device (打开 / 查看正在打印
    // 的内容 / 删除设备 / 属性), exactly as Explorer shows it. Our own menu, with nothing that writes, is the fallback.
    if is_net(dir) || addr_view(dir) {
        // an address page's items are handed to the shell by the PIDL kept with the row: their parsing name often does not
        // parse back (字体), and that menu is the only menu these items have (install, uninstall, open font settings)
        let pidls: Vec<Vec<u8>> = if addr_view(dir) {
            paths.iter().filter_map(|p| { let name = p.file_name()?.to_string_lossy().into_owned(); ns_pidl(dir, &name) }).collect()
        } else { vec![] };
        let targets: Vec<PathBuf> = if pidls.len() == paths.len() { vec![] } else {
            paths.iter().filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                ns_parse(dir, &name)
            }).filter(|q| !q.is_empty()).map(PathBuf::from).collect()
        };
        if !pidls.is_empty() || !targets.is_empty() {
            // a device's own menu has no 打开, so ours is put on top; a Control Panel item's menu already has one
            let open: &[(u32, &str)] = if is_net(dir) { &[(MENU_OPEN, t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开"))] } else { &[] };
            let wait = unsafe { SetCursor(LoadCursorW(0 as _, IDC_WAIT)) }; // a device's menu costs the shell one look
            let picked = if !pidls.is_empty() { sh::show_pidls(h, &pidls, open) } else { sh::show(h, &targets, open) };
            unsafe { SetCursor(wait) };
            match picked {
                Ok(Some(MENU_OPEN)) => { if let Some(p) = paths.first() { unsafe { activate(h, p.clone(), true) } }; return; }
                Ok(_) => return,
                Err(_) => {}
            }
        }
        let _ = unsafe { own_menu(h, paths, &[], true) };
        return;
    }
    let mut extra = vec![
        (MENU_CMD, t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符")),
        (MENU_ZIP, t!("Сжать в ZIP", "Compress to ZIP", ja: "ZIP に圧縮", pt: "Compactar em ZIP", zh: "压缩为 ZIP")),
    ];
    if paths.iter().all(|p| p.is_file() && jobs::is_archive(p)) {
        extra.insert(0, (MENU_EXTRACT, t!("Извлечь сюда", "Extract here", ja: "ここに展開", pt: "Extrair aqui", zh: "解压到此处")));
    }
    // the shell menu has no Rename here (it needs the shell's own folder view to answer it): the same edit box as F2
    if paths.len() == 1 { extra.push((MENU_RENAME, t!("Переименовать", "Rename", ja: "名前の変更", pt: "Renomear", zh: "重命名"))); }
    if let [p] = paths {
        if p.is_dir() {
            let pinned = ui::pins().contains(p);
            extra.push((MENU_PIN, if pinned { t!("Открепить от быстрого доступа", "Unpin from Quick access", ja: "クイック アクセスからピン留めを解除", pt: "Desafixar do Acesso rápido", zh: "从快速访问取消固定") } else { t!("Закрепить в быстром доступе", "Pin to Quick access", ja: "クイック アクセスにピン留め", pt: "Fixar no Acesso rápido", zh: "固定到快速访问") }));
        }
    }
    // the shell menu is tried on a throwaway thread first: one extension that never answers must not freeze us
    let usable = shell_menu_ok(h, paths);
    let picked = if usable {
        match sh::show(h, paths, if jobs::busy() { &[] } else { &extra }) {
            Ok(v) => v,
            // the shell refused this item (a path it cannot parse, a handler that failed): never a silent right click
            Err(_) => unsafe { own_menu(h, paths, &extra, false) },
        }
    } else {
        unsafe { own_menu(h, paths, &extra, false) }
    };
    match picked {
        Some(MENU_CMD) => open_cmd(match paths { [p] if p.is_dir() => p.as_path(), _ => dir }),
        Some(MENU_PIN) => ui::toggle_pin(&paths[0]),
        Some(MENU_RENAME) => unsafe {
            let (list, ..) = selected();
            let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
            if i >= 0 {
                edit_label(list, i as usize);
            }
        },
        Some(MENU_ZIP) => {
            let base = if paths.len() == 1 { paths[0].file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { dir.file_name().map_or("Archive".into(), |n| n.to_string_lossy().into_owned()) };
            let dest = jobs::free_name(dir, &format!("{base}.zip"), false);
            jobs::zip(h as isize, paths.to_vec(), dest);
        }
        Some(MENU_EXTRACT) => _ = jobs::extract(h as isize, paths.to_vec(), dir.to_path_buf()),
        Some(MENU_WALLPAPER) => set_wallpaper(&paths[0]),
        Some(MENU_OPEN) => { for p in paths { unsafe { activate(h, p.clone(), p.is_dir()) }; } reload(h) },
        Some(MENU_OPENAS) => open_with(&paths[0]),
        Some(MENU_COPYPATH) => sh::copy_text(&paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join("\r\n")),
        Some(MENU_DELETE) => { if sh::fileop(h, sh::Op::Delete, paths, &dir.to_path_buf()).is_ok() { reload(h); } },
        Some(MENU_PROPS) => properties(&paths[0].clone()),
        _ => reload(h),
    }
}

/// The menu shown when the shell's own cannot be built (an extension that never answers): the commands people
/// actually use, painted like the folder menu, plus whatever this app adds to the shell's menu.
#[allow(unsafe_op_in_unsafe_fn)]
/// bare: a row of Network. A device is not a file, so nothing that writes (open with / delete) is offered.
unsafe fn own_menu(h: HWND, paths: &[PathBuf], extra: &[(u32, &str)], bare: bool) -> Option<u32> {
    let m = CreatePopupMenu();
    let one = paths.len() == 1;
    menu::item(m, MENU_OPEN as usize, "\u{E8E5}", t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开"), false);
    if one && !bare && paths[0].is_file() {
        menu::item(m, MENU_OPENAS as usize, "\u{E8E5}", t!("Открыть с помощью", "Open with", ja: "プログラムから開く", pt: "Abrir com", zh: "打开方式"), false);
    }
    menu::sep(m);
    menu::item(m, MENU_COPYPATH as usize, "\u{E8C8}", t!("Копировать как путь", "Copy as path", ja: "パスをコピー", pt: "Copiar como caminho", zh: "复制为路径"), false);
    for (id, label) in extra {
        let glyph = match *id { MENU_CMD => "\u{E756}", MENU_RENAME => "\u{E8AC}", _ => "\u{E8A5}" };
        menu::item(m, *id as usize, glyph, label, false);
    }
    if !bare { menu::item(m, MENU_DELETE as usize, "\u{E74D}", t!("Удалить", "Delete", ja: "削除", pt: "Excluir", zh: "删除"), false); }
    menu::sep(m);
    if !bare { menu::item(m, MENU_PROPS as usize, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性"), false); }
    match menu::track(h, m) { 0 => None, id => Some(id as u32) }
}

/// "Open with" the way the shell dialog does it.
fn open_with(p: &Path) {
    let _ = Command::new(sys32("rundll32.exe")).arg("shell32.dll,OpenAs_RunDLL").arg(p).spawn();
}

/// A picture the desktop can show as its wallpaper.
fn is_picture(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "ico" | "jfif" | "avif"))
}

/// Windows' own "Set as desktop background" only writes Explorer's wallpaper, so a RustShell desktop never sees it. This does
/// what the desktop reads: the WallPaper value for the next sign-in and the BMP it paints, then a repaint right away.
fn set_wallpaper(p: &Path) {
    let path: Vec<u16> = p.to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe {
        // the value and the SPI_SETDESKWALLPAPER broadcast other shell parts expect (+ our desktop's own follow)
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, path.as_ptr() as *mut _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
    rustshell_common::wallpaper::bmp(true); // the BMP this desktop paints
    reload_wall();
    WALL_STAMP.replace(Some(rustshell_common::wallpaper::stamp())); // the 2 s check has nothing left to do
    unsafe {
        let d = FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr());
        if d.is_null() { return; }
        InvalidateRect(d, ptr::null(), 1);
        let list = FindWindowExW(d, ptr::null_mut(), w("SHELLDLL_DefView").as_ptr(), ptr::null());
        if !list.is_null() { InvalidateRect(list, ptr::null(), 1); }
    }
}

/// "Hide desktop icons" is a marker file, so it survives restarts.
fn icons_marker() -> PathBuf { PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"RustShell\desktop-icons-hidden.txt") }
fn small_marker() -> PathBuf { icons_marker().with_file_name("small-icons") }
fn desktop_scale_file() -> PathBuf { icons_marker().with_file_name("desktop-scale.txt") }
fn desktop_scale() -> u32 {
    fs::read_to_string(desktop_scale_file()).ok().and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|v| [75, 85, 100, 125].contains(v))
        .unwrap_or(if small_marker().exists() { 75 } else { 100 })
}
/// Fit one more usable row when the remaining desktop height is nearly a full icon cell.
fn desktop_row_spacing(height: i32, desired: i32) -> i32 {
    if height <= 0 || desired <= 0 { return desired; }
    let rows = (height + desired - 1) / desired;
    let fitted = height / rows;
    if fitted * 5 >= desired * 4 { fitted } else { desired }
}
fn set_desktop_spacing(list: HWND) -> bool {
    let scale = desktop_scale() as i32;
    // 100 rather than 96: the name sits 4 px lower than the control would put it (DESK_TEXT_DROP), so the cell has to be those
    // pixels taller or a two-line name runs into the next row's icon
    let (cx, desired_cy) = ((88 * scale + 50) / 100, (100 * scale + 50) / 100);
    // the list spans every monitor (#125): rows are fitted to the primary monitor's free height, where desk::Grid starts
    let height = (unsafe { GetSystemMetrics(SM_CYSCREEN) }) - desk_top() - desk_bottom();
    let cy = desktop_row_spacing(height, ui::sc(desired_cy));
    let want = ((cy as isize) << 16) | ui::sc(cx) as isize;
    if put(list, LVM_GETITEMSPACING, 0, 0) == want { return false; }
    put(list, LVM_SETICONSPACING, 0, want);
    true
}
thread_local! {
    static DESK_IL: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static DESK_FONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static DESK_ICON_MAP: std::cell::RefCell<std::collections::HashMap<i32, i32>> = std::cell::RefCell::new(std::collections::HashMap::new());
}
/// Resize an icon from the shell's system list into the desktop's chosen image list.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn desktop_icon(system_index: i32) -> i32 {
    if system_index < 0 { return I_IMAGENONE; }
    if let Some(index) = DESK_ICON_MAP.with_borrow(|map| map.get(&system_index).copied()) { return index; }
    let px = ui::sc((32 * desktop_scale() as i32 + 50) / 100).max(1);
    // the macOS theme's own picture for this kind of thing, when the set has one (see icons::learn_path)
    if let Some(h) = icons::icon_at(system_index, px) {
        let index = ImageList_ReplaceIcon(DESK_IL.get() as _, -1, h);
        if index >= 0 { DESK_ICON_MAP.with_borrow_mut(|map| { map.insert(system_index, index); }); }
        return index;
    }
    let mut fi: SHFILEINFOW = std::mem::zeroed();
    let source = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
    let icon = ImageList_GetIcon(source as _, system_index, ILD_NORMAL as u32);
    if icon.is_null() { return I_IMAGENONE; }
    let resized = CopyImage(icon as _, IMAGE_ICON, px, px, 0) as HICON;
    let index = ImageList_ReplaceIcon(DESK_IL.get() as _, -1, if resized.is_null() { icon } else { resized });
    if !resized.is_null() { DestroyIcon(resized); }
    DestroyIcon(icon);
    if index >= 0 { DESK_ICON_MAP.with_borrow_mut(|map| { map.insert(system_index, index); }); }
    index
}
/// The face the desktop's names are drawn with: the one picked in Settings, else the shell's own.
fn desk_face() -> String {
    let f = rustshell_common::style::desk_face();
    if f.is_empty() { ui::ui_face().to_string() } else { f }
}

/// The pixel height that `pt` points come to at the current scale: 96 dpi is the pixel the sizes are written against.
fn desk_pt_px(pt: i32, scale: i32) -> i32 {
    ui::sc(((pt * 4 + 1) / 3 * scale + 50) / 100).max(1)
}

/// Change desktop icons, labels, and grid spacing together. The regular file manager keeps its own scale.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn apply_icon_size(list: HWND) {
    let scale = desktop_scale() as i32;
    let px = ui::sc((32 * scale + 50) / 100).max(1);
    let il = ImageList_Create(px, px, ILC_COLOR32 | ILC_MASK, 64, 64);
    if il == 0 { return; }
    let old = DESK_IL.replace(il as isize);
    DESK_ICON_MAP.with_borrow_mut(|map| map.clear());
    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il as isize);
    if old != 0 { ImageList_Destroy(old as _); }
    set_desktop_spacing(list);
    let face = desk_face();
    // quality 5 is ClearType: subpixel antialiasing off whatever the system font smoothing is set to, which is what makes
    // a 10 pt name on a wallpaper readable — the grayscale quality this used before it left the strokes hard-edged
    let font = windows_sys::Win32::Graphics::Gdi::CreateFontW(-desk_pt_px(rustshell_common::style::desk_pt(), scale), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w(&face).as_ptr());
    put(list, WM_SETFONT, font as usize, 1);
    let old_font = DESK_FONT.replace(font as isize);
    if old_font != 0 { windows_sys::Win32::Graphics::Gdi::DeleteObject(old_font as _); }
    FACE_ON.with_borrow_mut(|c| *c = face);
    PT_ON.with(|c| c.set(rustshell_common::style::desk_pt()));
}

thread_local! {
    static FACE_ON: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static PT_ON: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// True when Settings holds a face or a size the desktop has not taken on yet.
fn desk_font_stale() -> bool {
    (FACE_ON.with_borrow(|f| *f != desk_face())) || PT_ON.with(|c| c.get() != rustshell_common::style::desk_pt())
}
fn icons_hidden() -> bool { icons_marker().exists() }
fn set_icons_hidden(hide: bool) {
    let m = icons_marker();
    if hide { if let Some(d) = m.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&m, "1"); } else { let _ = fs::remove_file(&m); }
    let list = ST.with_borrow(|st| st.list);
    deskmag::cancel(); // its copy and name hang over the cells that are going away
    unsafe { ShowWindow(list, if hide { SW_HIDE } else { SW_SHOW }) };
}

/// A program in System32, by name.
fn sys32(exe: &str) -> PathBuf {
    let root = env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    root.join("System32").join(exe)
}

/// The whole address of a control panel item as it opens, shown by Windows itself: a window of explorer.exe on that address.
/// A control panel page (电源选项 and its like) is drawn by shell32's own panel view, which this program does not host: it
/// lists files. Handing the address to Explorer is what shows the applet as Windows shows it — never an empty window.
fn explorer_open(addr: &str) {
    let exe = env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("explorer.exe");
    let _ = Command::new(exe).arg(addr).spawn();
}

/// The last shell GUID in an address: a control panel item's own CLSID ("::{26EE0668-…}\0\::{025A5937-…}").
fn last_guid(addr: &str) -> Option<String> {
    let end = addr.rfind('}')?;
    let start = addr[..end].rfind('{')?;
    Some(addr[start..=end].to_string())
}

/// The command Windows runs for that CLSID's "打开" (HKCR\CLSID\{…}\Shell\Open\Command): what a double click on the applet
/// ends up starting — colorcpl.exe for 颜色管理, rundll32 shell32.dll,Control_RunDLL mmsys.cpl for 声音.
fn clsid_open_cmd(guid: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
    let sub = format!("CLSID\\{guid}\\Shell\\Open\\Command");
    let (sw, key) = (w(&sub), w(""));
    unsafe {
        let mut buf = [0u16; 2048];
        let mut cb = (buf.len() * 2) as u32;
        let st = RegGetValueW(HKEY_CLASSES_ROOT, PCWSTR(sw.as_ptr()), PCWSTR(key.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut std::ffi::c_void), Some(&mut cb));
        if st.is_err() { return None; }
        let n = (cb as usize / 2).saturating_sub(1);
        let s = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    }
}

/// %SystemRoot% and the like, the way the shell expands them before it starts a command.
fn expand_env(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '%' {
            if let Some(j) = c[i + 1..].iter().position(|x| *x == '%').filter(|j| *j > 0) {
                let name: String = c[i + 1..i + 1 + j].iter().collect();
                if let Some(v) = env::var_os(&name) {
                    out.push_str(&v.to_string_lossy());
                    i += j + 2;
                    continue;
                }
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Starts a command line as Windows wrote it (quotes and arguments kept), without a console of ours flashing up.
fn run_cmdline(cmd: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CreateProcessW, CREATE_NO_WINDOW, PROCESS_INFORMATION, STARTUPINFOW};
    let mut line: Vec<u16> = cmd.encode_utf16().chain([0]).collect();
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..unsafe { std::mem::zeroed() } };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    unsafe {
        let ok = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, CREATE_NO_WINDOW, std::ptr::null(), std::ptr::null(), &si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        ok
    }
}

/// Letters and digits only, lower case: "Blackhawk Control Panel" and blackhwk.cpl are compared by what they start with.
fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// A control panel applet that lives inside a .cpl and has nothing else to open it with — Blackhawk's, Flash's, 360's.
/// Such an item has no CLSID and no address Explorer can resolve (it falls back to 文档), yet Windows opens it by loading
/// its .cpl. The .cpl is found by name: every .cpl in System32 and SysWOW64 is compared with the item's name and the one
/// sharing the longest beginning wins (blackhwk.cpl for "Blackhawk Control Panel", FlashPlayerCPLApp.cpl for "Flash
/// Player (32 位)", 360SoftMgr.cpl for "360强力卸载 (32 位)"). A 32-bit .cpl is loaded by the 32-bit rundll32.
fn cpl_open(name: &str) -> bool {
    let want = letters(name);
    if want.len() < 3 { return false; }
    let mut best: Option<(usize, PathBuf)> = None;
    for dir in [sys32(""), sys32("").with_file_name("SysWOW64")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()).map(|x| !x.eq_ignore_ascii_case("cpl")).unwrap_or(true) { continue; }
            let stem = letters(&p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            let n = want.chars().zip(stem.chars()).take_while(|(a, b)| a == b).count();
            if n >= 3 && best.as_ref().map(|(m, _)| n > *m).unwrap_or(true) { best = Some((n, p)); }
        }
    }
    let Some((_, cpl)) = best else { return false };
    let rundll = if cpl.parent().map(|d| d.file_name().map(|n| n.eq_ignore_ascii_case("SysWOW64")).unwrap_or(false)).unwrap_or(false) {
        sys32("").with_file_name("SysWOW64").join("rundll32.exe")
    } else {
        sys32("rundll32.exe")
    };
    run_cmdline(&format!("\"{}\" shell32.dll,Control_RunDLL \"{}\"", rundll.display(), cpl.display()))
}

/// This PC's Properties: Windows' own System Properties sheet, the computer name tab first, the way Explorer shows it.
/// Started as a program, not through the shell: this machine has no `.cpl` association left to lean on.
fn open_system_properties() {
    if Command::new(sys32("SystemPropertiesComputerName.exe")).spawn().is_ok() { return; }
    let cpl = sys32("sysdm.cpl");
    let _ = Command::new(sys32("rundll32.exe")).arg("shell32.dll,Control_RunDLL").arg(cpl).spawn();
}

/// Network's Properties: Windows' own Network and Sharing Center.
fn open_network_center() { cp_page(CP_NETCENTER); }

/// Control Panel, hosted here: this program's own window on the shell's panel, listing its items. (It used to be handed
/// to explorer.exe, which meant a second, foreign window; the panel is a shell namespace like Network, so it is ours.)
fn open_cp() {
    let _ = std::process::Command::new(env::current_exe().unwrap_or_default()).arg(CP).spawn();
}

/// Right click on empty space: the folder's own menu.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn bg_menu(h: HWND) { bg_menu_at(h, None) }

/// The namespace icon under the cursor, when it is one of the four the desktop shows as rows (the bin, This PC, Network,
/// the Control Panel). The right click that opens the menu names its row, but the one that arrives as WM_CONTEXTMENU does
/// not, and the desktop's 属性 has to know which icon it belongs to: This PC and Network have a page of their own.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn icon_under_list(list: HWND, pt: POINT) -> Option<String> {
    let mut ht: LVHITTESTINFO = std::mem::zeroed();
    ht.pt = pt;
    let i = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
    usize::try_from(i).ok()
        .filter(|&i| !desk::hidden(i)) // a row a box has rolled up paints nothing: it is not under the pointer
        .and_then(|i| ST.with_borrow(|st| st.rows.get(i).map(|r| r.name.clone())))
        .filter(|n| n == THIS_PC || n == NET || n == CP)
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn icon_under() -> Option<String> {
    let list = ST.with_borrow(|st| st.list);
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    ScreenToClient(list, &mut pt);
    icon_under_list(list, pt)
}

unsafe fn bg_menu_at(h: HWND, special: Option<&str>) {
    // the desktop's icon menus are opened both ways, so the icon is looked up when the caller did not name it
    let under = if desk() && special.is_none() { icon_under() } else { None };
    let special = special.or(under.as_deref());
    let m = CreatePopupMenu();
    menu::item(m, 1, "\u{E8F4}", t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹"), false);
    menu::item(m, 2, "\u{E8A5}", t!("Новый текстовый файл", "New text file", ja: "新しいテキスト ドキュメント", pt: "Novo arquivo de texto", zh: "新建文本文件"), false);
    menu::item(m, 3, "\u{E77F}", t!("Вставить", "Paste", ja: "貼り付け", pt: "Colar", zh: "粘贴"), false);
    menu::item(m, 17, "\u{E756}", t!("Открыть командную строку здесь", "Open cmd here", ja: "ここでコマンド プロンプトを開く", pt: "Abrir cmd aqui", zh: "在此处打开命令提示符"), false);
    menu::sep(m);
    if !desk() {
        let views = CreatePopupMenu();
        // the six of Explorer's "View" menu that a list view can show
        let cols = [
            (V_LARGE, t!("Крупные значки", "Large icons", ja: "大アイコン", pt: "Ícones grandes", zh: "大图标")),
            (V_MEDIUM, t!("Обычные значки", "Medium icons", ja: "中アイコン", pt: "Ícones médios", zh: "中图标")),
            (V_SMALL, t!("Мелкие значки", "Small icons", ja: "小アイコン", pt: "Ícones pequenos", zh: "小图标")),
            (V_LIST, t!("Список", "List", ja: "一覧", pt: "Lista", zh: "列表")),
            (V_DETAILS, t!("Подробности", "Details", ja: "詳細", pt: "Detalhes", zh: "详细信息")),
            (V_TILES, t!("Плитка", "Tiles", ja: "並べて表示", pt: "Lado a lado", zh: "平铺")),
        ];
        for (k, (v, lbl)) in cols.into_iter().enumerate() { menu::item(views, 50 + k, "\u{E8A9}", lbl, view() == v); }
        menu::submenu(m, "\u{E890}", t!("Вид", "View", ja: "表示", pt: "Exibir", zh: "查看"), views);
        let sort = CreatePopupMenu();
        let (col, asc) = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
        // columns of sort_rows: 0 name, 1 modified, 2 type, 3 size
        let cols = [
            (0usize, "\u{E8D2}", t!("По имени", "Name", ja: "名前", pt: "Nome", zh: "名称")),
            (1, "\u{E787}", t!("По дате изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期")),
            (2, "\u{E7C3}", t!("По типу", "Type", ja: "種類", pt: "Tipo", zh: "类型")),
            (3, "\u{E9D9}", t!("По размеру", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小")),
        ];
        for (c, glyph, lbl) in cols { menu::item(sort, 20 + c, glyph, lbl, col == c); }
        menu::sep(sort);
        menu::item(sort, 30, "\u{E74A}", t!("По возрастанию", "Ascending", ja: "昇順", pt: "Crescente", zh: "升序"), asc);
        menu::item(sort, 31, "\u{E74B}", t!("По убыванию", "Descending", ja: "降順", pt: "Decrescente", zh: "降序"), !asc);
        menu::sep(sort);
        menu::item(sort, 14, "\u{E8B7}", t!("Папки сверху", "Folders first", ja: "フォルダーを先頭に表示", pt: "Pastas primeiro", zh: "文件夹优先"), !mixed_marker().exists());
        menu::submenu(m, "\u{E8CB}", t!("Сортировка", "Sort by", ja: "並べ替え", pt: "Classificar por", zh: "排序方式"), sort);
        menu::item(m, 15, "\u{E91B}", t!("Предпросмотр при наведении", "Preview on hover", ja: "ポイントしてプレビュー", pt: "Pré-visualizar ao passar o mouse", zh: "悬停预览"), !preview::off_marker().exists());
        // the same switch as Ctrl+H, here because nobody finds the shortcut (#264)
        menu::item(m, 16, "\u{E7B3}", t!("Скрытые элементы", "Hidden items", ja: "隠しファイル", pt: "Itens ocultos", zh: "隐藏的项目"), SHOW_HIDDEN.load(Relaxed));
        menu::item(m, 13, "\u{E81C}", t!("Группировать по дате", "Group by date", ja: "日付でグループ化", pt: "Agrupar por data", zh: "按日期分组"), group_on());
    } else {
        menu::item(m, 8, "\u{E8D2}", t!("Упорядочить значки по имени", "Sort icons by name", ja: "名前順にアイコンを並べ替え", pt: "Classificar ícones por nome", zh: "按名称排列图标"), false);
        menu::item(m, 9, "\u{E787}", t!("Упорядочить значки по дате", "Sort icons by date", ja: "日付順にアイコンを並べ替え", pt: "Classificar ícones por data", zh: "按日期排列图标"), false);
        menu::item(m, 10, "\u{E9D9}", t!("Упорядочить значки по размеру", "Sort icons by size", ja: "サイズ順にアイコンを並べ替え", pt: "Classificar ícones por tamanho", zh: "按大小排列图标"), false);
        menu::item(m, 18, "\u{E7C3}", t!("Упорядочить значки по типу", "Sort icons by type", ja: "種類順にアイコンを並べ替え", pt: "Classificar ícones por tipo", zh: "按类型排列图标"), false);
        menu::item(m, 11, "\u{E80A}", t!("Выровнять значки", "Arrange icons", ja: "アイコンの整列", pt: "Alinhar ícones", zh: "排列图标"), false);
        let sizes = CreatePopupMenu();
        for (id, size) in [(40usize, 75), (41, 85), (42, 100), (43, 125)] {
            menu::item(sizes, id, "\u{E8A9}", &format!("{size}%"), desktop_scale() == size);
        }
        menu::submenu(m, "\u{E8A9}", t!("Размер рабочего стола (значки и текст)", "Desktop size (icons and text)", ja: "デスクトップのサイズ (アイコンと文字)", pt: "Tamanho da área de trabalho (ícones e texto)", zh: "桌面大小（图标和文字）"), sizes);
        let lbl = if desktop_scale() < 100 { t!("Крупные значки", "Large icons", ja: "大きいアイコン", pt: "Ícones grandes", zh: "大图标") } else { t!("Мелкие значки", "Small icons", ja: "小さいアイコン", pt: "Ícones pequenos", zh: "小图标") };
        menu::item(m, 12, "\u{E8A9}", lbl, false);
        let lbl = if icons_hidden() { t!("Показать значки рабочего стола", "Show desktop icons", ja: "デスクトップ アイコンを表示", pt: "Mostrar ícones da área de trabalho", zh: "显示桌面图标") } else { t!("Скрыть значки рабочего стола", "Hide desktop icons", ja: "デスクトップ アイコンを非表示", pt: "Ocultar ícones da área de trabalho", zh: "隐藏桌面图标") };
        menu::item(m, 7, "\u{E7B3}", lbl, false);
        desk::fence_submenu(m); // 分类框：分组框自己的命令

    }
    menu::sep(m);
    menu::item(m, 4, "\u{E72C}", t!("Обновить", "Refresh", ja: "最新の情報に更新", pt: "Atualizar", zh: "刷新"), false);
    let disk = tool("wiztree");
    if disk.is_some() { menu::item(m, 6, "\u{EDA2}", t!("Занятое место (RustShell Disk)", "Disk usage (RustShell Disk)", ja: "ディスク使用量 (RustShell Disk)", pt: "Uso do disco (RustShell Disk)", zh: "磁盘占用（RustShell Disk）"), false); }
    menu::item(m, 5, "\u{E946}", t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性"), false);
    let id = menu::track(h, m);
    let dir = cur_dir();
    match id {
        7 => set_icons_hidden(!icons_hidden()),
        16 => { SHOW_HIDDEN.fetch_xor(true, Relaxed); } // the reload below lists them
        17 => open_cmd(&dir),
        20..=23 => SORT_COL.store(id as usize - 20, Relaxed), // the reload below sorts again
        50..=55 => { // View: the rows are listed again, the layout and the icon list changed
            set_view([V_LARGE, V_MEDIUM, V_SMALL, V_LIST, V_DETAILS, V_TILES][id as usize - 50]);
            apply_view(h, true);
            return;
        }
        30 | 31 => SORT_ASC.store(id == 30, Relaxed),
        13 => {
            let k = group_marker();
            if group_on() { let _ = fs::remove_file(&k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&k, "1"); }
        }
        15 => {
            let k = preview::off_marker();
            if k.exists() { let _ = fs::remove_file(&k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&k, "1"); }
        }
        14 => {
            let k = mixed_marker();
            if k.exists() { let _ = fs::remove_file(&k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&k, "1"); }
        }
        40..=43 => { // keep saved icon positions, mapped to the new grid
            let size = [75, 85, 100, 125][id as usize - 40];
            let k = desktop_scale_file();
            if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
            let _ = fs::write(k, size.to_string());
            apply_icon_size(ST.with_borrow(|st| st.list));
        }
        12 => { // the grid changes with the size: icons are laid out again
            let size = if desktop_scale() < 100 { 100 } else { 75 };
            let k = desktop_scale_file();
            if let Some(parent) = k.parent() { let _ = fs::create_dir_all(parent); }
            let _ = fs::write(k, size.to_string());
            apply_icon_size(ST.with_borrow(|st| st.list));
        }
        8..=11 | 18 => { // the saved cells are dropped: reload lays every icon out again, down the columns in sort order
            if id == 18 { SORT_COL.store(2, Relaxed); SORT_ASC.store(true, Relaxed); } // by type, like Windows
            else if id != 11 { SORT_COL.store([0, 1, 3][id as usize - 8], Relaxed); SORT_ASC.store(true, Relaxed); }
            let _ = fs::remove_file(desk::pos_file());
        }
        6 => { // wiztree takes the drive letter and asks for admin rights itself
            let drive: String = dir.to_string_lossy().chars().take(2).collect();
            if let Some(exe) = disk { let _ = std::process::Command::new(exe).arg(drive).spawn(); }
        }
        1 | 2 => {
            let made = if id == 1 { new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹"), true) }
                else { new_entry(&dir, t!("Новый текстовый документ.txt", "New text document.txt", ja: "新しいテキスト ドキュメント.txt", pt: "Novo documento de texto.txt", zh: "新建文本文档.txt"), false) };
            reload(h);
            rename_new(made);
            return;
        }
        3 => paste(h, &dir),
        5 => match special {
            Some(THIS_PC) => open_system_properties(), // This PC: the System Properties sheet
            Some(NET) => open_network_center(),        // Network: Windows' network settings
            Some(CP) => { sh::invoke_verb(h as *mut std::ffi::c_void, CP, "properties"); } // Control Panel: its own sheet
            _ => properties(&dir),
        },
        60..=67 => { if desk::fence_cmd(h, id) { return; } } // the boxes: new, sort, show/hide, roll all up, tidy, add, rename, remove
        _ => {}
    }
    if id != 0 { reload(h); }
}

/// The action band's three menus, dropped under their own button the way Windows 11 drops them.
unsafe fn tool_menu_new(h: HWND) {
    let dir = cur_dir();
    let m = CreatePopupMenu();
    menu::item(m, 1, "\u{E8F4}", t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹"), false);
    menu::item(m, 2, "\u{E8A5}", t!("Новый текстовый файл", "New text file", ja: "新しいテキスト ドキュメント", pt: "Novo arquivo de texto", zh: "新建文本文件"), false);
    menu::sep(m);
    menu::item(m, 3, "\u{E77F}", t!("Вставить", "Paste", ja: "貼り付け", pt: "Colar", zh: "粘贴"), false);
    match menu::track(h, m) {
        id @ (1 | 2) => {
            let made = if id == 1 { new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹"), true) }
                else { new_entry(&dir, t!("Новый текстовый документ.txt", "New text document.txt", ja: "新しいテキスト ドキュメント.txt", pt: "Novo documento de texto.txt", zh: "新建文本文档.txt"), false) };
            reload(h);
            rename_new(made);
        }
        3 => { paste(h, &dir); reload(h); }
        _ => {}
    }
}

unsafe fn tool_menu_sort(h: HWND) {
    let m = CreatePopupMenu();
    let (col, asc) = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    // columns of sort_rows: 0 name, 1 modified, 2 type, 3 size
    let cols = [
        (0usize, "\u{E8D2}", t!("По имени", "Name", ja: "名前", pt: "Nome", zh: "名称")),
        (1, "\u{E787}", t!("По дате изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期")),
        (2, "\u{E7C3}", t!("По типу", "Type", ja: "種類", pt: "Tipo", zh: "类型")),
        (3, "\u{E9D9}", t!("По размеру", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小")),
    ];
    for (c, glyph, lbl) in cols { menu::item(m, 20 + c, glyph, lbl, col == c); }
    menu::sep(m);
    menu::item(m, 30, "\u{E74A}", t!("По возрастанию", "Ascending", ja: "昇順", pt: "Crescente", zh: "升序"), asc);
    menu::item(m, 31, "\u{E74B}", t!("По убыванию", "Descending", ja: "降順", pt: "Decrescente", zh: "降序"), !asc);
    menu::sep(m);
    menu::item(m, 14, "\u{E8B7}", t!("Папки сверху", "Folders first", ja: "フォルダーを先頭に表示", pt: "Pastas primeiro", zh: "文件夹优先"), !mixed_marker().exists());
    match menu::track(h, m) {
        id @ 20..=23 => SORT_COL.store(id as usize - 20, Relaxed),
        id @ (30 | 31) => SORT_ASC.store(id == 30, Relaxed),
        14 => {
            let k = mixed_marker();
            if k.exists() { let _ = fs::remove_file(&k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&k, "1"); }
        }
        _ => return,
    }
    reload(h);
}

unsafe fn tool_menu_view(h: HWND) {
    let m = CreatePopupMenu();
    // the six of Explorer's "View" menu that a list view can show
    let cols = [
        (V_LARGE, t!("Крупные значки", "Large icons", ja: "大アイコン", pt: "Ícones grandes", zh: "大图标")),
        (V_MEDIUM, t!("Обычные значки", "Medium icons", ja: "中アイコン", pt: "Ícones médios", zh: "中图标")),
        (V_SMALL, t!("Мелкие значки", "Small icons", ja: "小アイコン", pt: "Ícones pequenos", zh: "小图标")),
        (V_LIST, t!("Список", "List", ja: "一覧", pt: "Lista", zh: "列表")),
        (V_DETAILS, t!("Подробности", "Details", ja: "詳細", pt: "Detalhes", zh: "详细信息")),
        (V_TILES, t!("Плитка", "Tiles", ja: "並べて表示", pt: "Lado a lado", zh: "平铺")),
    ];
    for (k, (v, lbl)) in cols.into_iter().enumerate() { menu::item(m, 50 + k, "\u{E8A9}", lbl, view() == v); }
    menu::sep(m);
    menu::item(m, 15, "\u{E91B}", t!("Предпросмотр при наведении", "Preview on hover", ja: "ポイントしてプレビュー", pt: "Pré-visualizar ao passar o mouse", zh: "悬停预览"), !preview::off_marker().exists());
    menu::item(m, 16, "\u{E7B3}", t!("Скрытые элементы", "Hidden items", ja: "隠しファイル", pt: "Itens ocultos", zh: "隐藏的项目"), SHOW_HIDDEN.load(Relaxed));
    match menu::track(h, m) {
        id @ 50..=55 => {
            set_view([V_LARGE, V_MEDIUM, V_SMALL, V_LIST, V_DETAILS, V_TILES][id as usize - 50]);
            apply_view(h, true);
        }
        15 => {
            let k = preview::off_marker();
            if k.exists() { let _ = fs::remove_file(&k); } else { if let Some(d) = k.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&k, "1"); }
        }
        16 => { SHOW_HIDDEN.fetch_xor(true, Relaxed); reload(h); }
        _ => {}
    }
}

/// `C:` is not the root of C: — it is the current directory of that drive, which, started from Explorer, is
/// `C:\Windows`. The shell's open verb hands a drive over as bare `C:`, so the window showed System32 under the
/// title "C:" and every row under it pointed at nothing (`C:Bthprops`). Make it the drive's root.
fn drive_root(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() == 2 && b[1] == b':' && b[0].is_ascii_alphabetic() { return PathBuf::from(format!("{s}\\")); }
    p
}

/// Command line -> (folder to open, file to select there). Understands `/select,"C:\a\b.txt"` (what browsers and other
/// apps pass for "show in folder"), a plain folder, or a plain file path (its folder, file selected).
fn start_target() -> (PathBuf, Option<String>) {
    // "--pane" is the side-by-side view's own window, not a folder to open
    let mut a = env::args().skip(1).filter(|x| x != "--pane");
    let mut p = a.next().unwrap_or_default();
    if p.to_lowercase().starts_with("/select,") || p.to_lowercase().starts_with("--select") {
        p = p.get(8..).unwrap_or("").trim_start_matches(',').to_string();
        if p.is_empty() { p = a.next().unwrap_or_default(); }
    }
    let p = drive_root(PathBuf::from(p.trim_matches('"')));
    if p.as_os_str().is_empty() { return (PathBuf::from("C:\\"), None); }
    match (p.is_file(), p.parent()) {
        (true, Some(d)) => (d.to_path_buf(), p.file_name().map(|n| n.to_string_lossy().into_owned())),
        _ => (p, None),
    }
}

/// Another app asked the shell to show `p` in a folder window (SHOpenFolderAndSelectItems): open its folder here, select it, come to front.
fn shell_select(h: isize, p: PathBuf) {
    let h = h as HWND;
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { return };
    if !cur_dir().as_os_str().eq_ignore_ascii_case(dir.as_os_str()) { load(h, dir.to_path_buf()); }
    select_row(&name.to_string_lossy());
    unsafe {
        if IsIconic(h) != 0 { ShowWindow(h, SW_RESTORE); }
        SetForegroundWindow(h);
    }
}

/// Selects and scrolls to the row called `name` in the current folder.
fn select_row(name: &str) {
    let (list, i) = ST.with_borrow(|st| (st.list, st.rows.iter().position(|r| r.name.eq_ignore_ascii_case(name))));
    let Some(i) = i else { return };
    unsafe {
        let mut it: LVITEMW = std::mem::zeroed();
        it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize); // the shell selects it alone
        it.state = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
        put(list, LVM_ENSUREVISIBLE, i, 0);
    }
}

/// Up from a place: its parent; a drive root's parent is This PC, where its row is (as in Explorer). This PC is the top.
fn up_of(dir: &PathBuf) -> Option<PathBuf> {
    if is_this_pc(dir) { return None; }
    match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => Some(p.to_path_buf()),
        _ if is_drive_root(&dir.to_string_lossy()) => Some(PathBuf::from(THIS_PC)),
        _ => None,
    }
}

/// Back / forward along the visited-folder trail.
fn nav(h: HWND, back: bool) {
    let to = ST.with_borrow_mut(|st| if back { st.hist.back() } else { st.hist.forward() });
    if let Some(p) = to {
        NAV.store(true, Relaxed);
        load(h, p);
        NAV.store(false, Relaxed);
    }
}

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn put(h: HWND, msg: u32, wp: usize, lp: isize) -> isize { unsafe { SendMessageW(h, msg, wp, lp) } }

fn wstr(p: *const u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 { n += 1; }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

pub fn cur_dir() -> PathBuf { ST.with_borrow(|st| st.dir.clone()) }

/// The row's 96 px icon added to the thumbnail image list: what a folder or a file without a picture shows while (and
/// instead of) a thumbnail, so the large-icon view is never a grid of empty cells.
#[allow(unsafe_op_in_unsafe_fn)]
fn icon_in_thumbs(himl: isize, p: &PathBuf, dir: bool) -> Option<i32> {
    if himl == 0 { return None; }
    // the macOS theme's own picture first: no shell lookup, no copy from another list
    if icons::on() {
        if let Some(key) = icons::key_path(p, dir) {
            if let Some(h) = unsafe { icons::hicon(key, THUMB) } {
                let idx = unsafe { ImageList_ReplaceIcon(himl as _, -1, h) };
                if idx >= 0 { return Some(idx); }
            }
        }
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own = !dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "scr");
    let path = p.to_string_lossy().into_owned();
    let drive = is_drive_root(&path); // its own icon, from the volume itself
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let attr = if dir { 0x10 } else { 0x80 };
    let flags = SHGFI_ICON | SHGFI_LARGEICON | if own || drive { 0 } else { SHGFI_USEFILEATTRIBUTES };
    if unsafe { SHGetFileInfoW(w(&path).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) } == 0 { return None; }
    unsafe {
        if fi.hIcon.is_null() { return None; }
        let big = CopyImage(fi.hIcon as _, IMAGE_ICON, THUMB, THUMB, 0) as HICON;
        DestroyIcon(fi.hIcon as _);
        if big.is_null() { return None; }
        let idx = ImageList_ReplaceIcon(himl as _, -1, big);
        DestroyIcon(big as _);
        (idx >= 0).then_some(idx)
    }
}

thread_local! {
    /// Network's device icons copied into the window's thumbnail list, by the shell's icon index. The list is emptied on
    /// every load, so this map is emptied with it (see reset_thumbs): a refresh costs one copy per device.
    static NET_THUMB: std::cell::RefCell<std::collections::HashMap<i32, i32>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// That icon for a row that came with a shell icon index instead of a path (Network's devices): the large-icon view
/// draws from the window's own thumbnail list, where the shell's indexes mean nothing, so the picture is copied in.
fn stock_in_thumbs(himl: isize, index: i32) -> Option<i32> {
    if himl == 0 || index < 0 { return None; }
    if let Some(i) = NET_THUMB.with_borrow(|m| m.get(&index).copied()) { return Some(i); }
    // the macOS theme's picture for that index, when the set learned what it stands for
    if let Some(h) = unsafe { icons::icon_at(index, THUMB) } {
        let idx = unsafe { ImageList_ReplaceIcon(himl as _, -1, h) };
        if idx >= 0 {
            NET_THUMB.with_borrow_mut(|m| { m.insert(index, idx); });
            return Some(idx);
        }
    }
    unsafe {
        let il = shell_il(SHIL_LARGE);
        if il == 0 { return None; }
        let ic = ImageList_GetIcon(il as _, index, ILD_NORMAL as u32);
        if ic.is_null() { return None; }
        let big = CopyImage(ic as _, IMAGE_ICON, THUMB, THUMB, 0) as HICON;
        DestroyIcon(ic);
        if big.is_null() { return None; }
        let idx = ImageList_ReplaceIcon(himl as _, -1, big);
        DestroyIcon(big as _);
        if idx < 0 { return None; }
        NET_THUMB.with_borrow_mut(|m| { m.insert(index, idx); });
        Some(idx)
    }
}

/// System image-list index. Extension-based (no disk access) except for files that carry their own icon.
fn icon_of(p: &PathBuf, dir: bool) -> i32 {
    let index = icon_of_shell(p, dir);
    // a lookup with a path in hand is where the macOS set learns what an index means (icons::learn_path)
    icons::learn_path(index, p, dir);
    index
}

fn icon_of_shell(p: &PathBuf, dir: bool) -> i32 {
    if is_cp(p) { // Control Panel has no stock icon id: its icon is control.exe's own
        let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
        unsafe { SHGetFileInfoW(w(&sys32("control.exe").to_string_lossy()).as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
        return fi.iIcon;
    }
    if is_bin(p) || is_this_pc(p) || is_net(p) {
        use windows_sys::Win32::UI::Shell::{SHGSI_SYSICONINDEX, SHSTOCKICONINFO, SIID_DESKTOPPC, SIID_MYNETWORK, SIID_RECYCLER, SIID_RECYCLERFULL, SHGetStockIconInfo};
        let mut si: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        // the stock empty / full bin by what follow_bin last saw; not known yet: empty
        let id = if is_this_pc(p) { SIID_DESKTOPPC }
            else if is_net(p) { SIID_MYNETWORK }
            else if BIN_FULL.load(Relaxed) == 2 { SIID_RECYCLERFULL }
            else { SIID_RECYCLER };
        unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut si) };
        return si.iSysImageIndex;
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own = !dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "scr");
    // a drive is a real object with its own icon (a folder icon would be a lie); volumes exist, so no file attributes
    let path = p.to_string_lossy().into_owned();
    if is_drive_root(&path) {
        let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
        unsafe { SHGetFileInfoW(w(&path).as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
        return fi.iIcon;
    }
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let attr = if dir { 0x10 } else { 0x80 }; // DIRECTORY / NORMAL
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | if own { 0 } else { SHGFI_USEFILEATTRIBUTES };
    unsafe { SHGetFileInfoW(w(&p.to_string_lossy()).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) };
    fi.iIcon
}

/// The tabs are painted by the chrome window from State.tabs: "setting a tab's text" is just a repaint.
fn tab_text(tab: HWND, _i: usize, _text: &str, _insert: bool) {
    if !tab.is_null() { unsafe { InvalidateRect(tab, ptr::null(), 0) }; }
}

/// The text of a desktop row. Rows from the public desktop carry absolute paths: only the file name is shown, and shortcuts
/// lose their ".lnk" / ".url" like in Explorer. Other windows show the row as it is.
fn shown_name(name: &str, desktop: bool) -> String {
    if is_drive_root(name) { return drive_title(name); } // This PC lists drives: "本地磁盘 (C:)" over the row's path
    if !desktop {
        // a search hit is a whole path: the list shows its last part, and its folder in the type column
        let p = Path::new(name);
        return if p.is_absolute() { p.file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned()) } else { name.to_string() };
    }
    if name == BIN { return t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站").to_string(); }
    if name == THIS_PC { return t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑").to_string(); }
    if name == NET { return t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络").to_string(); }
    if name == CP { return t!("Панель управления", "Control Panel", ja: "コントロール パネル", pt: "Painel de Controle", zh: "控制面板").to_string(); }
    let file = std::path::Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
    let lower = file.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") { file[..file.len() - 4].to_string() } else { file }
}

/// Type-ahead of the virtual list (LVN_ODFINDITEM): the first row at or after `start` whose name begins with `typed`, wrapping
/// round to the top. Case is ignored; `name_at(i)` is None for the date-group heading rows, which are never a match. A list
/// with LVS_OWNERDATA asks us because it has no items of its own to search: unanswered, it always lands on the first row.
fn find_row(len: usize, start: usize, typed: &str, name_at: impl Fn(usize) -> Option<String>) -> Option<usize> {
    let typed = typed.to_lowercase();
    if typed.is_empty() || len == 0 { return None; }
    (0..len).map(|k| (start.min(len) + k) % len).find(|&i| name_at(i).is_some_and(|n| n.to_lowercase().starts_with(&typed)))
}

fn label(dir: &std::path::Path) -> String {
    // the shell namespaces read by name, not as their address
    if is_this_pc(dir) { return t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑").to_string(); }
    if is_net(dir) { return t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络").to_string(); }
    if is_cp(dir) { return t!("Панель управления", "Control Panel", ja: "コントロール パネル", pt: "Painel de Controle", zh: "控制面板").to_string(); }
    if addr_view(dir) {
        // a page inside the panel (字体, 程序和功能, 所有控制面板项 …) reads by the name the shell gives it
        let a = dir.to_string_lossy();
        if let Some(n) = NS_ROWS.with_borrow(|(k, n, _)| (k.as_str() == a.as_ref() && !n.is_empty()).then(|| n.clone())) { return n; }
        return dir.file_name().map_or_else(|| a.into_owned(), |n| n.to_string_lossy().into_owned());
    }
    // a drive root reads as Explorer names it: "本地磁盘 (C:)", not "C:"
    let s = dir.to_string_lossy();
    if is_drive_root(&s) { return drive_title(&s); }
    dir.file_name().map_or_else(|| dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

/// Rows of `dir`, folders first. Desktop mode merges the public desktop (absolute names) and hides hidden files.
/// None = `dir` itself is unreadable.
fn rows_of(dir: &PathBuf) -> Option<Vec<Row>> {
    if sh::is_portable(dir) {
        let mut rows: Vec<Row> = sh::portable_rows(dir)?.into_iter().map(|(name, folder)| Row { name, dir: folder, size: 0, sized: false, time: 0, icon: -1, thumb: -2, hdr: false }).collect();
        sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
        return Some(rows);
    }
    if !desk() {
        if is_this_pc(dir) { // the shell namespace, shown the way Explorer's This PC does it: the drives as rows
            let mut rows: Vec<Row> = drive_roots().into_iter().map(|root| Row { name: root, dir: true, size: 0, sized: false, time: 0, icon: -1, thumb: -2, hdr: false }).collect();
            sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
            return Some(rows);
        }
        if is_net(dir) { // Network: the shell's own discovery, as its last answer left it (a worker keeps that fresh)
            let mut rows: Vec<Row> = NET_ROWS.with_borrow(|m| m.iter().map(|(name, _, icon)| Row { name: name.clone(), dir: true, size: 0, sized: false, time: 0, icon: *icon, thumb: -2, hdr: false }).collect());
            sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
            return Some(rows);
        }
        if addr_view(dir) { // Control Panel, and every namespace inside it: the shell's items, as its last answer left them
            let a = dir.to_string_lossy().into_owned();
            let mut rows: Vec<Row> = NS_ROWS.with_borrow(|(k, _, v)| if *k == a { v.iter().map(|(name, _, icon, folder, _)| Row { name: name.clone(), dir: *folder, size: 0, sized: false, time: 0, icon: *icon, thumb: -2, hdr: false }).collect() } else { vec![] });
            sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
            return Some(rows);
        }
        if let Some((arc, inner)) = zipx::split_zip(dir) { // inside a .zip: its entries are the rows
            let mut rows: Vec<Row> = zipx::list_dir(&arc, &inner).ok()?.into_iter().map(|i| Row { name: i.name, dir: i.dir, size: i.size, sized: !i.dir, time: zipx::dos_to_filetime(i.time), icon: -1, thumb: -2, hdr: false }).collect();
            sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
            add_headers(&mut rows);
            return Some(rows);
        }
    }
    let mut dirs = vec![dir.clone()];
    if desk() { dirs.extend(sh::desktop_dirs().into_iter().skip(1)); }
    // the desktop shows the Recycle Bin, This PC, Network and Control Panel like Explorer's (#219): rows named by their
    // shell addresses
    let mut rows = if desk() { [BIN, THIS_PC, NET, CP].into_iter().map(|n| Row { name: n.into(), dir: false, size: 0, sized: false, time: 0, icon: -1, thumb: -2, hdr: false }).collect() } else { vec![] };
    for (n, d) in dirs.iter().enumerate() {
        let Ok(rd) = fs::read_dir(d) else { if n == 0 { return None } else { continue } };
        for e in rd.flatten() {
            let m = e.metadata().ok();
            if (desk() || !SHOW_HIDDEN.load(Relaxed)) && m.as_ref().is_some_and(|m| m.file_attributes() & 2 != 0) { continue; } // FILE_ATTRIBUTE_HIDDEN
            let name = if n == 0 { e.file_name().to_string_lossy().into_owned() } else { e.path().to_string_lossy().into_owned() };
            rows.push(row(name, m.as_ref()));
        }
    }
    sort_rows(&mut rows, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    add_headers(&mut rows);
    Some(rows)
}

/// The shell's parsing name for a row of Network (a device) or of an address page (a control panel item, a font, an
/// installed program): what to hand the shell to open, ask about or list the menu of. None for a row that is no such thing,
/// or one the shell no longer has.
fn ns_parse(dir: &std::path::Path, name: &str) -> Option<String> {
    if is_net(dir) { NET_ROWS.with_borrow(|v| v.iter().find(|(n, _, _)| n == name).map(|(_, q, _)| q.clone())) }
    else if addr_view(dir) {
        let a = dir.to_string_lossy().into_owned();
        NS_ROWS.with_borrow(|(k, _, v)| if *k == a { v.iter().find(|(n, _, _, _, _)| n == name).map(|(_, q, _, _, _)| q.clone()) } else { None })
    }
    else { None }
}

/// The kept PIDL of an address page's row: what actually opens it and lists its menu. The parsing name of a control panel
/// item like 字体 ("::{26EE0668-…}\0\字体") is refused by SHParseDisplayName, so the PIDL is the only way in.
fn ns_pidl(dir: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    if !addr_view(dir) { return None; }
    let a = dir.to_string_lossy().into_owned();
    NS_ROWS.with_borrow(|(k, _, v)| if *k == a { v.iter().find(|(n, _, _, _, _)| n == name).map(|(_, _, _, _, p)| p.clone()).filter(|p| !p.is_empty()) } else { None })
}

/// Whether the shell reports that row as a folder (its own namespace: 程序和功能, 字体, 管理工具).
fn ns_folder(dir: &std::path::Path, name: &str) -> bool {
    if !addr_view(dir) { return false; }
    let a = dir.to_string_lossy().into_owned();
    NS_ROWS.with_borrow(|(k, _, v)| *k == a && v.iter().any(|(n, _, _, f, _)| n == name && *f))
}

/// Reads an address page once, on a worker thread and with a deadline, before the window goes there: what comes back is the
/// page's rows, or None when it has none (or the shell does not answer in time). A page with no rows is not worth a window:
/// the item belongs to an applet, and the shell opens that better than an empty list does.
fn ns_probe(addr: &str, pidl: Option<&[u8]>) -> Option<(String, Vec<(String, String, i32, bool, Vec<u8>)>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let a = addr.to_string();
    let p = pidl.map(|v| v.to_vec()).filter(|v| !v.is_empty());
    std::thread::spawn(move || {
        sh::init(); // OLE for this thread
        let (name, v) = match p { Some(p) => sh::ns_items_of(&p), None => sh::ns_items(&a) };
        let _ = tx.send((name, v));
    });
    match rx.recv_timeout(std::time::Duration::from_millis(1800)) {
        Ok((name, v)) if !v.is_empty() => Some((name, v)),
        _ => None,
    }
}

/// Asks the shell for the Network folder's devices on a worker thread (the first look in a process takes seconds: the
/// network has to answer first). `note` shows in the status line until the answer is in.
fn net_ask(h: HWND, note: &str) {
    if !note.is_empty() {
        ui::set_note(Some(note.to_string()));
        unsafe { ui::status_dirty(h) };
    }
    // one worker at a time is enough; one that has hung for two minutes is given up on (a network that never answers)
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if NET_BUSY.load(Relaxed) && now.saturating_sub(NET_SINCE.load(Relaxed)) < 120_000 { return; }
    NET_BUSY.store(true, Relaxed);
    NET_SINCE.store(now, Relaxed);
    let hw = h as isize; // the handle as a number: a window handle itself is no Send
    std::thread::spawn(move || {
        sh::init(); // OLE for this thread: the shell's interfaces need it
        let v = sh::net_items();
        unsafe { PostMessageW(hw as HWND, WM_NET, Box::into_raw(Box::new(v)) as usize, 0) };
    });
}

/// Asks the shell for an address page's items on a worker thread (a few tens of ms, but a control panel extension that
/// never answers must not freeze the window). `note` shows in the status line until the answer is in.
fn ns_ask(h: HWND, addr: String, note: &str) {
    if !note.is_empty() {
        ui::set_note(Some(note.to_string()));
        unsafe { ui::status_dirty(h) };
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    {
        // one worker per page is enough; a stuck one is given up on after two minutes. Another page may be asked meanwhile
        // (Control Panel -> 字体 -> 程序), so the guard is per address, not for the whole program
        let mut pend = NS_PEND.lock().unwrap_or_else(|e| e.into_inner());
        if NS_BUSY.load(Relaxed) && *pend == addr && now.saturating_sub(NS_SINCE.load(Relaxed)) < 120_000 { return; }
        *pend = addr.clone();
    }
    NS_BUSY.store(true, Relaxed);
    NS_SINCE.store(now, Relaxed);
    let hw = h as isize;
    let seed = NS_PIDL.with_borrow(|m| m.iter().find(|(a, _)| *a == addr).map(|(_, p)| p.clone()).filter(|p| !p.is_empty()));
    std::thread::spawn(move || {
        sh::init(); // OLE for this thread
        let (name, v) = match seed { Some(p) => sh::ns_items_of(&p), None => sh::ns_items(&addr) };
        unsafe { PostMessageW(hw as HWND, WM_NS, Box::into_raw(Box::new((addr, name, v))) as usize, 0) };
    });
}

/// The 网络 ribbon's 属性: the sheet Explorer opens for the Network folder, else the advanced sharing page.
fn net_ribbon_props(h: HWND) {
    if sh::invoke_verb(h as *mut std::ffi::c_void, NET, "properties") { return; }
    cp_page(CP_NETCENTER); // 高级共享设置 and the adapter list are on that page
}

/// 使用"远程桌面连接"进行连接: mstsc on the selected computer; plain mstsc when none is selected.
fn net_ribbon_rdp() {
    let mut c = Command::new(sys32("mstsc.exe"));
    let host = net_selected().into_iter().map(|(_, q)| q).find(|q| q.starts_with(r"\\")).map(|q| q.trim_start_matches('\\').to_string());
    if let Some(host) = host.filter(|q| !q.is_empty()) { c.arg(format!("/v:{host}")); }
    let _ = c.spawn();
}

/// A Settings page by its URI, the way the shell opens ms-settings links.
fn settings_uri(uri: &str) {
    unsafe { ShellExecuteW(0 as _, ptr::null(), w(uri).as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
}

/// 添加设备和打印机: the panel's own 设备和打印机 page — the devices and printers of this PC, with 添加设备 and 添加打印机 on it.
fn net_ribbon_add() { cp_page(CP_DEVICES); }

fn net_ribbon_printers() { cp_page(CP_DEVICES); }

/// 网络和共享中心: the panel's 网络和共享中心 page (the active network, its adapter and the sharing links).
fn net_ribbon_center() { cp_page(CP_NETCENTER); }

/// A page of the Control Panel, opened by its item's GUID in Explorer's window: the panel's pages are drawn by the shell
/// itself, so they are asked of it instead of being listed here (an item like 网络和共享中心 holds no items of its own).
fn cp_page(guid: &str) { explorer_open(&format!("{}\\0\\::{}", CP, guid)); }

/// 添加设备和打印机's arrow: 查看打印机, and 查看设备网页 greyed (Explorer greys it too until a device reports a page).
fn net_ribbon_more(h: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        menu::item(m, 1, "\u{E749}", t!("Просмотреть принтеры", "See printers", ja: "プリンターを表示", pt: "Ver impressoras", zh: "查看打印机"), false);
        menu::item(m, 2, "\u{E774}", t!("Открыть веб-страницу устройства", "View device webpage", ja: "デバイスの Web ページを表示", pt: "Ver página do dispositivo", zh: "查看设备网页"), true);
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
        DestroyMenu(m);
        if id == 1 { net_ribbon_printers(); }
    }
}

/// The devices the list has selected while it shows Network: (shown name, the shell's parsing name). Empty elsewhere,
/// and empty for a device the shell no longer finds.
pub fn net_selected() -> Vec<(String, String)> {
    let (_, dir, paths) = selected();
    if !is_net(&dir) { return vec![]; }
    paths.iter().filter_map(|p| {
        let name = p.file_name()?.to_string_lossy().into_owned();
        let parse = NET_ROWS.with_borrow(|v| v.iter().find(|(n, _, _)| *n == name).map(|(_, q, _)| q.clone()))?;
        Some((name, parse))
    }).collect()
}

/// Loads `dir` into the virtual list and the active tab. Unreadable dir (access denied, gone) leaves the view unchanged.
/// Never call with ST borrowed: the list sends GETDISPINFO back into the window proc.
fn load(h: HWND, dir: PathBuf) {
    let dir = drive_root(dir); // a bare "C:" from the shell's open verb means the drive's root, not Explorer's C:\Windows
    // Network: the devices come from the shell's discovery, asked for here and kept fresh while the folder is open
    if is_net(&dir) {
        unsafe { SetTimer(h, 11, 10_000, None) };
        if NET_ROWS.with_borrow(|m| m.is_empty()) {
            net_ask(h, t!("Поиск устройств в сети…", "Finding devices on the network…", ja: "ネットワーク上のデバイスを検索しています…", pt: "Procurando dispositivos na rede…", zh: "正在发现网络设备…"));
        }
    } else if addr_view(&dir) {
        // Control Panel or a namespace inside it (字体, 程序和功能 …): the shell's items. Static, so the answer is kept; a
        // refresh asks again
        unsafe { KillTimer(h, 11) };
        let addr = dir.to_string_lossy().into_owned();
        let fresh = NS_ROWS.with_borrow(|(k, _, v)| *k == addr && !v.is_empty());
        if !fresh {
            ns_ask(h, addr, t!("Чтение элементов панели управления…", "Reading the Control Panel…", ja: "コントロール パネルを読み込んでいます…", pt: "Lendo o Painel de Controle…", zh: "正在读取控制面板…"));
        } else {
            ui::set_note(None);
        }
    } else {
        unsafe { KillTimer(h, 11) };
        ui::set_note(None); // a folder: the status line counts its rows again
    }
    if !desk() { unsafe { ui::ribbon_show(is_net(&dir)) }; } // the 网络 band stands over the devices, and nowhere else
    let Some(rows) = rows_of(&dir) else { return };
    mark("dir read");
    // the search is over: the view the folder had before it comes back (the hits used the details list meanwhile)
    let back = SEARCH_VIEW.swap(-1, Relaxed);
    if back >= 0 { VIEW.store(back as u8, Relaxed); }
    let shown = if is_this_pc(&dir) || is_net(&dir) || addr_view(&dir) { label(&dir) } else { dir.to_string_lossy().into_owned() }; // a shell namespace: named, not addressed
    if !desk() { unsafe { SetWindowTextW(h, w(&shown).as_ptr()) }; }
    let same = ST.with_borrow(|st| st.dir == dir); // a reload keeps the scroll (#281)
    let (list, tab, edit, active, n) = ST.with_borrow_mut(|st| {
        if let Some(t) = st.tabs.get_mut(st.active) { *t = dir.clone(); }
        st.dir = dir.clone(); st.rows = rows;
        size_prefill(&dir, &mut st.rows); // folders an earlier visit measured: no walk needed
        if !NAV.load(Relaxed) { st.hist.visit(dir.clone()); }
        (st.list, st.tab, st.edit, st.active, st.rows.len())
    });
    unsafe { SetWindowTextW(edit, w(&shown).as_ptr()) };
    shellwin::navigated(&dir);
    ui::set_search(None); // a folder again: the pill shows its path
    tab_text(tab, active, &label(&dir), false);
    // Quick access lists the folders opened last: a folder newly opened goes to its top (a reload does not reorder)
    if !desk() && !same && ui::recent_push(&dir) { ui::nav_init(ui::nav_wnd()); }
    ui::nav_dirty(); // the pane highlights where we are
    reset_thumbs();
    if same && !desk() {
        let mut none: LVITEMW = unsafe { std::mem::zeroed() };
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(list, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize); // rows moved: selection would hit others
        put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL
    } else {
        put(list, LVM_DELETEALLITEMS, 0, 0);
        if desk() { desk::fill(list, n); } else { put(list, LVM_SETITEMCOUNT, n, 0); }
    }
    // icon views: the cells moved with the new rows
    if !desk() && back >= 0 { unsafe { apply_view(h, false) }; } // the list is back in the view the folder had
    if !desk() && view() != V_DETAILS { unsafe { InvalidateRect(list, ptr::null(), 1) }; }
    // small icons: the columns are as wide as the longest name of this folder, now that its rows are known
    if !desk() && view() == V_SMALL { unsafe { ui::small_spacing(list) }; }
    // a folder inside a folder is not walked here any more: opening a folder costs its names, nothing else. The sizes
    // come later, for the rows the details list shows and for the row that is picked (timer 13, size_pick).
    if !is_this_pc(&dir) && !is_net(&dir) && !addr_view(&dir) { size_visible(h); }
    if !desk() { unsafe { ui::status_dirty(h) }; } // the strip counts this folder's rows, not a search's hits
    if !desk() { unsafe { thispc::sync() }; } // This PC: its own page instead of the list, in the tile views
    // a real folder is watched while it is open: its stamp is taken here, right after the listing was read, and timer 15
    // compares it again (an archive made by WinRAR, a download finished in the background, a file the shell copied in)
    let real = !is_this_pc(&dir) && !is_net(&dir) && !addr_view(&dir) && zipx::split_zip(&dir).is_none();
    if real && !desk() {
        let seen = fs::metadata(&dir).and_then(|m| m.modified()).ok();
        DIR_SEEN.with(|d| *d.borrow_mut() = Some((dir.to_string_lossy().into_owned(), seen)));
        unsafe { SetTimer(h, 15, 700, None) };
    } else if !desk() {
        DIR_SEEN.with(|d| *d.borrow_mut() = None);
        unsafe { KillTimer(h, 15) };
    }
    mark("load done");
}

/// Asks the rust-search service of drive `d` (see plugins/rust-search): terms in, one path per line out.
/// None = no service for that drive or no access (its pipe is admin-only unless started with --allow).
fn ask(d: char, q: &str) -> Option<String> {
    use std::{fs::OpenOptions, io::{Read, Write}};
    let mut p = OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\rs-search-{d}")).ok()?;
    p.write_all(q.as_bytes()).ok()?;
    let (mut out, mut chunk) = (Vec::new(), [0u8; 1 << 16]);
    // the server ends its reply by hanging up, which surfaces as a read error: treat any error as EOF
    while let Ok(n @ 1..) = p.read(&mut chunk) { out.extend_from_slice(&chunk[..n]); }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Fills the list with search hits from every drive's service. Rows hold absolute paths, so joining them
/// onto the current dir still yields the right file. Blocks the UI for the duration of the query (fast).
/// Never call with ST borrowed.
fn search(h: HWND, q: &str) {
    let mut rows = vec![];
    let mut more = String::new();
    let mut indexed = false; // some drive had a rust-search service
    for d in 'A'..='Z' {
        let Some(reply) = ask(d, q) else { continue };
        indexed = true;
        for line in reply.lines() {
            if line.starts_with("... ") { more = format!(", {}", line.trim_start_matches("... ")); continue; }
            let m = fs::metadata(line).ok();
            rows.push(row(line.to_string(), m.as_ref()));
        }
    }
    if !indexed {
        // no rust-search installed: look through the current folder and below instead
        let (local, cut, flipped) = local_search(&cur_dir(), q);
        if flipped { more = tf!(" для «{}»", " for \u{201C}{}\u{201D}", ja: "「{}」として", pt: " para \u{201C}{}\u{201D}", zh: "（按「{}」）", flip_layout(q)); } // typed in the wrong layout: shown what was meant
        rows = local;
        if cut { more += t!(", остановлено: уточните запрос", ", stopped early: narrow the search", ja: "、中断: 検索範囲を狭めてください", pt: ", interrompido: refine a pesquisa", zh: "，已提前停止：请缩小搜索范围"); }
    }
    let n = rows.len();
    let where_ = if indexed { "" } else { t!(" в этой папке", " in this folder", ja: "（このフォルダー内）", pt: " nesta pasta", zh: "（仅此文件夹）") };
    let title = if n == 0 {
        tf!("поиск: {} - ничего не найдено{}{}", "search: {} - nothing{}{}", ja: "検索: {} - 見つかりません{}{}", pt: "pesquisa: {} - nada encontrado{}{}", zh: "搜索：{} - 无结果{}{}", q, where_, "")
    } else {
        tf!("поиск: {} - совпадений: {}{}{}", "search: {} - {} hits{}{}", ja: "検索: {} - {} 件{}{}", pt: "pesquisa: {} - {} resultados{}{}", zh: "搜索：{} - {} 个结果{}{}", q, n, where_, more)
    };
    ui::set_search(Some(q.to_string()));
    // hits come out as a details list, like Explorer's search window; the folder's own view is remembered, not overwritten
    if view() != V_DETAILS {
        SEARCH_VIEW.store(view() as i32, Relaxed);
        VIEW.store(V_DETAILS, Relaxed); // the file that remembers the folder's view keeps what the user chose
        unsafe { apply_view(h, false) };
    }
    unsafe { SetWindowTextW(h, w(&title).as_ptr()) };
    let list = ST.with_borrow_mut(|st| { st.rows = rows; st.list });
    reset_thumbs();
    put(list, LVM_DELETEALLITEMS, 0, 0);
    put(list, LVM_SETITEMCOUNT, n, 0);
    unsafe { ui::status_dirty(h) }; // the strip counts the hits now, not the folder's files
}

/// The same keys typed in the other layout (QWERTY <-> ЙЦУКЕН): "сфкпщ" -> "cargo", "ljrevtyns" -> "документы".
fn flip_layout(q: &str) -> String {
    let en: Vec<char> = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~".chars().collect();
    let ru: Vec<char> = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ".chars().collect();
    q.chars().map(|c| en.iter().position(|&x| x == c).map(|i| ru[i]).or_else(|| ru.iter().position(|&x| x == c).map(|i| en[i])).unwrap_or(c)).collect()
}

/// Files and folders under `dir` whose name contains `q` (any case), as rows with absolute names. Walks breadth-first and
/// stops after LOCAL_MAX hits or LOCAL_MS so a search from C:\ cannot hang the window. The same walk also matches `q` typed
/// in the other keyboard layout; those hits are used only when `q` itself found nothing.
/// Returns (rows, stopped early, rows are for the other layout).
/// shortcut: blocks the UI while it walks (up to LOCAL_MS); move to a thread if deeper searches are wanted.
fn local_search(dir: &Path, q: &str) -> (Vec<Row>, bool, bool) {
    const LOCAL_MAX: usize = 500;
    const LOCAL_MS: u128 = 1500;
    let (q, t0) = (q.to_lowercase(), std::time::Instant::now());
    let alt = flip_layout(&q);
    let (mut out, mut other, mut queue) = (vec![], vec![], std::collections::VecDeque::from([dir.to_path_buf()]));
    let mut cut = false;
    'walk: while let Some(d) = queue.pop_front() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if out.len() >= LOCAL_MAX || t0.elapsed().as_millis() > LOCAL_MS { cut = true; break 'walk; }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() { queue.push_back(e.path()); } // no junction loops
            let name = e.file_name().to_string_lossy().to_lowercase();
            let hit = |v: &mut Vec<Row>| v.push(row(e.path().to_string_lossy().into_owned(), e.metadata().ok().as_ref()));
            if name.contains(&q) { hit(&mut out); } else if alt != q && other.len() < LOCAL_MAX && name.contains(&alt) { hit(&mut other); }
        }
    }
    if out.is_empty() && !other.is_empty() { (other, cut, true) } else { (out, cut, false) }
}

/// Drops all thumbnails and invalidates in-flight ones; call whenever the rows are replaced.
fn reset_thumbs() {
    GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let himl = ST.with_borrow(|st| st.himl);
    unsafe { ImageList_Remove(himl as _, -1) };
    NET_THUMB.with_borrow_mut(|m| m.clear()); // the copies of Network's device icons went with the rest
    // the list is empty now: the index a row kept is void (the rows may have asked for their picture before this ran,
    // when the view was being set), so they ask again instead of pointing at pictures that are gone
    ST.with_borrow_mut(|st| st.rows.iter_mut().for_each(|r| r.thumb = -2));
}

/// Bytes under `p`, not following junctions or symlinks (they point elsewhere, often back up the tree); stops when `stale`.
fn tree_size(p: &std::path::Path, stale: &dyn Fn() -> bool) -> u64 {
    const REPARSE: u32 = 0x400; // FILE_ATTRIBUTE_REPARSE_POINT
    let Ok(rd) = fs::read_dir(p) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        if stale() { return n; }
        let Ok(m) = e.metadata() else { continue };
        if m.file_attributes() & REPARSE != 0 { continue; }
        n += if m.is_dir() { tree_size(&e.path(), stale) } else { m.len() };
    }
    n
}

/// Sizes already walked, kept across listings: full path -> (the folder's last write time, the bytes under it). The time
/// is the key's freshness: a folder written to is walked again, one left alone is answered from here.
static DIRSIZES: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (u64, u64)>>> = std::sync::Mutex::new(None);
/// Folders waiting for their walk: (era, window, dir, name, the folder's last write time). One thread works through it.
static SIZE_QUEUE: std::sync::Mutex<Option<std::collections::VecDeque<(u32, usize, PathBuf, String, u64)>>> = std::sync::Mutex::new(None);
static SIZING: AtomicBool = AtomicBool::new(false);

fn size_cached(p: &std::path::Path, time: u64) -> Option<u64> {
    let g = DIRSIZES.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref()?.get(p).filter(|(t, _)| *t == time).map(|(_, n)| *n)
}

fn size_store(p: &std::path::Path, time: u64, n: u64) {
    let mut g = DIRSIZES.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(Default::default);
    if m.len() > 4096 { m.clear(); } // a session's worth is plenty: keep it from growing without end
    m.insert(p.to_path_buf(), (time, n));
}

/// Asks for the bytes under the folders of the listing (a folder's own listing never waits for this). The walk runs in
/// the background, one folder at a time, and answers rows through WM_DIRSIZE.
fn size_ask(h: HWND, dir: &PathBuf, names: Vec<String>, times: Vec<u64>) {
    if desk() || dir.parent().is_none() || names.is_empty() { return; } // a drive root's walk is the whole disk
    let (era, hw) = (GEN.load(Relaxed), h as usize);
    {
        let mut q = SIZE_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let q = q.get_or_insert_with(Default::default);
        for (name, time) in names.into_iter().zip(times) {
            if q.iter().any(|(_, _, d, n, _)| *n == name && *d == *dir) { continue; }
            q.push_back((era, hw, dir.clone(), name, time));
        }
    }
    if SIZING.swap(true, Relaxed) { return; } // a walker is already going through the queue
    size_walk();
}

/// Works through SIZE_QUEUE until it is empty. Caller holds SIZING (or has just set it).
fn size_walk() {
    std::thread::spawn(move || {
        loop {
            let job = SIZE_QUEUE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|q| q.pop_front());
            let Some((era, hw, dir, name, time)) = job else { break };
            if GEN.load(Relaxed) != era { continue; } // that listing is gone: nothing needs the number
            let p = dir.join(&name);
            if size_cached(&p, time).is_some() { continue; }
            let n = tree_size(&p, &|| GEN.load(Relaxed) != era);
            if GEN.load(Relaxed) != era { continue; }
            size_store(&p, time, n);
            unsafe { PostMessageW(hw as HWND, WM_DIRSIZE, Box::into_raw(Box::new((era, name, n))) as usize, 0) };
        }
        SIZING.store(false, Relaxed);
        // a row asked while the thread was finishing would otherwise wait for the next listing
        let more = SIZE_QUEUE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|q| !q.is_empty());
        if more && !SIZING.swap(true, Relaxed) { size_walk(); }
    });
}

/// Fills the folders a listing already measured: no walk, just what an earlier visit left.
fn size_prefill(dir: &Path, rows: &mut [Row]) {
    for r in rows.iter_mut() {
        if !r.dir || r.hdr || r.sized { continue; }
        if let Some(n) = size_cached(&dir.join(&r.name), r.time) { r.size = n; r.sized = true; }
    }
}

/// Asks for the sizes of the folders the details list is showing, and only those: a folder scrolled into view gets its
/// number then. The icon views show no folder size, so they cost nothing.
fn size_visible(h: HWND) {
    if desk() || !matches!(view(), V_DETAILS | V_TILES) { return; }
    let (list, dir) = ST.with_borrow(|st| (st.list, st.dir.clone()));
    if list.is_null() { return; }
    let (top, per) = (put(list, LVM_GETTOPINDEX, 0, 0).max(0), put(list, LVM_GETCOUNTPERPAGE, 0, 0).max(0));
    let mut names = vec![];
    let mut times = vec![];
    ST.with_borrow(|st| {
        for i in top..top + per + 1 {
            let Some(r) = st.rows.get(i as usize) else { break };
            if r.dir && !r.hdr && !r.sized { names.push(r.name.clone()); times.push(r.time); }
        }
    });
    if !names.is_empty() { size_ask(h, &dir, names, times); }
}

/// A row was just picked: if it is a folder whose size is not known yet, ask for it now (Explorer reads the size when
/// the folder is selected). Sizes in the icon views come this way, since those views ask for nothing by themselves.
fn size_pick(lp: LPARAM) {
    let nm = unsafe { &*(lp as *const NMLISTVIEW) };
    if nm.hdr.code != LVN_ITEMCHANGED || nm.uChanged & LVIF_STATE == 0 || nm.uNewState & LVIS_SELECTED == 0 { return; }
    let h = unsafe { GetParent(nm.hdr.hwndFrom) };
    let ask = ST.with_borrow(|st| st.rows.get(usize::try_from(nm.iItem).unwrap_or(usize::MAX)).filter(|r| r.dir && !r.hdr && !r.sized).map(|r| (st.dir.clone(), r.name.clone(), r.time)));
    if let Some((dir, name, time)) = ask { size_ask(h, &dir, vec![name], vec![time]); }
}

fn reload(h: HWND) { load(h, cur_dir()); }

/// (list, current dir, full paths of the selected rows)
fn selected() -> (HWND, PathBuf, Vec<PathBuf>) {
    ST.with_borrow(|st| {
        let (mut sel, mut i) = (vec![], -1isize);
        loop {
            i = put(st.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Some(i) = usize::try_from(i).ok() else { break };
            // a row a box has taken off the screen is not there to be deleted, copied or dragged, chosen or not
            if desk() && desk::hidden(i) { continue; }
            let Some(r) = st.rows.get(i) else { break };
            if !r.hdr && !is_ns(&r.name) { sel.push(st.dir.join(&r.name)); } // a namespace row is no file: not deleted, copied or dragged
        }
        (st.list, st.dir.clone(), sel)
    })
}

fn col(list: HWND, i: i32, text: &str, width: i32, right: bool) {
    let mut t = w(text);
    let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT; c.pszText = t.as_mut_ptr(); c.cx = width;
    c.fmt = if right { LVCFMT_RIGHT } else { LVCFMT_LEFT };
    put(list, LVM_INSERTCOLUMNW, i as usize, &c as *const _ as isize);
}

/// Opens a new tab on the current folder.
fn tab_new() {
    let tab = ST.with_borrow_mut(|st| { st.tabs.push(st.dir.clone()); st.active = st.tabs.len() - 1; st.tab });
    tab_text(tab, 0, "", true);
}

/// Opens `dir` in a new tab, staying on the current one (middle click on a folder row).
fn tab_open(dir: PathBuf) {
    let tab = ST.with_borrow_mut(|st| { st.tabs.push(dir); st.tab });
    tab_text(tab, 0, "", true); // insert: the bar repaints with the new tab, the listing stays
}

fn tab_select(h: HWND, i: usize) {
    let dir = ST.with_borrow_mut(|st| { st.active = i; st.tabs[i].clone() });
    load(h, dir);
}

fn tab_close(h: HWND) { let a = ST.with_borrow(|st| st.active); tab_close_at(h, a); }

/// Closes tab `i` (the last one stays). The listing changes only when the active tab was the one closed.
fn tab_close_at(h: HWND, i: usize) {
    let (tab, was_active) = ST.with_borrow_mut(|st| {
        if st.tabs.len() < 2 || i >= st.tabs.len() { return (st.tab, None); }
        st.tabs.remove(i);
        let before = st.active;
        st.active = if i < before { before - 1 } else { before.min(st.tabs.len() - 1) };
        (st.tab, Some(i == before))
    });
    match was_active {
        Some(true) => { let a = ST.with_borrow(|st| st.active); tab_select(h, a); }
        Some(false) => tab_text(tab, 0, "", false),
        None => {}
    }
}

/// The toolbar's view button: steps through the views in turn, like Explorer's own button; the glyph follows. The last
/// step is the round back to the details the windows open with.
fn toggle_view(h: HWND) {
    let next = match view() {
        V_DETAILS => V_LARGE,
        V_LARGE => V_MEDIUM,
        V_MEDIUM => V_SMALL,
        V_SMALL => V_TILES,
        V_TILES => V_LIST,
        _ => V_DETAILS,
    };
    set_view(next);
    // over the hits of a search the buttons only change how they are laid out; the view picked here is the one kept
    if ui::searching() { SEARCH_VIEW.store(-1, Relaxed); }
    unsafe { apply_view(h, true) };
}

/// Address box in search mode ("? terms").
fn search_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    unsafe {
        SetWindowTextW(edit, w("? ").as_ptr());
        SetFocus(edit);
    }
    put(edit, EM_SETSEL, 2, 2);
}

/// Wallpaper for the desktop window.
mod wall {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::{IMAGE_BITMAP, LR_LOADFROMFILE, LoadImageW}};

    /// The part of a bw x bh picture that "fill" shows on a cw x ch screen: centered, cropped to the screen's aspect.
    /// (x, y, w, h) in the picture.
    pub fn fill_src(bw: i32, bh: i32, cw: i32, ch: i32) -> (i32, i32, i32, i32) {
        let (sw, sh) = if bw as i64 * ch as i64 > bh as i64 * cw as i64 { (bh * cw / ch.max(1), bh) } else { (bw, bw * ch / cw.max(1)) };
        ((bw - sw) / 2, (bh - sh) / 2, sw, sh)
    }

    /// Every monitor's rectangle, relative to the virtual screen's top-left (vx, vy).
    pub fn monitors(vx: i32, vy: i32) -> Vec<RECT> {
        unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, lp: isize) -> i32 {
            unsafe { (*(lp as *mut Vec<RECT>)).push(*r) };
            1
        }
        let mut v: Vec<RECT> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as isize) };
        v.iter().map(|r| RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }).collect()
    }

    /// The BMP for the whole virtual screen (vx, vy, cw x ch): scaled with "fill" onto each monitor on its own, so a second
    /// monitor of another size or aspect gets a whole picture too. 0 = no wallpaper file. The bitmap is a DIB section, so the
    /// second value is its pixels (top-down 32 bpp, row `y * cw`), which is what the box bar reads to look as see-through as
    /// the topbar; 0 when there are no pixels to read.
    pub fn load(vx: i32, vy: i32, cw: i32, ch: i32) -> (isize, isize) {
        let Ok(base) = std::env::var("LOCALAPPDATA") else { return (0, 0) };
        let path: Vec<u16> = format!(r"{base}\rs-shell\wallpaper.bmp").encode_utf16().chain([0]).collect();
        unsafe {
            let src = LoadImageW(std::ptr::null_mut(), path.as_ptr(), IMAGE_BITMAP, 0, 0, LR_LOADFROMFILE);
            if src.is_null() { return (0, 0); }
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(src, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
            let screen = GetDC(std::ptr::null_mut());
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = cw;
            bi.bmiHeader.biHeight = -ch; // top-down: a row in memory is a row on screen
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB as u32;
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dst = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if dst.is_null() { DeleteObject(src); ReleaseDC(std::ptr::null_mut(), screen); return (0, 0); }
            let (sdc, ddc) = (CreateCompatibleDC(screen), CreateCompatibleDC(screen));
            let (o1, o2) = (SelectObject(sdc, src), SelectObject(ddc, dst));
            PatBlt(ddc, 0, 0, cw, ch, BLACKNESS); // the gaps between monitors of different heights
            SetStretchBltMode(ddc, HALFTONE);
            let mut mons = monitors(vx, vy);
            if mons.is_empty() { mons.push(RECT { left: 0, top: 0, right: cw, bottom: ch }); }
            for m in mons {
                let (mw, mh) = (m.right - m.left, m.bottom - m.top);
                let (sx, sy, sw, sh) = fill_src(bm.bmWidth, bm.bmHeight, mw, mh);
                StretchBlt(ddc, m.left, m.top, mw, mh, sdc, sx, sy, sw, sh, SRCCOPY);
            }
            SelectObject(sdc, o1); SelectObject(ddc, o2);
            DeleteDC(sdc); DeleteDC(ddc); ReleaseDC(std::ptr::null_mut(), screen); DeleteObject(src);
            (dst as isize, bits as isize)
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn fill_crops_to_the_screen_aspect() {
            assert_eq!(super::fill_src(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
            assert_eq!(super::fill_src(1920, 1080, 1080, 1080), (420, 0, 1080, 1080)); // square screen: the sides go
            assert_eq!(super::fill_src(1920, 1080, 2560, 1080), (0, 135, 1920, 810)); // ultrawide: top and bottom go
            assert_eq!(super::fill_src(100, 100, 0, 0).2, 100); // no division by zero
        }
    }

    pub fn paint(dc: HDC, bmp: isize, cw: i32, ch: i32) {
        unsafe {
            let m = CreateCompatibleDC(dc);
            let old = SelectObject(m, bmp as _);
            BitBlt(dc, 0, 0, cw, ch, m, 0, 0, SRCCOPY);
            SelectObject(m, old);
            DeleteDC(m);
        }
    }
}

/// Shell integration through COM (windows crate): file operations, context menu, drag and drop.
mod sh {
    use std::{cell::RefCell, ffi::c_void, os::windows::ffi::OsStrExt, path::PathBuf};
    use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::{RegisterClipboardFormatW, OpenClipboard, EmptyClipboard, SetClipboardData, CloseClipboard}, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*}}};

    #[derive(Clone, Copy)]
    pub enum Op { Copy, Move, Delete }

    /// [user Desktop, public Desktop] (the user one may be redirected, e.g. to OneDrive).
    pub fn desktop_dirs() -> Vec<PathBuf> {
        [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].iter().filter_map(|id| unsafe {
            let p = SHGetKnownFolderPath(*id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s.map(PathBuf::from)
        }).collect()
    }

    /// A known folder where Windows says it is (it may be moved to another drive). Kept once asked: the answer is the
    /// same for the life of the process, and the left pane asks for all seven of them every time it is rebuilt.
    pub fn known_dir(id: &GUID) -> Option<PathBuf> {
        thread_local! {
            static KNOWN: std::cell::RefCell<std::collections::HashMap<String, PathBuf>> = std::cell::RefCell::new(std::collections::HashMap::new());
        }
        let key = format!("{id:?}");
        if let Some(p) = KNOWN.with_borrow(|m| m.get(&key).cloned()) { return Some(p); }
        let p = unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s.map(PathBuf::from)
        };
        if let Some(p) = &p { KNOWN.with_borrow_mut(|m| { m.insert(key, p.clone()); }); }
        p
    }

    pub fn init() { unsafe { let _ = OleInitialize(None); } }

    // ---------- phones, cameras and other portable (MTP) devices ----------
    // They are not drives: Windows shows them under This PC through the shell. Their folders get readable paths here
    // ("Portable devices\Nothing Phone\Internal storage\DCIM"), mapped to the shell's own parsing names.

    pub const PORTABLE: &str = "Portable devices";

    thread_local! {
        static PARSE: RefCell<std::collections::HashMap<PathBuf, String>> = RefCell::new(std::collections::HashMap::new());
    }

    pub fn is_portable(p: &PathBuf) -> bool { p.starts_with(PORTABLE) }

    unsafe fn name_of(it: &IShellItem, sigdn: SIGDN) -> Option<String> {
        unsafe {
            let p = it.GetDisplayName(sigdn).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        }
    }

    unsafe fn children(parent: &IShellItem) -> Vec<IShellItem> { unsafe {
        let mut out = vec![];
        let Ok(en) = parent.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut got = [None];
            let mut n = 0;
            if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 { break; }
            if let Some(it) = got[0].take() { out.push(it); }
        }
        out
    } }

    /// The devices under This PC that are not drives (no file-system path): phones, cameras, media players.
    /// The shell's own enumeration of This PC is one of the slowest things in the program (~100 ms, and the left pane asks
    /// on every rebuild): the answer is kept for a few seconds, which is far shorter than it takes to plug a phone in and
    /// look for it.
    pub fn portable_devices() -> Vec<String> {
        thread_local! {
            static DEV: std::cell::RefCell<Option<(std::time::Instant, Vec<String>)>> = const { std::cell::RefCell::new(None) };
        }
        if let Some((at, v)) = DEV.with_borrow(|c| c.clone()) {
            if at.elapsed().as_secs() < 3 { return v; }
        }
        let v: Vec<String> = unsafe {
            let Ok(pc) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) else { return vec![] };
            children(&pc).iter().filter_map(|it| {
                use windows::Win32::System::SystemServices::{SFGAO_FILESYSANCESTOR, SFGAO_FILESYSTEM, SFGAO_FOLDER};
                let a = it.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_FILESYSANCESTOR).ok()?.0;
                // drives and known folders carry a file-system path or contain one; a device has neither
                if a & SFGAO_FOLDER.0 == 0 || a & (SFGAO_FILESYSTEM.0 | SFGAO_FILESYSANCESTOR.0) != 0 { return None; }
                let parse = name_of(it, SIGDN_DESKTOPABSOLUTEPARSING)?;
                if !parse.contains(r"\\?\") { return None; } // device paths (\\?\usb#..., \\?\swd#wpdbusenum#...), not shell folders like Network
                let shown = name_of(it, SIGDN_NORMALDISPLAY)?;
                PARSE.with_borrow_mut(|m| m.insert(PathBuf::from(PORTABLE).join(&shown), parse));
                Some(shown)
            }).collect()
        };
        DEV.with_borrow_mut(|c| *c = Some((std::time::Instant::now(), v.clone())));
        v
    }

    /// The rows of a portable-device folder: (name, is folder). None when the device is gone.
    pub fn portable_rows(dir: &PathBuf) -> Option<Vec<(String, bool)>> {
        if dir.as_os_str() == PORTABLE {
            return Some(portable_devices().into_iter().map(|n| (n, true)).collect());
        }
        let parse = PARSE.with_borrow(|m| m.get(dir).cloned()).or_else(|| { portable_devices(); PARSE.with_borrow(|m| m.get(dir).cloned()) })?;
        unsafe {
            let it: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(parse), None).ok()?;
            Some(children(&it).iter().filter_map(|c| {
                let shown = name_of(c, SIGDN_NORMALDISPLAY)?;
                let p = name_of(c, SIGDN_DESKTOPABSOLUTEPARSING)?;
                use windows::Win32::System::SystemServices::SFGAO_FOLDER;
                let folder = c.GetAttributes(SFGAO_FOLDER).is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
                PARSE.with_borrow_mut(|m| m.insert(dir.join(&shown), p));
                Some((shown, folder))
            }).collect())
        }
    }

    /// Opens a file on a device with its default app (the shell copies it out first, as Explorer does).
    pub fn open_portable(h: *mut c_void, p: &PathBuf) -> Result<()> {
        let parse = PARSE.with_borrow(|m| m.get(p).cloned()).ok_or(Error::empty())?;
        unsafe {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(parse), None, &mut pidl, 0, None)?;
            let mut ei = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_IDLIST, hwnd: HWND(h), lpIDList: pidl as *mut c_void, nShow: SW_SHOWNORMAL.0, ..Default::default() };
            let r = ShellExecuteExW(&mut ei);
            CoTaskMemFree(Some(pidl as *const c_void));
            r
        }
    }

    /// The icon Explorer itself draws for a shell item — a cloud drive's own logo, a disk, a phone — as an index into the
    /// shell's large image list, which is the list the tiles and the pane draw from. Asking by PIDL (not by path) is what
    /// gets the logo: the netdisks are ordinary folders on disk, so their path would only ever answer a folder icon.
    unsafe fn icon_of(it: &IShellItem) -> i32 {
        use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_LARGEICON, SHGFI_PIDL, SHGFI_SYSICONINDEX};
        unsafe {
            let Ok(pl) = it.cast::<IPersistIDList>() else { return -1 };
            let Ok(pidl) = pl.GetIDList() else { return -1 };
            let mut fi: SHFILEINFOW = std::mem::zeroed();
            let ok = SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
            CoTaskMemFree(Some(pidl as *const c_void));
            if ok != 0 { fi.iIcon } else { -1 }
        }
    }

    /// The icon the shell gives a parsing name like `::{26EE0668-...}`, as an index into the shell's small image list
    /// (the one the pane draws from). Such an address is not a path, so it is parsed into a PIDL and the icon asked for
    /// that. -1 = the shell has no answer.
    pub fn icon_of_parse(parse: &str) -> i32 {
        use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_PIDL, SHGFI_SMALLICON, SHGFI_SYSICONINDEX};
        unsafe {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(parse), None, &mut pidl, 0, None).is_err() { return -1; }
            let mut fi: SHFILEINFOW = std::mem::zeroed();
            let ok = SHGetFileInfoW(pidl as *const u16, 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
            CoTaskMemFree(Some(pidl as *const c_void));
            if ok != 0 { fi.iIcon } else { -1 }
        }
    }

    /// The shell's own items under This PC besides the drives: cloud drives (Baidu Netdisk, Quark), phones, cameras.
    /// (shown name, parsing name, the file to take the icon from, its icon in the shell's list or -1)
    pub fn pc_items() -> Vec<(String, String, String, i32)> {
        // namespaces that are not "devices": This PC itself, the bin, Network, Control Panel, the user's own folders
        const SKIP: [&str; 5] = [
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            "::{645FF040-5081-101B-9F08-00AA002F954E}",
            "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
            "::{26EE0668-A00A-44D7-9371-BEB064C98683}",
            "::{59031A47-3F72-44A7-89C5-5595FE6B30EE}",
        ];
        unsafe {
            // the known folders are already listed as folders: their own rows would be duplicates
            let mut known: Vec<String> = vec![];
            for id in [&FOLDERID_Objects3D, &FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Music, &FOLDERID_Pictures, &FOLDERID_Videos] {
                if let Some(p) = known_dir(id) { known.push(p.to_string_lossy().to_lowercase()); }
            }
            let Ok(pc) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) else { return vec![] };
            let kids = children(&pc);
            kids.iter().filter_map(|it| {
                let parse = name_of(it, SIGDN_DESKTOPABSOLUTEPARSING)?;
                let up = parse.to_uppercase();
                if up.len() == 3 && up.as_bytes()[1] == b':' { return None; } // a drive: listed above, with its room
                if up.starts_with("\\\\") { return None; } // a share's root: no room to ask for
                if SKIP.iter().any(|s| up.starts_with(&s.to_uppercase())) { return None; }
                // 百度网盘 / 夸克网盘 are registered as real folders under This PC: keep them, drop the known ones
                let fs = name_of(it, SIGDN_FILESYSPATH).unwrap_or_default().to_lowercase();
                if !fs.is_empty() && known.iter().any(|k| fs == *k || fs.starts_with(&format!("{k}\\"))) { return None; }
                let shown = name_of(it, SIGDN_NORMALDISPLAY)?;
                Some((shown, parse, fs, icon_of(it)))
            }).collect()
        }
    }

    /// A shell address page as the shell lists it right now: that page's own name and its rows (shown name, parsing name,
/// icon in the shell's large image list, folder). Control Panel's own address gives the whole panel in one list, the way
/// Explorer's "All Control Panel Items" shows it (系统, 程序和功能, 设备管理器, 字体 …); an address inside it gives that
/// namespace's own items (字体 its fonts, 程序和功能 the installed programs) — the window a double click opens is filled
/// either way. Some layouts list the categories instead (系统和安全, 网络和 Internet …): then each is opened once and its
/// items taken, so the panel reads as one flat list. A few tens of ms; a hanging extension is the only way it takes long.
pub fn ns_items(addr: &str) -> (String, Vec<(String, String, i32, bool, Vec<u8>)>) {
        unsafe {
            // Control Panel's own address is asked for as its known folder: that is the all-items view, one flat list of 44
            // rows. Parsing the address instead lands on the categories (系统和安全, 网络和 Internet …), whose items would then
            // be merged — and an item sits in more than one category, so it came out twice.
            let root = if addr.trim_matches('"').eq_ignore_ascii_case(super::CP) {
                SHGetKnownFolderItem::<IShellItem>(&FOLDERID_ControlPanelFolder, KF_FLAG_DEFAULT, None)
            } else {
                SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(addr), None)
            };
            let Ok(root) = root else { return (String::new(), vec![]) };
            ns_collect(addr, &root)
        }
    }

    /// The same list for a page whose address the shell refuses to parse (字体: "::{26EE0668-…}\0\字体" is no parsing name),
    /// taken from the item's own PIDL.
    pub fn ns_items_of(pidl: &[u8]) -> (String, Vec<(String, String, i32, bool, Vec<u8>)>) {
        unsafe {
            if pidl.is_empty() { return (String::new(), vec![]); }
            let Ok(root) = SHCreateItemFromIDList::<IShellItem>(pidl.as_ptr() as *const ITEMIDLIST) else { return (String::new(), vec![]) };
            ns_collect("", &root)
        }
    }

    fn ns_collect(addr: &str, root: &IShellItem) -> (String, Vec<(String, String, i32, bool, Vec<u8>)>) {
        use windows::Win32::System::SystemServices::SFGAO_FOLDER;
        unsafe {
            let name = name_of(root, SIGDN_NORMALDISPLAY).unwrap_or_default();
            // Control Panel's folder lists its items straight away — the same list Explorer's "All Control Panel Items"
            // view shows (系统, 程序和功能, 设备管理器, 字体 …), font names and installed programs never among them. Older
            // layouts hand out the categories instead (系统和安全, 网络和 Internet …): then each category is opened once
            // and its items are taken, and an item that is itself a folder stays one row.
            let mut src = children(root);
            if src.len() < 10 && super::cp_addr(addr) {
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                let mut flat = vec![];
                for cat in &src {
                    for it in children(cat) {
                        // the same item sits in more than one category: its parsing name says what it is, and an item the
                        // shell gives no parsing name for is told apart by its shown name
                        let mut key = name_of(&it, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default();
                        if key.is_empty() { key = format!("n:{}", name_of(&it, SIGDN_NORMALDISPLAY).unwrap_or_default()); }
                        if !key.trim().is_empty() && !seen.insert(key) { continue; }
                        flat.push(it);
                    }
                }
                if !flat.is_empty() { src = flat; }
            }
            let mut out = vec![];
            for it in &src {
                let shown = name_of(it, SIGDN_NORMALDISPLAY).unwrap_or_default();
                // an item whose only name is a shell address ("::{…}") has no name of its own: no row for it
                if shown.trim().is_empty() || shown.starts_with("::{") || shown.to_lowercase().starts_with("shell:") { continue; }
                let parse = name_of(it, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default();
                let folder = it.GetAttributes(SFGAO_FOLDER).map_or(false, |a| a.0 & SFGAO_FOLDER.0 != 0);
                out.push((shown.trim_end().to_string(), parse, icon_of(it), folder, pidl_of(it)));
            }
            (name, out)
        }
    }

    /// The shell's Network folder as it finds it right now: the computers, printers and media players Windows has
    /// discovered (shown name, parsing name, icon in the shell's large image list). Empty when nothing answers.
    /// The first look in a process costs seconds (the network is searched), the following ones are a few tens of ms.
    pub fn net_items() -> Vec<(String, String, i32)> {
        unsafe {
            let Ok(net) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_NetworkFolder, KF_FLAG_DEFAULT, None) else { return vec![] };
            let Ok(en) = net.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return vec![] };
            let mut out = vec![];
            loop {
                let mut got = [None];
                let mut n = 0u32;
                if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 { break; }
                let Some(it) = got[0].take() else { break };
                let shown = name_of(&it, SIGDN_NORMALDISPLAY).unwrap_or_default();
                // Windows' own "Wireless connect" placeholder in the Network folder has no name: no row for it
                if shown.trim().is_empty() { continue; }
                let parse = name_of(&it, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default();
                out.push((shown.trim_end().to_string(), parse, icon_of(&it)));
            }
            out
        }
    }

    /// Opens a shell namespace item (a control panel item, a font folder, an installed program, a phone) by its parsing name,
    /// through the item's own context menu. SEE_MASK_INVOKEIDLIST asks the menu handler for the default verb: with the ID
    /// list alone the shell found no command for a panel item and the double click did nothing (or came back as an empty
    /// window of this program).
    pub fn open_parse(h: *mut c_void, parse: &str) {
        unsafe {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(parse), None, &mut pidl, 0, None).is_err() || pidl.is_null() { return; }
            let mut ei = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, hwnd: HWND(h), lpIDList: pidl as *mut c_void, nShow: SW_SHOWNORMAL.0, ..Default::default() };
            let _ = ShellExecuteExW(&mut ei);
            CoTaskMemFree(Some(pidl as *const c_void));
        }
    }

    /// A .lnk for `target` at `lnk`: what "add a program to a box" puts on the desktop, so Explorer sees it too.
    pub fn create_shortcut(target: &PathBuf, lnk: &PathBuf) -> Result<()> {
        use windows::Win32::System::Com::IPersistFile;
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
            link.SetPath(PCWSTR(wide(target).as_ptr()))?;
            if let Some(dir) = target.parent() { let _ = link.SetWorkingDirectory(PCWSTR(wide(&dir.to_path_buf()).as_ptr())); }
            let file: IPersistFile = link.cast()?;
            file.Save(PCWSTR(wide(lnk).as_ptr()), true)?;
        }
        Ok(())
    }

    fn wide(p: &PathBuf) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }

    /// Copy / move into `to`, or recycle. Must not be called while ST is borrowed (the shell pumps messages).
    pub fn fileop(h: *mut c_void, op: Op, from: &[PathBuf], to: &PathBuf) -> Result<()> {
        unsafe {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(HWND(h))?;
            fo.SetOperationFlags(if matches!(op, Op::Delete) { FOF_ALLOWUNDO } else { FOF_RENAMEONCOLLISION })?;
            let item = |p: &PathBuf| SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(p).as_ptr()), None);
            let dest = if matches!(op, Op::Delete) { None } else { Some(item(to)?) };
            for p in from {
                let it = item(p)?;
                match (op, &dest) {
                    (Op::Copy, Some(d)) => fo.CopyItem(&it, d, PCWSTR::null(), None)?,
                    (Op::Move, Some(d)) => fo.MoveItem(&it, d, PCWSTR::null(), None)?,
                    _ => fo.DeleteItem(&it, None)?,
                }
            }
            fo.PerformOperations()
        }
    }

    /// Background thumbnail loader: GetImage for each (era, row, path) asked for, result posted to the main window.
    pub fn start_thumbs(main: isize) -> std::sync::mpsc::Sender<(u32, usize, PathBuf)> {
        let (tx, rx) = std::sync::mpsc::channel::<(u32, usize, PathBuf)>();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            for (era, row, path) in rx {
                if era != super::GEN.load(std::sync::atomic::Ordering::Relaxed) { continue; }
                let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(&path).as_ptr()), None) else { continue };
                let Ok(bmp) = f.GetImage(SIZE { cx: super::THUMB, cy: super::THUMB }, SIIGBF_BIGGERSIZEOK) else { continue };
                let padded = pad(bmp.0);
                windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp.0 as _);
                if padded.is_null() { continue; }
                let b = Box::new((era, row, padded as isize));
                let _ = PostMessageW(Some(HWND(main as *mut c_void)), super::WM_THUMB, WPARAM(Box::into_raw(b) as usize), LPARAM(0));
            }
        });
        tx
    }

    /// The item's picture, at most `size` on a side, as an HBITMAP the caller deletes. Blocks: for worker threads.
    pub fn image(path: &PathBuf, size: i32) -> Option<isize> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let bmp = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide(path).as_ptr()), None)
                .and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT));
            CoUninitialize();
            bmp.ok().map(|b| b.0 as isize)
        }
    }

    /// Centers `src` (any size up to THUMB, 32-bit with alpha) on a transparent THUMB x THUMB bitmap: ImageList_Add needs exact sizes.
    unsafe fn pad(src: *mut c_void) -> *mut c_void {
        use windows_sys::Win32::Graphics::Gdi::*;
        unsafe {
            let t = super::THUMB;
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(src as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: t, biHeight: -t, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
            let mut bits = std::ptr::null_mut();
            let dst = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if dst.is_null() { return std::ptr::null_mut(); }
            let (dc, sdc) = (CreateCompatibleDC(std::ptr::null_mut()), CreateCompatibleDC(std::ptr::null_mut()));
            let (o1, o2) = (SelectObject(dc, dst), SelectObject(sdc, src as _));
            BitBlt(dc, (t - bm.bmWidth) / 2, (t - bm.bmHeight) / 2, bm.bmWidth, bm.bmHeight, sdc, 0, 0, SRCCOPY);
            SelectObject(dc, o1); SelectObject(sdc, o2);
            DeleteDC(dc); DeleteDC(sdc);
            dst
        }
    }

    /// Puts `paths` on the system clipboard like Explorer: the shell's own data object plus the "Preferred DropEffect"
    /// marker (copy or cut), so Ctrl+V works in a real Explorer window and in other file managers.
    pub fn clip_set(h: *mut c_void, paths: &[PathBuf], cut: bool) -> Result<()> {
        unsafe {
            let data: IDataObject = ui(HWND(h), paths)?;
            let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
            *(GlobalLock(hg) as *mut u32) = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 };
            let _ = GlobalUnlock(hg);
            let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
            data.SetData(&fmt, &med, true)?; // the data object owns the memory from here
            OleSetClipboard(&data)
        }
    }

    /// What is on the system clipboard as files: (paths, cut?). None = no files there.
    pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
        unsafe {
            let o = OleGetClipboard().ok()?;
            let paths = hdrop_paths(&o).ok().filter(|p| !p.is_empty())?;
            let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let cut = o.GetData(&fmt).ok().is_some_and(|mut m| {
                let p = GlobalLock(m.u.hGlobal) as *const u32;
                let v = if p.is_null() { 0 } else { *p };
                let _ = GlobalUnlock(m.u.hGlobal);
                ReleaseStgMedium(&mut m);
                v & DROPEFFECT_MOVE.0 != 0
            });
            Some((paths, cut))
        }
    }

    pub fn clip_clear() { unsafe { let _ = OleSetClipboard(None); } }

    struct Pidls(Vec<*mut ITEMIDLIST>);
    impl Drop for Pidls { fn drop(&mut self) { for p in &self.0 { unsafe { CoTaskMemFree(Some(*p as *const c_void)) }; } } }

    /// A shell UI object (IContextMenu, IDataObject...) for items that all live in one folder.
    fn ui<T: Interface>(h: HWND, paths: &[PathBuf]) -> Result<T> {
        unsafe {
            let mut abs = Pidls(vec![]);
            for p in paths {
                let mut pidl = std::ptr::null_mut();
                SHParseDisplayName(PCWSTR(wide(p).as_ptr()), None, &mut pidl, 0, None)?;
                abs.0.push(pidl);
            }
            ui_of(h, &abs.0)
        }
    }

    /// The same shell UI object for items given as absolute PIDLs already. A control panel item like 字体 has no parsing
    /// name that parses back ("::{26EE0668-…}\0\字体" is refused by SHParseDisplayName), so its PIDL, kept with the row, is
    /// the only way to open it or to ask for its menu.
    fn ui_of<T: Interface>(h: HWND, abs: &[*mut ITEMIDLIST]) -> Result<T> {
        unsafe {
            if abs.is_empty() { return Err(Error::empty()); }
            let parent: IShellFolder = SHBindToParent(abs[0], None)?;
            let kids: Vec<*const ITEMIDLIST> = abs.iter().map(|&p| ILFindLastID(p) as *const _).collect();
            parent.GetUIObjectOf(h, &kids, None)
        }
    }

    /// The absolute PIDL of a shell item as bytes, to be kept with its row (CoTaskMemFree'd here already).
    pub(crate) fn pidl_of(it: &IShellItem) -> Vec<u8> {
        unsafe {
            let Ok(pl) = it.cast::<IPersistIDList>() else { return vec![] };
            let Ok(p) = pl.GetIDList() else { return vec![] };
            let n = pidl_size(p as *const u8);
            let v = if n > 0 { std::slice::from_raw_parts(p as *const u8, n).to_vec() } else { vec![] };
            CoTaskMemFree(Some(p as *const c_void));
            v
        }
    }

    /// ILGetSize, which windows-sys does not carry: the PIDL is a run of SHITEMID (its first field the item's length) ended
    /// by a zero one that is still two bytes long.
    fn pidl_size(p: *const u8) -> usize {
        unsafe {
            let mut off = 0usize;
            loop {
                let cb = std::ptr::read_unaligned(p.add(off) as *const u16) as usize;
                off += cb;
                if cb == 0 { return off + 2; }
            }
        }
    }

    /// Opens one of those items (a control panel item, a font folder) from its kept PIDL, through its own menu handler.
    pub fn open_pidl(h: *mut c_void, pidl: &[u8]) -> bool {
        if pidl.is_empty() { return false; }
        unsafe {
            let hwnd = HWND(h);
            // The item's own default command (IContextMenu with no verb), the one a double click in Explorer runs: a control
            // panel item like 电源选项 has no "open" on its PIDL for ShellExecuteEx, but its menu has the default command.
            let abs = [pidl.as_ptr() as *mut ITEMIDLIST];
            if let Ok(cm) = ui_of::<IContextMenu>(hwnd, &abs) {
                let ci = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd, lpVerb: PCSTR(std::ptr::null()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
                let before = top_windows();
                if cm.InvokeCommand(&ci).is_ok() {
                    keep_on_screen(before);
                    return true;
                }
            }
            // the menu route refused it: let the shell try the default verb on the ID list itself
            let mut ei = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, hwnd, lpIDList: pidl.as_ptr() as *mut c_void, nShow: SW_SHOWNORMAL.0, ..Default::default() };
            ShellExecuteExW(&mut ei).is_ok()
        }
    }

    thread_local! { static CM2: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) }; }

    /// Forwards owner-draw / init-popup menu messages so submenus like "Send to" get filled in.
    pub fn menu_msg(m: u32, wp: usize, lp: isize) -> bool {
        CM2.with_borrow(|c| c.as_ref().is_some_and(|c| unsafe { c.HandleMenuMsg(m, WPARAM(wp), LPARAM(lp)).is_ok() }))
    }

    /// The real shell context menu for `paths`, so 7-Zip/Git/etc. entries show up. `extra` = our own items on top
    /// (ids above the shell's range); returns the one picked, None when the shell handled the pick or nothing was picked.
    /// The name Windows shows for its own "Send to > Compressed (zipped) folder": the stem of the .ZFSendToTarget file in SendTo.
    pub(crate) fn system_zip_name() -> Option<String> {
        let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\SendTo");
        let f = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ZFSendToTarget")))?;
        f.file_stem().map(|s| s.to_string_lossy().into_owned())
    }

    /// Takes Windows' own zip entry out of the menu: our "Compress to ZIP" is the one. (Menus of other zip tools, 7-Zip etc., stay.)
    unsafe fn hide_system_zip(cm: &IContextMenu, menu: HMENU) {
        use windows::Win32::UI::WindowsAndMessaging::{DeleteMenu, GetMenuItemCount, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
        let Some(name) = system_zip_name() else { return };
        // WM_INITMENUPOPUP: the Send to submenu fills itself only when it is opened
        if let Ok(c2) = cm.cast::<IContextMenu2>() { let _ = unsafe { c2.HandleMenuMsg(0x0117, WPARAM(menu.0 as usize), LPARAM(0)) }; }
        unsafe fn strip(m: HMENU, name: &str) { unsafe {
            for i in (0..GetMenuItemCount(Some(m)).max(0)).rev() {
                let mut b = [0u16; 256];
                let n = GetMenuStringW(m, i as u32, Some(&mut b), MF_BYPOSITION);
                if String::from_utf16_lossy(&b[..n.max(0) as usize]).replace('&', "").eq_ignore_ascii_case(name) {
                    let _ = DeleteMenu(m, i as u32, MF_BYPOSITION);
                    continue;
                }
                let sub = GetSubMenu(m, i);
                if !sub.is_invalid() { strip(sub, name); }
            }
        } }
        unsafe { strip(menu, &name) };
    }

    /// Windows' "Set as desktop background" only knows Explorer's wallpaper: its item keeps its place, its text and every
    /// other item's index (only the id changes), but leads to our own wallpaper path.
    unsafe fn own_wallpaper_item(menu: HMENU) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuStringW, MENU_ITEM_FLAGS, MENUITEMINFOW, MIIM_ID, SetMenuItemInfoW};
        for i in 0..unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32 {
            let mut b = [0u16; 256];
            let n = unsafe { GetMenuStringW(menu, i, Some(&mut b), MENU_ITEM_FLAGS(MF_BYPOSITION.0)) };
            let s = String::from_utf16_lossy(&b[..n.max(0) as usize]).to_lowercase();
            // zh / en / ja (the other languages use the English text)
            if s.contains("桌面背景") || s.contains("desktop background") || s.contains("背景として") {
                let mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_ID, wID: super::MENU_WALLPAPER, ..Default::default() };
                let _ = unsafe { SetMenuItemInfoW(menu, i, true, &mi) };
                return true;
            }
        }
        false
    }

    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); }
        TRUE
    }

    pub(crate) fn top_windows() -> Vec<isize> {
        let mut v: Vec<isize> = vec![];
        unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); }
        v
    }

    /// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly off screen on some
    /// setups. For a few seconds after the command, any new window that sticks out of its monitor is moved back inside.
    pub(crate) fn keep_on_screen(before: Vec<isize>) {
        std::thread::spawn(move || unsafe {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                    let h = HWND(h as *mut c_void);
                    let mut r = RECT::default();
                    if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right <= r.left { continue; }
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                    if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() { continue; }
                    let a = mi.rcWork;
                    if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { continue; } // maximized-like: not a stray dialog
                    let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
                    let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
                    if (x, y) != (r.left, r.top) {
                        let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            }
        });
    }

    /// Moves `h` onto the monitor the cursor is on, centred, when it does not fit in that monitor as a whole: a Control
    /// Panel that Explorer remembers on some other monitor would otherwise open where nobody is looking.
    pub(crate) unsafe fn fit_to_cursor(h: HWND) {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || r.right <= r.left { return; }
        let (w, ht) = (r.right - r.left, r.bottom - r.top);
        let mut pt = POINT::default();
        let mon = if GetCursorPos(&mut pt).is_ok() { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() { return; }
        let a = mi.rcWork;
        if w > a.right - a.left || ht > a.bottom - a.top { return; } // maximized-like: not this window
        if r.left >= a.left && r.top >= a.top && r.right <= a.right && r.bottom <= a.bottom { return; }
        let _ = SetWindowPos(h, None, a.left + (a.right - a.left - w) / 2, a.top + (a.bottom - a.top - ht) / 2, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }

    /// An open Control Panel window of Explorer, in any UI language: a second click brings that one forward instead of
    /// starting Explorer once more (each start is another explorer.exe in a RustShell session).
    pub(crate) fn cp_window() -> Option<HWND> {
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
            unsafe {
                let mut c = [0u16; 64];
                let n = GetClassNameW(h, &mut c);
                if String::from_utf16_lossy(&c[..n.max(0) as usize]) != "CabinetWClass" { return TRUE; }
                let mut t = [0u16; 256];
                let m = GetWindowTextW(h, &mut t);
                let title = String::from_utf16_lossy(&t[..m.max(0) as usize]).to_lowercase();
                const NAMES: [&str; 5] = ["control panel", "панель управления", "コントロール パネル", "painel de controle", "控制面板"];
                if NAMES.iter().any(|name| title.starts_with(name)) {
                    (*(lp.0 as *mut Option<HWND>)).replace(h);
                    return FALSE;
                }
                TRUE
            }
        }
        let mut found: Option<HWND> = None;
        unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)); }
        found
    }

    /// Brings an open Control Panel window forward, on the monitor the cursor is on.
    pub(crate) fn show_cp(h: HWND) {
        unsafe {
            fit_to_cursor(h);
            let _ = SetForegroundWindow(h);
        }
    }

    /// A window the shell opens where it was last time (a Control Panel on another monitor, say) goes onto the monitor the
    /// cursor is on: the one the user is looking at. Its size is kept, it is only centred there.
    pub(crate) fn bring_to_cursor(before: Vec<isize>) {
        std::thread::spawn(move || unsafe {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                    let h = HWND(h as *mut c_void);
                    if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() { continue; }
                    fit_to_cursor(h);
                }
            }
        });
    }

    /// Builds this item's shell menu on a throwaway thread first. On this machine a shell extension (Foxit's
    /// "Convert to PDF", for folders) never returns from QueryContextMenu, and asking on the window's own thread
    /// froze the whole file manager. False = the caller shows the menu rust-explorer builds itself instead.
    pub fn menu_usable(h: *mut c_void, paths: &[PathBuf]) -> bool {
        let (tx, rx) = std::sync::mpsc::channel::<bool>();
        let ps: Vec<PathBuf> = paths.to_vec();
        let hv = h as usize;
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ok = match ui::<IContextMenu>(HWND(hv as *mut c_void), &ps) {
                Ok(cm) => match CreatePopupMenu() {
                    Ok(menu) => { let r = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).is_ok(); let _ = DestroyMenu(menu); r }
                    Err(_) => true,
                },
                Err(_) => true, // a shell error: show() reports it the way it always did
            };
            let _ = tx.send(ok);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() { return false; }
            match rx.recv_timeout(left) {
                Ok(v) => return v,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return true,
            }
        }
    }

    /// Runs one named verb ("properties") of the shell's menu for `parse`: what the ribbon's 属性 hands to Windows.
    pub fn invoke_verb(h: *mut c_void, parse: &str, verb: &str) -> bool {
        unsafe {
            let hwnd = HWND(h);
            let Ok(cm) = ui::<IContextMenu>(hwnd, &[PathBuf::from(parse)]) else { return false };
            let v: Vec<u8> = verb.bytes().chain([0]).collect();
            let ci = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd, lpVerb: PCSTR(v.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
            let before = top_windows();
            let ok = cm.InvokeCommand(&ci).is_ok();
            keep_on_screen(before);
            ok
        }
    }

    /// Text on the system clipboard: the "Copy as path" of the menu built when the shell one cannot be had.
    pub fn copy_text(s: &str) {
        unsafe {
            let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
            let bytes = wide.len() * 2;
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes) else { return };
            let p = GlobalLock(h);
            if p.is_null() { return; }
            std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p as *mut u8, bytes);
            let _ = GlobalUnlock(h);
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0)));
                let _ = CloseClipboard();
            }
        }
    }

    pub fn show(h: *mut c_void, paths: &[PathBuf], extra: &[(u32, &str)]) -> Result<Option<u32>> {
        unsafe {
            let hwnd = HWND(h);
            let cm: IContextMenu = ui(hwnd, paths)?;
            // one picture: "Set as desktop background" becomes a command of ours, the rest of the menu stays as it is
            let wall = paths.len() == 1 && super::is_picture(&paths[0]);
            show_cm(hwnd, cm, extra, wall)
        }
    }

    /// The same menu for items given as the PIDLs kept with their rows (an address page's items: 字体, 程序和功能).
    pub fn show_pidls(h: *mut c_void, pidls: &[Vec<u8>], extra: &[(u32, &str)]) -> Result<Option<u32>> {
        unsafe {
            let hwnd = HWND(h);
            let abs: Vec<*mut ITEMIDLIST> = pidls.iter().filter(|p| !p.is_empty()).map(|p| p.as_ptr() as *mut ITEMIDLIST).collect();
            let cm: IContextMenu = ui_of(hwnd, &abs)?;
            show_cm(hwnd, cm, extra, false)
        }
    }

    fn show_cm(hwnd: HWND, cm: IContextMenu, extra: &[(u32, &str)], one_pic: bool) -> Result<Option<u32>> {
        unsafe {
            let menu = CreatePopupMenu()?;
            // Shift: the extended verbs like in Explorer, "Copy as path" among them (#239)
            let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0; // VK_SHIFT
            let q = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, if shift { CMF_NORMAL | CMF_EXTENDEDVERBS } else { CMF_NORMAL });
            q.ok()?;
            hide_system_zip(&cm, menu);
            let wall = one_pic && own_wallpaper_item(menu);
            if !extra.is_empty() {
                let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
                for (id, text) in extra.iter().rev() {
                    let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
                    let _ = InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(t.as_ptr()));
                }
            }
            CM2.set(cm.cast::<IContextMenu2>().ok());
            let mut pt = POINT::default();
            // The cursor is not readable from another desktop (and once a shell extension misbehaves); the menu then opens on
            // the window instead of not opening at all.
            let mut r = RECT::default();
            if GetCursorPos(&mut pt).is_err() || (pt.x == 0 && pt.y == 0) {
                let _ = GetWindowRect(hwnd, &mut r);
                pt = POINT { x: r.left + 30, y: r.top + 46 };
            }
            // the shell's menu asks for the same two rules as ours: the window in front (a menu tracked for a window behind
            // others never takes the click, and a right click on such a window shows no list at all), and a null
            // message after it lets the opening click go
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
            let _ = PostMessageW(Some(hwnd), 0, WPARAM(0), LPARAM(0));
            CM2.set(None);
            if id > 0 && ((wall && id == super::MENU_WALLPAPER as i32) || extra.iter().any(|e| e.0 as i32 == id)) {
                DestroyMenu(menu)?;
                return Ok(Some(id as u32));
            }
            if id > 0 {
                // ptInvoke: without it dialogs the shell opens ("Open with" > choose another app) land off screen
                let ci = CMINVOKECOMMANDINFOEX {
                    cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_PTINVOKE,
                    hwnd,
                    lpVerb: PCSTR((id - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: pt,
                    ..Default::default()
                };
                let before = top_windows();
                cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO)?;
                keep_on_screen(before);
            }
            DestroyMenu(menu)?;
            Ok(None)
        }
    }

    #[cfg(test)]
    pub fn menu_dump(paths: &[PathBuf]) -> Vec<String> {
        use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
        fn walk(m: HMENU, depth: usize, out: &mut Vec<String>) {
            unsafe {
                for i in 0..GetMenuItemCount(Some(m)).max(0) as u32 {
                    let mut b = [0u16; 256];
                    let n = GetMenuStringW(m, i, Some(&mut b), MF_BYPOSITION);
                    out.push(format!("{}{} (id {})", "  ".repeat(depth), String::from_utf16_lossy(&b[..n.max(0) as usize]), GetMenuItemID(m, i as i32)));
                    let sub = GetSubMenu(m, i as i32);
                    if !sub.is_invalid() { walk(sub, depth + 1, out); }
                }
            }
        }
        let mut out = vec![];
        unsafe {
            let cm: IContextMenu = ui(HWND::default(), paths).unwrap();
            let menu = CreatePopupMenu().unwrap();
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).ok().unwrap();
            hide_system_zip(&cm, menu);
            walk(menu, 0, &mut out);
        }
        out
    }

    /// Starts an OLE drag of `paths` (blocks until dropped).
    pub fn drag(h: *mut c_void, paths: &[PathBuf]) -> Result<()> {
        unsafe {
            let hwnd = HWND(h);
            let data: IDataObject = ui(hwnd, paths)?;
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
            Ok(())
        }
    }

    fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
        unsafe {
            let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let mut med = o.GetData(&fmt)?;
            let hd = HDROP(med.u.hGlobal.0);
            let mut out = vec![];
            for i in 0..DragQueryFileW(hd, u32::MAX, None) {
                let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
                let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
            }
            ReleaseStgMedium(&mut med);
            Ok(out)
        }
    }

    #[implement(IDropTarget)]
    struct DropT { main: isize, own: isize, dragged: std::cell::RefCell<Vec<PathBuf>>, lit: std::cell::Cell<isize> }


    /// Same drive moves, another drive copies, Ctrl forces a copy, like Explorer.
    fn copies(k: MODIFIERKEYS_FLAGS, from: Option<&PathBuf>, to: &std::path::Path) -> bool {
        k.0 & 8 != 0 || from.and_then(|p| p.components().next()) != to.components().next() // 8 = MK_CONTROL
    }

    /// What a drop onto `to` really has to do: nothing for a folder onto itself, or a move into the folder it is in.
    pub(super) fn to_do(paths: Vec<PathBuf>, to: &std::path::Path, copy: bool) -> Vec<PathBuf> {
        paths.into_iter().filter(|p| p != to && (copy || p.parent() != Some(to))).collect()
    }

    impl DropT {
        /// The folder a drop at screen point `pt` goes into, lighting what the pointer is over (#187): a folder of the
        /// left pane, a folder row (or desktop icon), else the folder shown. A ZIP row is a target as well — the second flag
        /// says the drop is added to that archive instead of being filed into a folder.
        fn target(&self, pt: &POINTL) -> Option<(PathBuf, bool)> {
            use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ScreenToClient};
            let mut p = POINT { x: pt.x, y: pt.y };
            let nav = super::ui::nav_window();
            if self.own == nav {
                unsafe { ScreenToClient(nav as _, &mut p) };
                let hit = super::ui::nav_at(p.y);
                super::ui::nav_hot(hit.as_ref().map_or(-1, |h| h.0 as i32));
                return hit.map(|h| (h.1, false));
            }
            let list = super::ST.with_borrow(|st| st.list);
            unsafe { ScreenToClient(list, &mut p) };
            let mut ht: super::LVHITTESTINFO = unsafe { std::mem::zeroed() };
            ht.pt = p;
            let i = super::put(list, super::LVM_HITTEST, 0, &mut ht as *mut _ as isize);
            let row = super::ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| !r.hdr).map(|r| (st.dir.join(&r.name), r.dir)));
            // a folder takes the drop, and so does a ZIP: what is dropped on it goes inside the archive. Any other file is no
            // target of its own — the folder shown is.
            let row = row.and_then(|(p, dir)| {
                if dir || super::is_bin(&p) {
                    Some((p, false))
                } else {
                    super::jobs::into_zip(&p).then_some((p, true))
                }
            });
            // a folder that is being dragged is no target for itself
            let row = row.filter(|(t, _)| !self.dragged.borrow().contains(t));
            self.light(if row.is_some() { i } else { -1 });
            if super::in_zip() { return None; } // nothing can be dropped into an archive this view is inside
            Some(row.unwrap_or((super::cur_dir(), false)))
        }

        fn light(&self, i: isize) {
            let old = self.lit.replace(i);
            if old == i { return; }
            let list = super::ST.with_borrow(|st| st.list);
            for (row, state) in [(old, 0), (i, super::LVIS_DROPHILITED)] {
                if row < 0 { continue; }
                let mut it: super::LVITEMW = unsafe { std::mem::zeroed() };
                it.stateMask = super::LVIS_DROPHILITED;
                it.state = state;
                super::put(list, super::LVM_SETITEMSTATE, row as usize, &it as *const _ as isize);
                super::put(list, super::LVM_REDRAWITEMS, row as usize, row);
            }
        }

        fn unlight(&self) {
            if self.own == super::ui::nav_window() { super::ui::nav_hot(-1); } else { self.light(-1); }
        }

        unsafe fn offer(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) {
            let to = self.target(pt);
            unsafe {
                *e = match to {
                    None => DROPEFFECT_NONE,
                    Some((to, true)) => DROPEFFECT_COPY, // into the archive: a copy, the file stays where it is
                    Some((to, false)) if super::is_bin(&to) => DROPEFFECT_MOVE,
                    Some((to, false)) if copies(k, self.dragged.borrow().first(), &to) => DROPEFFECT_COPY,
                    Some(_) => DROPEFFECT_MOVE,
                }
            };
        }
    }

    impl IDropTarget_Impl for DropT_Impl {
        fn DragEnter(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            *self.dragged.borrow_mut() = o.ok().and_then(hdrop_paths).unwrap_or_default();
            unsafe { self.offer(k, pt, e) };
            Ok(())
        }
        fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            // an icon of ours over a box: the box makes room for it while the pointer moves
            if super::desk::dragging() { super::desk::hold_update(pt.x, pt.y); }
            unsafe { self.offer(k, pt, e) };
            Ok(())
        }
        fn DragLeave(&self) -> Result<()> {
            super::desk::hold_clear();
            self.unlight();
            Ok(())
        }
        fn Drop(&self, o: Ref<'_, IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
            let to = self.target(pt);
            self.unlight();
            if super::desk::dragging() {
                // desktop icons dropped back on the desktop: a move of the icons, not of the files (the dragger finishes it)
                super::desk::hold_snapshot(); // the arrangement on screen, committed once the drag loop ends
                super::desk::dropped_here((pt.x, pt.y));
                unsafe { *e = DROPEFFECT_NONE };
                return Ok(());
            }
            let Some((to, zip)) = to else {
                unsafe { *e = DROPEFFECT_NONE };
                return Ok(());
            };
            if zip {
                // onto a ZIP: what was dropped becomes entries in it (our own packer, so no shell verb is asked for), and the
                // file it came from is left alone — the effect is a copy
                let paths = hdrop_paths(o.ok()?)?;
                unsafe { *e = DROPEFFECT_COPY };
                // a busy packer refuses the second one rather than queueing it: the status line already shows the running job
                let started = super::jobs::add_to_zip(self.main, to, paths);
                if !started {
                    unsafe { *e = DROPEFFECT_NONE };
                }
                return Ok(());
            }
            let paths = hdrop_paths(o.ok()?)?;
            if super::is_bin(&to) {
                // onto the Recycle Bin icon: into the bin, undoable, like Explorer
                unsafe { *e = DROPEFFECT_MOVE };
                let _ = fileop(self.main as *mut c_void, Op::Delete, &paths, &to);
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
                return Ok(());
            }
            if paths.iter().all(|p| super::recycle::bin_item(p).is_some()) {
                unsafe { *e = DROPEFFECT_NONE }; // done here: the source must not delete anything
                let failed = paths.iter().filter(|p| super::recycle::restore_into(p, &to).is_err()).count();
                unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
                return if failed == 0 { Ok(()) } else { Err(E_FAIL.into()) };
            }
            let copy = copies(k, paths.first(), &to);
            let paths = to_do(paths, &to, copy);
            // a name that is already there: ask "replace, or keep both?", the way Explorer does
            let Some(paths) = super::clash::settle(self.main as *mut c_void, paths, &to) else {
                unsafe { *e = DROPEFFECT_NONE };
                return Ok(());
            };
            if paths.is_empty() {
                unsafe { *e = DROPEFFECT_NONE };
                return Ok(());
            }
            unsafe { *e = if copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE } };
            let _ = fileop(self.main as *mut c_void, if copy { Op::Copy } else { Op::Move }, &paths, &to);
            unsafe { let _ = PostMessageW(Some(HWND(self.main as *mut c_void)), super::WM_APP, WPARAM(0), LPARAM(0)); }
            Ok(())
        }
    }

    pub fn register_drop(list: *mut c_void, main: isize) -> Result<()> {
        let t: IDropTarget = DropT { main, own: list as isize, dragged: Default::default(), lit: std::cell::Cell::new(-1) }.into();
        unsafe { RegisterDragDrop(HWND(list), &t) }
    }

    #[cfg(test)]
    mod drop_tests {
        use std::path::PathBuf;

        #[test]
        fn a_drop_that_changes_nothing_is_skipped() {
            let p = |s: &str| PathBuf::from(s);
            let to = p(r"C:\a");
            let list = || vec![p(r"C:\a"), p(r"C:\a\x.txt"), p(r"C:\b\y.txt")];
            assert_eq!(super::to_do(list(), &to, false), [p(r"C:\b\y.txt")]);
            assert_eq!(super::to_do(list(), &to, true), [p(r"C:\a\x.txt"), p(r"C:\b\y.txt")]); // Ctrl: a copy next to it
        }
    }
}


/// The desktop's own logic: icons stay where the user puts them (positions saved per name), dropping one onto a folder
/// icon moves it into the folder, and a host window for Wallpaper Engine (it draws behind the icons).
mod desk {
    #![allow(unsafe_op_in_unsafe_fn)]
    use super::*;
    use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}};
    use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC, HGDIOBJ, ScreenToClient, SelectObject, SetBkMode, DT_LEFT, DT_RIGHT, TRANSPARENT, CreateRoundRectRgn, FrameRgn, FillRgn, BeginPaint, EndPaint, PAINTSTRUCT, GetClipBox, SetWindowRgn, DT_CENTER, SetViewportOrgEx};

    pub const SPAWN_WORKERW: u32 = 0x052C; // what wallpaper apps send to "Progman" to get a window behind the icons
    const KEY: u32 = 0x0001_0001; // rgb(1, 0, 1): the list's background colour, made see-through while a live wallpaper runs

    
    thread_local! {
        static DRAG_FROM: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // our own icon drag: where it started (list coords)
        static DROP_AT: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // ...and where it was dropped (screen coords)
        static WORKERW: Cell<isize> = const { Cell::new(0) };
        static LIVE: Cell<bool> = const { Cell::new(false) }; // a live wallpaper is running in WORKERW
    }

    /// The live-wallpaper window follows the desktop's size (monitors added, removed or resized).
    pub unsafe fn size_workerw(cw: i32, ch: i32) {
        let ww = WORKERW.get() as HWND;
        if !ww.is_null() && IsWindow(ww) != 0 {
            MoveWindow(ww, 0, 0, cw, ch, 1);
        }
    }

    pub fn pos_file() -> PathBuf {
        PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\desktop-icons.txt")
    }

    /// Saved icon positions: name -> (x, y), from the top left of the primary monitor's icon area.
    fn saved() -> HashMap<String, (i32, i32)> {
        fs::read_to_string(pos_file()).unwrap_or_default().lines().filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.to_string()))
        }).map(|(x, y, n): (i32, i32, String)| (n, (x, y))).collect()
    }

    fn names() -> Vec<String> { ST.with_borrow(|st| st.rows.iter().map(|r| r.name.clone()).collect()) }

    /// The primary monitor's rectangle in screen pixels: left, top, width, height.
    fn primary() -> (i32, i32, i32, i32) {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
        unsafe {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut mi) == 0 {
                let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                return (0, 0, sw, sh);
            }
            let r = mi.rcMonitor;
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        }
    }

    /// Where the primary monitor's icon area starts in list pixels. Positions are relative to it, so a monitor plugged in on
    /// the left or a bar on top does not shift the saved icons.
    fn origin() -> (i32, i32) {
        let (vx, vy, ..) = virt();
        (-vx + desk_sides().0 + super::desk_left(), -vy + desk_top())
    }

    /// The list's scroll offset. A list that covers the whole virtual screen can end up scrolled by the desktop window's
    /// own place on that screen, and then a stored position is not the drawn one: drawn = stored - scroll.
    fn scroll(list: HWND) -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        put(list, LVM_GETORIGIN, 0, &mut p as *mut _ as isize);
        (p.x, p.y)
    }

    fn pos(list: HWND, i: usize) -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        put(list, LVM_GETITEMPOSITION, i, &mut p as *mut _ as isize);
        let o = origin();
        let s = scroll(list);
        (p.x - s.0 - o.0, p.y - s.1 - o.1)
    }

    fn set_pos(list: HWND, i: usize, (x, y): (i32, i32)) {
        let o = origin();
        let s = scroll(list);
        let p = POINT { x: x + o.0 + s.0, y: y + o.1 + s.1 };
        put(list, LVM_SETITEMPOSITION32, i, &p as *const _ as isize);
    }

    /// Writes every icon's position (after a move or a fresh layout). A row a box has taken off the screen stands on that
    /// box's title band, not on its cell: the file keeps the cell it had, so unrolling it or dropping it out of its box
    /// later still finds it where it belongs.
    pub fn save(list: HWND) {
        let old = saved();
        let lines: String = names().iter().enumerate().filter_map(|(i, n)| {
            let (x, y) = if hidden(i) { *old.get(n)? } else { pos(list, i) };
            Some(format!("{x}\t{y}\t{n}\n"))
        }).collect();
        let f = pos_file();
        let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = fs::write(f, lines);
    }

    /// The work area of the monitor at `m`; both in desktop window coordinates, (vx, vy) = the virtual screen's corner.
    fn work_area(m: RECT, (vx, vy): (i32, i32)) -> RECT {
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
        let screen = RECT { left: m.left + vx, top: m.top + vy, right: m.right + vx, bottom: m.bottom + vy };
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(MonitorFromRect(&screen, MONITOR_DEFAULTTONEAREST), &mut mi) } == 0 { return m; }
        let r = mi.rcWork;
        RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }
    }

    /// The icon grid: cell size, and the cells that lie wholly on a monitor, in the order new icons take them.
    struct Grid { cx: i32, cy: i32, cells: Vec<(i32, i32)> }

    impl Grid {
        fn of(list: HWND) -> Grid {
            let s = put(list, LVM_GETITEMSPACING, 0, 0) as u32;
            let (cx, cy) = (((s & 0xFFFF) as i32).max(1), ((s >> 16) as i32).max(1));
            let (vx, vy, ..) = virt();
            let o = origin();
            let (.., sw, sh) = primary();
            // the primary monitor first, without the bar's strips; of the others their work area (topbar has a bar there too)
            let (l, r) = desk_sides();
            let mut areas = vec![(0, 0, sw - l - r - super::desk_left(), sh - desk_top() - desk_bottom())];
            areas.extend(super::wall::monitors(vx, vy).iter().filter(|m| (m.left, m.top) != (-vx, -vy)).map(|m| {
                let w = work_area(*m, (vx, vy));
                (w.left - o.0, w.top - o.1, w.right - o.0, w.bottom - o.1)
            }));
            Grid::new(cx, cy, &areas)
        }
        /// `areas`: (left, top, right, bottom), the primary one first.
        fn new(cx: i32, cy: i32, areas: &[(i32, i32, i32, i32)]) -> Grid {
            let mut cells = vec![];
            for &(l, t, r, b) in areas {
                for c in (l + cx - 1).div_euclid(cx)..r.div_euclid(cx) {
                    cells.extend(((t + cy - 1).div_euclid(cy)..b.div_euclid(cy)).map(|row| (c, row)));
                }
            }
            Grid { cx, cy, cells }
        }
        fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) { ((x + self.cx / 2).div_euclid(self.cx), (y + self.cy / 2).div_euclid(self.cy)) }
        /// Nearest cell to a position; None if it is on no monitor (one was unplugged or got smaller).
        fn cell(&self, p: (i32, i32)) -> Option<(i32, i32)> {
            Some(self.nearest(p)).filter(|c| self.cells.contains(c))
        }
        fn at(&self, (c, r): (i32, i32)) -> (i32, i32) { (c * self.cx, r * self.cy) }
        /// Free cell nearest to `want`; with no wish the first free one going down the columns, like Windows.
        fn free(&self, taken: &HashSet<(i32, i32)>, want: Option<(i32, i32)>) -> (i32, i32) {
            let mut all = self.cells.iter().copied().filter(|c| !taken.contains(c));
            match want {
                Some((wc, wr)) => all.min_by_key(|&(c, r)| (c - wc).pow(2) + (r - wr).pow(2)),
                None => all.next(),
            }
            .unwrap_or((0, 0))
        }
    }

    /// Fills the (non-virtual) desktop list with `n` rows and puts every icon on its saved cell, new ones on free cells.
    pub fn fill(list: HWND, n: usize) {
        for i in 0..n {
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            it.mask = LVIF_TEXT | LVIF_IMAGE;
            it.iItem = i as i32;
            it.pszText = usize::MAX as *mut u16; // LPSTR_TEXTCALLBACKW: text and icon come from LVN_GETDISPINFO
            it.iImage = -1; // I_IMAGECALLBACK
            put(list, LVM_INSERTITEMW, 0, &it as *const _ as isize);
        }
        relayout(list);
    }

    pub fn relayout(list: HWND) {
        crate::deskmag::cancel(); // the cells are about to move under the copy
        FHID.with(|h| h.borrow_mut().clear()); // last layout's hidden rows: whoever is on the screen again is drawn again
        let names = names();

        // not filled yet: saving now would wipe the saved positions
        if names.is_empty() || put(list, LVM_GETITEMCOUNT, 0, 0) as usize != names.len() { return; }
        let (g, old) = (Grid::of(list), saved());
        // no file yet: the first layout sorts the desktop into boxes (the file is then written, so this happens once)
        fences_init();
        // the boxes belong to a screen of a certain size: after a monitor came or went, the pass that follows puts them
        // back where they stood on this one, or fits them inside a screen they have never stood on
        fence_monitors(list);
        let boxes = !bare(); // a bare desktop draws no boxes and keeps every icon on its own cell
        if boxes && !fence_file().exists() { fence_classify(&names, list); }
        // a bare desktop is packed once into a tidy grid: the cells the boxes held leave a ragged field behind
        if !boxes {
            let once = fence_file().with_file_name("desktop-bare-packed.txt");
            if !once.exists() {
                pack_icons(list);
                let _ = fs::write(&once, "1");
                return;
            }
        }
        // a box that grew taller, or lost icons, must not stay scrolled past its last row
        FENCES.with(|v| for f in v.borrow_mut().iter_mut() {
            let m = fence_scroll_max(f);
            f.scroll = f.scroll.clamp(0, m);
        });
        // the boxes own their cells, and the icons inside them sit on the box's own cells
        let (mut taken, inside) = if boxes {
            let reserved = fence_cells(&g);
            let mut inside_set = HashSet::new();
            let inside = fence_place(list, &g, &names, &mut inside_set);
            let mut taken = reserved;
            taken.extend(inside_set);
            (taken, inside)
        } else {
            (HashSet::new(), HashSet::new())
        };
        // where the icons actually came to rest, so the boxes follow them if the list scrolled in the meantime
        let off = FENCES.with(|v| v.borrow().iter().find_map(|f| {
            f.items.iter().enumerate().find_map(|(k, n)| {
                let i = names.iter().position(|x| x == n)?;
                let want = member_pos(f, k, &g)?;
                let p = pos(list, i);
                // only a nudge is a real offset: anything bigger means that icon was clamped or parked, and letting it
                // through would drag every box off the screen
                let d = (p.0 - want.0, p.1 - want.1);
                (d.0.abs() < g.cx && d.1.abs() < g.cy).then_some(d)
            })
        }));
        FOFF.set(off.unwrap_or((0, 0)));

        let mut later = vec![];
        for (i, name) in names.iter().enumerate() {
            if inside.contains(&i) { continue; }
            match old.get(name).and_then(|&p| g.cell(p)).filter(|c| !taken.contains(c)) {
                Some(c) => { taken.insert(c); set_pos(list, i, g.at(c)); }
                None => later.push(i),
            }
        }
        // a screen not settled yet (boot) must not overwrite the saved layout (#288)
        let only_new = !later.is_empty() && later.iter().all(|&i| !old.contains_key(&names[i]));
        for i in later {
            let c = g.free(&taken, None);
            taken.insert(c);
            set_pos(list, i, g.at(c));
        }
        if only_new { save(list); }
        fence_invalidate();
        fences_fit(list);
    }

    // ---------- moving icons ----------

    /// Our own drag of desktop icons starts (`from` in list coordinates).
    pub fn drag_start(from: (i32, i32)) { DRAG_FROM.set(Some(from)); DROP_AT.set(None); }
    /// Moves icons that OLE cannot drag: waits for the button, then places them.
    pub fn drag_icon(h: HWND, list: HWND) {
        unsafe {
            SetCapture(h as _);
            let mut m: MSG = std::mem::zeroed();
            while GetCapture() == h as _ && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
                if m.message == WM_LBUTTONUP { break; }
                DispatchMessageW(&m);
            }
            ReleaseCapture();
        }
        drag_end(h, list);
    }
    pub fn dragging() -> bool { DRAG_FROM.get().is_some() }
    /// Called by the drop target: the drag ended on the desktop itself at screen point `at`.
    pub fn dropped_here(at: (i32, i32)) { DROP_AT.set(Some(at)); }

    /// After the drag: on a folder icon (not one of the dragged) the selection moves into that folder; anywhere else the
    /// icons move by the drag distance, snapped to the grid, each to the nearest free cell. true = handled here.
    pub fn drag_end(h: HWND, list: HWND) -> bool {
        let r = drag_end_inner(h, list);
        hold_reset(); // the drag is over: nothing of its preview or of the icons it carried may outlive it
        r
    }

    fn drag_end_inner(h: HWND, list: HWND) -> bool {
        let Some(from) = DRAG_FROM.take() else { return false };
        // normally our drop target recorded where it ended; over a live wallpaper OLE never reaches it (the wallpaper window of
        // another process is under the pointer), so then: the pointer is over our desktop window = the drop was on the desktop
        let at = DROP_AT.take().or_else(|| unsafe {
            let mut c = POINT { x: 0, y: 0 };
            GetCursorPos(&mut c);
            (GetAncestor(WindowFromPoint(c), GA_ROOT) == h).then_some((c.x, c.y))
        });
        let Some(at) = at else { return false };
        let mut pt = POINT { x: at.0, y: at.1 };
        unsafe { ScreenToClient(list, &mut pt) };
        let (_, dir, paths) = selected();
        let mut sel = vec![];
        let mut i = -1isize;
        loop {
            i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 { break; }
            sel.push(i as usize);
        }
        // onto a folder icon
        let mut ht: LVHITTESTINFO = unsafe { std::mem::zeroed() };
        ht.pt = pt;
        let tgt = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        if tgt >= 0 && !sel.contains(&(tgt as usize)) && !hidden(tgt as usize) {
            let target = ST.with_borrow(|st| st.rows.get(tgt as usize).filter(|r| r.dir || r.name == BIN).map(|r| st.dir.join(&r.name)));
            if let Some(t) = target.filter(|_| !paths.is_empty()) {
                let bin = is_bin(&t); // onto the Recycle Bin icon: into the bin, no question
                let op = if bin { sh::Op::Delete } else { sh::Op::Move };
                let paths = if bin { paths } else {
                    // a name that is already in that folder: "replace, or keep both?" instead of silently renaming
                    let Some(p) = super::clash::settle(h, paths, &t) else { return true };
                    if p.is_empty() { return true; }
                    p
                };
                let _ = sh::fileop(h as _, op, &paths, &t);
                let _ = dir;
                unsafe { PostMessageW(h, WM_APP, 0, 0) }; // reload: the moved icons are gone from here
                return true;
            }
        }
        // over a box the drag previewed an arrangement: the drop takes that one, cells and all (no snapping to free
        // cells on the desk, which would tear the icon out of the box it was dropped into)
        if hold_commit(list) { return true; }
        let g = Grid::of(list);
        let n = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let mut taken: HashSet<(i32, i32)> = (0..n).filter(|i| !sel.contains(i)).filter_map(|i| g.cell(pos(list, i))).collect();
        let (dx, dy) = (pt.x - from.0, pt.y - from.1);
        for &i in &sel {
            let (x, y) = pos(list, i);
            // taken, or off every monitor: the nearest free cell
            let c = g.cell((x + dx, y + dy)).filter(|c| !taken.contains(c)).unwrap_or_else(|| g.free(&taken, Some(g.nearest((x + dx, y + dy)))));
            taken.insert(c);
            set_pos(list, i, g.at(c));
        }
        save(list);
        // dropped on a box: the icons join that category, dropped elsewhere they leave theirs
        let moved: Vec<String> = sel.iter().filter_map(|&i| ST.with_borrow(|st| st.rows.get(i).map(|r| r.name.clone()))).collect();
        fence_drop(list, (pt.x, pt.y), &moved);
        true
    }

    /// Forgets everything a drag left behind, committed or not: the previewed order, the rows it kept off the screen and
    /// the icons it carried.
    pub fn hold_reset() {
        HDROP.with(|h| *h.borrow_mut() = None);
        HOLD.with(|h| *h.borrow_mut() = None);
        FHOLD.with(|v| v.borrow_mut().clear());
        HDRAG.with(|v| *v.borrow_mut() = Vec::new());
        slot_hide();
    }

    // ---------- fences: boxes that keep a category of icons together (what 360's desktop organiser does) ----------

    /// A box on the desktop: `w` x `h` icon cells, its top-left corner at (x, y) in the icon area's own pixels. The
    /// first row carries the title, the rest hold icons. Pixels, not cells, so a box can be moved by any amount and
    /// still keep its icons exactly where they were drawn.
    /// `fold` rolls the box up to its title bar: its icons are parked off the desktop (they stay members, so expanding
    /// it brings them back to the same cells), and only the band is drawn.
    #[derive(Clone)]
    pub struct Fence { name: String, x: i32, y: i32, w: i32, h: i32, op: i32, fold: bool, items: Vec<String>, scroll: i32 }

    /// A box while one of its icons is in the air: `order` is the arrangement the box would take if the button came up
    /// now, `names` the icons being dragged. They leave the screen, so their cell reads as an empty slot, and the icons
    /// that used to stand after it have already moved up one — the make-room feedback of a phone's home screen.
    #[derive(Clone)]
    struct Hold { fence: usize, order: Vec<String>, names: Vec<String> }

    thread_local! {
        static FENCES: RefCell<Vec<Fence>> = const { RefCell::new(Vec::new()) };
        static FLOADED: Cell<bool> = const { Cell::new(false) };
        static FEDIT: Cell<isize> = const { Cell::new(0) }; // the rename box, while it is up
        static FEDIT_OLD: Cell<isize> = const { Cell::new(0) };
        static FEDIT_AT: Cell<i32> = const { Cell::new(-1) };
        static LIST_OLD: Cell<isize> = const { Cell::new(0) }; // the list's own procedure, called back after ours
        static FENW: Cell<isize> = const { Cell::new(0) }; // the window the boxes are drawn in, over the icon list
        // where that window sits in the icon area's own pixels: it is kept no bigger than the boxes it carries, so a
        // repaint costs what the boxes cost rather than what the screen costs (a layered window is always painted whole)
        static FORGIN: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
        static FSIZE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
        // the slot a dragged icon would drop into: a window of its own, one cell big. The frame layer repaints whole
        // whatever part is asked for, so a slot drawn there made every box on the desk blink on each cell crossed; this
        // one is a cell, and moving it is nothing.
        static FSLOT: Cell<isize> = const { Cell::new(0) };
        // the dashed outline a box shows while its title is carried: a window of its own, the size of the box. The frame
        // layer is painted whole however small a part of it is asked for, and its first step is to set all of itself back
        // to the colour key — so an outline drawn there made every box on the desk blink on every mouse move. This one is
        // moved and never repainted (its dashes are fixed by its size), so a drag costs nothing but the move.
        static FDASH: Cell<isize> = const { Cell::new(0) };
        static FOFF: Cell<(i32, i32)> = const { Cell::new((0, 0)) }; // where the icons really ended up, against their cells
        static FSEL: Cell<usize> = const { Cell::new(usize::MAX) }; // the box the last click landed in (MAX = none)
        // the boxes a ctrl click added to the one under the pointer: they are painted as selected and carried together,
        // so a row of boxes can be put somewhere else without dragging each one on its own
        static FMULT: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        // the edges the dashed outline draws, in its own client pixels: a carried group shows one outline per box
        static FDASHR: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
        // the box under the mouse: (index, dx, dy, dw, dh, mode) — 1 = dragged, 2 = resized, 0 = no drag.
        // While a box moves only it is repainted; its icons take their new cells when the button comes up.
        static FDRAG: Cell<(usize, i32, i32, i32, i32, u8)> = const { Cell::new((usize::MAX, 0, 0, 0, 0, 0)) };
        // a box being moved by its title keeps its place until the button comes up; what travels with the pointer is this
        // dashed outline, standing where the box would settle (already snapped, so the landing is visible before it lands)
        static FDRAG_RECT: Cell<Option<RECT>> = const { Cell::new(None) };
        static FGAP: Cell<i32> = const { Cell::new(3) }; // the air two boxes keep between them, and from the screen's edges
        static FSET_WIN: Cell<isize> = const { Cell::new(0) }; // the settings window, while it is up
        static FSET_AT: Cell<usize> = const { Cell::new(usize::MAX) }; // the box it belongs to
        static FSET_DRAG: Cell<i32> = const { Cell::new(0) }; // 1 = the gap slider is under the button
    static FSET_MOVE: Cell<(i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0)) }; // dragging the settings plate: cursor and corner when it started
        // the rows the boxes have taken off the screen (rolled up, or scrolled past): nothing is painted for them and a
        // click on one is a click on the desktop, so a rolled-up box really is out of the way on any screen
        static FHID: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        // the icons in the air over a box (they paint nothing: their cell is the gap a drop would fill), and the order
        // the box shows meanwhile; HDROP keeps the arrangement a drop just committed, because the drag loop ends only
        // after DragLeave has already taken the preview down
        static FHOLD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        static HOLD: RefCell<Option<Hold>> = const { RefCell::new(None) };
        static HDROP: RefCell<Option<(usize, Vec<String>, Vec<String>)>> = const { RefCell::new(None) };
        // the icons this drag picked up, read once when the pointer first comes over a box: the list can widen or drop
        // its selection while the drag is under way, and the arrangement has to keep carrying the same icons throughout
        static HDRAG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn mixc(a: u32, b: u32, t: f32) -> u32 {
        let m = |sh: u32| (((a >> sh) & 0xFF) as f32 * (1.0 - t) + ((b >> sh) & 0xFF) as f32 * t).round() as u32 & 0xFF;
        m(0) | (m(8) << 8) | (m(16) << 16)
    }

    /// The hairline a box's frame is drawn with: the palette's divider, softened into the plate. On a dark plate that same mix
    /// stood out as the heaviest edge on the desktop — 1 px of near black against a bright wallpaper reads harder than the
    /// plate it belongs to — so there it is lifted toward the palette's dim ink. A light plate keeps the old hairline: on it
    /// the dark line *is* the shape rather than a weight.
    fn fence_line() -> u32 {
        let pal = ui::pal();
        let line = mixc(pal.bg, pal.line, 0.55);
        if rustshell_common::style::palette_dark() { mixc(line, pal.dim, 0.34) } else { line }
    }

    /// How much 炫彩 underlay a box's title bar takes: the macOS shape with a dark plate, at whatever strength Settings gives
    /// the top bar (0 = none). Any other look leaves the band flat, so a box never wears a rainbow the bar above it lacks.
    fn fence_aurora() -> u8 {
        if rustshell_common::style::dark_macos() { rustshell_common::style::aurora() } else { 0 }
    }

    /// The ramp a box's title bar wears at `under` (see `fence_aurora`), sampled where the rainbow actually stands: the top
    /// bar and the boxes both ask `aurora_at` with their own x over the primary screen's width, so a band shows the slice of
    /// the rainbow hanging over that box. Two boxes side by side then read as two pieces of one rainbow, and a narrow box
    /// gets a quiet stretch of it instead of a whole rainbow squeezed into 40 px.
    ///
    /// Two conversions are needed on the way: the boxes are painted in the desk's own pixels, which run from the virtual
    /// screen's corner rather than the primary one, so the primary's left edge has to come off before the x means anything;
    /// and the shared rainbow works in packed `0xRRGGBB` while the plates are filled from a COLORREF, so its byte order is
    /// turned round again on the way out.
    fn fence_ramp(head: RECT, band: i32, under: u8) -> [(f32, u32); 5] {
        let pal = ui::pal();
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
        let lift = -unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let (w, y) = ((head.right - head.left).max(1), band / 2);
        let swap = |c: u32| (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF);
        std::array::from_fn(|k| {
            let t = k as f32 / 4.0;
            let x = head.left + (w as f32 * t) as i32 - lift;
            // the depth is taken over the band's own height, so every box's title bar carries the same top-to-bottom shade
            let u = rustshell_common::style::aurora_mix(swap(pal.bg), rustshell_common::style::aurora_at(x, y, sw, band), under, true);
            (t, swap(u))
        })
    }

    fn fence_file() -> PathBuf {
        PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join(r"rust-explorer\desktop-fences.txt")
    }

    // ---------- bare desktop ----------
    //
    // The boxes can be switched off: the icons then stand on the wallpaper as on a Mac, and their groups are kept in the
    // file, waiting for the boxes to come back. The marker file remembers the choice.

    thread_local! { static BARE: Cell<i8> = const { Cell::new(-1) }; } // -1 not read yet, 0 boxes shown, 1 bare

    fn bare_marker() -> PathBuf {
        fence_file().with_file_name("desktop-bare.txt")
    }

    fn bare() -> bool {
        BARE.with(|b| match b.get() {
            -1 => {
                let v = bare_marker().exists();
                b.set(v as i8);
                v
            }
            v => v != 0,
        })
    }

    fn set_bare(on: bool) {
        let p = bare_marker();
        let _ = if on {
            fs::create_dir_all(p.parent().unwrap_or(&p)).and_then(|_| fs::write(&p, "1"))
        } else {
            fs::remove_file(&p)
        };
        BARE.set(on as i8);
    }

    /// A tidy grid down the right edge (the way a Mac starts out): every icon on its own cell, columns right to left.
    /// Called when the boxes go away, because the cells the boxes held make a ragged field once the frames are gone.
    fn pack_icons(list: HWND) {
        let names = names();
        if names.is_empty() || unsafe { put(list, LVM_GETITEMCOUNT, 0, 0) } as usize != names.len() { return; }
        let g = Grid::of(list);
        let (.., sw, sh) = primary();
        let (l, r) = desk_sides();
        let cols = ((sw - l - r - super::desk_left()) / g.cx).max(3);
        let max_rows = ((sh - desk_top() - desk_bottom()) / g.cy).max(2);
        let (mut col, mut row) = (cols - 1, 0);
        for (i, _) in names.iter().enumerate() {
            if row >= max_rows {
                row = 0;
                col -= 1;
                if col < 0 { break; } // no room left: the rest keep their cells
            }
            unsafe { set_pos(list, i, (col * g.cx, row * g.cy)) };
            row += 1;
        }
        unsafe { save(list) };
    }

    /// One box as the file keeps it.
    fn fence_text(f: &Fence) -> String {
        format!("F4\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", f.name, f.x, f.y, f.w, f.h, f.op, f.fold as i32, f.items.join("\u{1}"))
    }

    fn fence_save() {
        let mut s = format!("G\t{}\n", FGAP.get());
        FENCES.with(|v| for f in v.borrow().iter() { s.push_str(&fence_text(f)); });
        let p = fence_file();
        let _ = fs::create_dir_all(p.parent().unwrap_or(&p));
        let _ = fs::write(p, s);
    }

    /// One line of a fence file, in any of the versions it has had.
    fn fence_parse(l: &str) -> Option<Fence> {
        let p: Vec<&str> = l.split('\t').collect();
        if p.is_empty() || p[0] == "G" || p[0] == "M" || p[0] == "C" || p.len() < 6 { return None; }
        // F2 stores pixels; an older "F" line stores icon cells (75 x 79), converted once here
        let (x, y) = match p[0] {
            "F4" | "F3" | "F2" => (p[2].parse::<i32>().ok()?, p[3].parse::<i32>().ok()?),
            "F" => (p[2].parse::<i32>().ok()? * 75, p[3].parse::<i32>().ok()? * 79),
            _ => return None,
        };
        // F3 carries the box's own glass opacity, F4 also whether it is rolled up; older lines get the defaults
        let (op, fold, items) = match p[0] {
            "F4" => (p[6].parse::<i32>().ok().unwrap_or(40).clamp(0, 100), p.get(7).is_some_and(|v| *v == "1"), p.get(8)),
            "F3" => (p[6].parse::<i32>().ok().unwrap_or(40).clamp(0, 100), false, p.get(7)),
            _ => (40, false, p.get(6)),
        };
        Some(Fence {
            name: p[1].to_string(),
            x: x.max(0), y: y.max(0),
            w: p[4].parse::<i32>().ok()?.clamp(2, 12), h: p[5].parse::<i32>().ok()?.clamp(2, 24),
            op, fold,
            items: items.map(|s| s.split('\u{1}').filter(|x| !x.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
            scroll: 0,
        })
    }

    fn fence_read() -> Vec<Fence> {
        fs::read_to_string(fence_file()).unwrap_or_default().lines().filter_map(|l| {
            let p: Vec<&str> = l.split('\t').collect();
            // the gap is one rule for every box, so it has a line of its own
            if p.first() == Some(&"G") {
                if let Some(v) = p.get(1).and_then(|v| v.parse::<i32>().ok()) { FGAP.set(v.clamp(0, 20)); }
                return None;
            }
            fence_parse(l)
        }).collect()
    }

    // ---------- the desk on more than one screen ----------
    //
    // A box is stored in the primary monitor's own icon pixels, so a screen taking over from a bigger one (a laptop
    // after the 4K it was docked to) leaves every box past its right or bottom edge: unreachable, and the icon list is
    // dragged out with them. What a screen held is written down when the desk leaves it, keyed by that screen's own size,
    // so the boxes go back where they stood when it comes back — and a screen they have never stood on has them fitted
    // inside it.

    fn mon_file() -> PathBuf { fence_file().with_file_name("desktop-fences-monitors.txt") }

    /// The primary monitor's size, which is what a set of box positions belongs to.
    fn mon_now() -> String {
        let (.., sw, sh) = primary();
        format!("{sw}x{sh}")
    }

    fn mon_read() -> (String, Vec<(String, Vec<Fence>)>) {
        let mut cur = String::new();
        let mut out: Vec<(String, Vec<Fence>)> = Vec::new();
        for l in fs::read_to_string(mon_file()).unwrap_or_default().lines() {
            let p: Vec<&str> = l.split('\t').collect();
            match p.first().copied() {
                Some("C") if p.len() > 1 => cur = p[1].to_string(),
                Some("M") if p.len() > 1 => out.push((p[1].to_string(), vec![])),
                _ => {
                    if let Some(f) = fence_parse(l) {
                        if let Some(last) = out.last_mut() { last.1.push(f); }
                    }
                }
            }
        }
        (cur, out)
    }

    fn mon_write(cur: &str, blocks: &[(String, Vec<Fence>)]) {
        let mut s = format!("C\t{cur}\n");
        for (k, v) in blocks {
            s.push_str(&format!("M\t{k}\n"));
            for f in v { s.push_str(&fence_text(f)); }
        }
        let p = mon_file();
        let _ = fs::create_dir_all(p.parent().unwrap_or(&p));
        let _ = fs::write(p, s);
    }

    /// The boxes as they stand, without their members: a screen's memory of where the boxes stood says nothing about
    /// which icons were in them, so it does not carry that (the file stays a few lines a screen).
    fn fence_snapshot() -> Vec<Fence> {
        FENCES.with(|v| v.borrow().iter().map(|f| Fence { items: vec![], ..f.clone() }).collect())
    }

    /// A box's own rectangle in the icon area's pixels, whether or not it is being dragged.
    fn fence_body(g: &Grid, f: &Fence) -> RECT {
        RECT {
            left: f.x - fence_pad(g), top: f.y,
            right: f.x + f.w * g.cx, bottom: f.y + fence_draw_h(g, f),
        }
    }

    /// Two boxes drawn over each other.
    fn fence_hit(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && (a.top - ui::sc(6)) < b.bottom && (b.top - ui::sc(6)) < a.bottom
    }

    /// Fits every box inside the primary monitor's own icon area, shrinking one that is wider or taller than that screen
    /// altogether (a box laid out on a 4K screen is 6 cells wide; a laptop screen holds fewer). true = something moved.
    fn fence_fit_screen(list: HWND) -> bool {
        if list.is_null() { return false; }
        let g = Grid::of(list);
        let (l, _top, r, b) = fence_area();
        let l = l + fence_pad(&g);
        let mut moved = false;
        FENCES.with(|v| {
            for f in v.borrow_mut().iter_mut() {
                let w = f.w.min(((r - l) / g.cx.max(1)).clamp(2, 12));
                if w != f.w { f.w = w; moved = true; }
                // as many rows as still stand inside the screen from where the box starts
                let mut h = f.h;
                while h > 2 && f.y + fence_draw_h(&g, &Fence { h, ..f.clone() }) > b { h -= 1; }
                if h != f.h { f.h = h; moved = true; }
                let (x, y) = (f.x.clamp(l, (r - f.w * g.cx).max(l)), f.y);
                if x != f.x { f.x = x; moved = true; }
                let y = y.min((b - fence_draw_h(&g, f)).max(0));
                if y != f.y { f.y = y; moved = true; }
            }
        });
        moved
    }

    /// Brings the whole desk in on a screen smaller than the one the boxes were laid out on: every box moves by the same
    /// amount, so the arrangement the user built (two columns, boxes stacked in pairs) survives, only pushed in.
    fn fence_shift_screen(list: HWND) {
        if list.is_null() { return; }
        let g = Grid::of(list);
        let (l, _top, r, b) = fence_area();
        let (l, r) = (l + fence_pad(&g), r - ui::sc(2));
        let bodies = FENCES.with(|v| v.borrow().iter().map(|f| fence_body(&g, f)).collect::<Vec<_>>());
        if bodies.is_empty() { return; }
        let u = bodies.iter().fold(RECT { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN }, |a, q| RECT {
            left: a.left.min(q.left), top: a.top.min(q.top), right: a.right.max(q.right), bottom: a.bottom.max(q.bottom),
        });
        let mut dx = if u.right > r { r - u.right } else { 0 };
        if u.left + dx < l { dx += l - (u.left + dx); }
        let mut dy = if u.bottom > b { b - u.bottom } else { 0 };
        if u.top + dy < 0 { dy += 0 - (u.top + dy); }
        if dx == 0 && dy == 0 { return; }
        FENCES.with(|v| for f in v.borrow_mut().iter_mut() {
            f.x = (f.x + dx).max(0);
            f.y = (f.y + dy).max(0);
        });
    }

    /// Gives every box its own place on the screen it came in to: one that is outside, or that would be drawn over
    /// another, goes to the nearest clear spot (in whole cells) to where it was. Boxes already standing apart stay put,
    /// so a screen change that only pushed one or two boxes in leaves the rest of the desk as the user left it.
    fn fence_refit_screen(list: HWND) {
        if list.is_null() { return; }
        let g = Grid::of(list);
        let (l, _top, r, b) = fence_area();
        let pad = fence_pad(&g);
        let l = l + pad;
        let here: Vec<Fence> = FENCES.with(|v| v.borrow().clone());
        let mut order: Vec<usize> = (0..here.len()).collect();
        order.sort_by_key(|&k| (here[k].y, here[k].x)); // as the desk reads: top first, then left
        let mut placed: Vec<RECT> = vec![];
        for k in order {
            let f = &here[k];
            let me = fence_body(&g, f);
            if me.left >= l - pad && me.right <= r && me.top >= 0 && me.bottom <= b && !placed.iter().any(|q| fence_hit(q, &me)) {
                placed.push(me);
                continue;
            }
            let (w, hh) = (f.w * g.cx, fence_draw_h(&g, f));
            let mut best: Option<(i32, i32, i32)> = None;
            let mut y = 0;
            while y + hh <= b {
                let mut x = l;
                while x + w <= r {
                    let q = RECT { left: x - pad, top: y, right: x + w, bottom: y + hh };
                    if !placed.iter().any(|p| fence_hit(p, &q)) {
                        let c = (x - f.x).abs() + (y - f.y).abs();
                        if best.is_none_or(|b0| c < b0.2) { best = Some((x, y, c)); }
                    }
                    x += g.cx;
                }
                y += g.cy;
            }
            let (x, ny) = best.map(|b0| (b0.0, b0.1)).unwrap_or((l, f.y.min((b - hh).max(0))));
            FENCES.with(|v| {
                let mut bs = v.borrow_mut();
                bs[k].x = x;
                bs[k].y = ny;
            });
            placed.push(RECT { left: x - pad, top: ny, right: x + w, bottom: ny + hh });
        }
    }

    /// Puts the boxes where they stood on this screen, or fits them on one they have never stood on. Called from every
    /// layout pass: a plugged-out monitor is noticed the same way a resolution change is.
    fn fence_monitors(list: HWND) {
        if list.is_null() { return; }
        // Half a screen is the least a desk can be, and even that only on a screen the bar eats into. A pass over less
        // than that is a strip read while the bar is in the middle of a move (see bar_strips); folding the boxes into
        // what is left of such an area, and saving it, is how the whole desk ended up in one corner.
        let (.., sw, sh) = primary();
        let (al, _at, ar, ab) = fence_area();
        if ar - al < sw / 2 || ab - _at < sh / 2 { return; }
        let now = mon_now();
        let (cur, mut all) = mon_read();
        if cur.is_empty() {
            // first sight of this desk: the boxes belong to the screen they are standing on now
            fence_shift_screen(list);
            if fence_fit_screen(list) { fence_refit_screen(list); }
            mon_write(&now, &[(now.clone(), fence_snapshot())]);
            fence_save();
            return;
        }
        if cur == now {
            if fence_fit_screen(list) {
                fence_refit_screen(list);
                fence_save();
            }
            return;
        }
        let here = FENCES.with(|v| v.borrow().clone());
        all.retain(|(k, _)| *k != cur);
        if !here.is_empty() { all.push((cur, fence_snapshot())); } // the screen that is leaving keeps the boxes' own place on it
        if let Some(said) = all.iter().find(|(k, _)| *k == now).map(|(_, v)| v.clone()) {
            FENCES.with(|v| {
                for f in v.borrow_mut().iter_mut() {
                    if let Some(s) = said.iter().find(|s| s.name == f.name) {
                        f.x = s.x;
                        f.y = s.y;
                        f.w = s.w;
                        f.h = s.h;
                    }
                }
            });
        }
        // whatever that screen cannot hold (a box wider than the one it was laid out on) comes in, and gets its own place
        fence_shift_screen(list);
        if fence_fit_screen(list) { fence_refit_screen(list); }
        all.retain(|(k, _)| *k != now);
        all.push((now.clone(), fence_snapshot()));
        mon_write(&now, &all);
        fence_save();
    }


    pub fn fences_init() {
        if FLOADED.replace(true) { return; }
        FENCES.with(|v| *v.borrow_mut() = fence_read());
        // the plates are cut from the wallpaper when the desk paints, and the desk painted before the boxes were known:
        // let it paint again, and let the icon list put its icons back on top of the glass
        let list = ST.with_borrow(|st| st.list);
        if !list.is_null() {
            unsafe {
                let d = GetParent(list);
                if !d.is_null() { InvalidateRect(d, ptr::null(), 1); }
                InvalidateRect(list, ptr::null(), 0);
            }
        }
    }

    fn fence_names() -> Vec<String> {
        ST.with_borrow(|st| st.rows.iter().filter(|r| !r.hdr).map(|r| r.name.clone()).collect())
    }

    /// What each kind of program answers to, in match order (EDA first, so "Code Composer Studio" is a tool, not an IDE).
    /// Anything unmatched stays where it is: a box only gathers what it recognises, it never sweeps the desktop.
    const CATS: [(&str, &[&str]); 6] = [
        ("EDA 工具", &["vivado", "quartus", "modelsim", "canoe", "canalyzer", "canape", "candb", "cam350", "tsmaster", "asap2", "psim", "kicad", "altium", "matlab", "simulink", "ccs", "code composer", "scope", "dsp", "autocad", "solidworks", "3dsource", "cad"]),
        ("嵌入式开发", &["keil", "uvision", "iar", "stm32", "uniflash", "bootloader", "jlink", "stlink", "cube", "串口", "serial", "burn"]),
        ("编程工具", &["visual studio code", "vscode", "visual studio", "lazarus", "draw.io", "xournal", "git", "python", "windbg", "notepad", "sublime", "node"]),
        ("办公文档", &["word", "excel", "powerpoint", "wps", "onenote", "office", "visio", "adobe", "photoshop", "acrobat", "pdf", "docx", "xlsx", "rtf", "笔记", "文档"]),
        ("通讯社交", &["微信", "企业微信", "qq", "钉钉", "dingtalk", "foxmail", "旺旺", "小红书", "豆包", "vivo", "夸克"]),
        ("系统工具", &["360", "此电脑", "回收站", "网络", "控制面板", "任务", "cmd", "powershell", "截图", "7z", "rar", "zip", "everything", "设置", "disk", "tool", "修复", "激活", "网盘", "clash", "v2ray", "sstap", "远程", "rdp", "互传", "重装", "sync", "clash"]),
    ];

    /// Sorts the desktop into the boxes above (the menu's "自动整理"). Names no box claims keep their place.
    fn fence_classify(names: &[String], list: HWND) {
        let g = Grid::of(list);
        let mut buckets: Vec<(String, Vec<String>)> = CATS.iter().map(|(n, _)| (n.to_string(), vec![])).collect();
        for n in names {
            let low = n.to_lowercase();
            if let Some(k) = CATS.iter().position(|(_, keys)| keys.iter().any(|k| low.contains(k))) {
                buckets[k].1.push(n.clone());
            }
        }
        buckets.retain(|(_, v)| !v.is_empty());
        // down the right edge first, then the next column to its left
        let (.., sw, sh) = primary();
        let (l, r) = desk_sides();
        let cols = ((sw - l - r - super::desk_left()) / g.cx).max(3);
        let max_rows = ((sh - desk_top() - desk_bottom()) / g.cy).max(2);
        let w = 3i32;
        let (mut col, mut row) = (cols - w, 0);
        let mut out = vec![];
        for (name, items) in buckets {
            let need = ((items.len() as i32 + w - 1) / w).clamp(1, 8);
            let h = need + 1;
            if row + h > max_rows {
                col -= w + 1;
                row = 0;
                if col < 0 { break; } // no room left: the rest stay where they are
            }
            out.push(Fence { name, x: col * g.cx, y: row * g.cy, w, h, op: 40, fold: false, items, scroll: 0 });
            row += h;
        }
        FENCES.with(|v| *v.borrow_mut() = out);
        fence_save();
    }

    /// The cells the boxes sit on: the icons outside them may not use these.
    fn fence_cells(g: &Grid) -> HashSet<(i32, i32)> {
        let mut s = HashSet::new();
        FENCES.with(|v| for f in v.borrow().iter() {
            let (c0, c1) = (f.x.div_euclid(g.cx), (f.x + f.w * g.cx).div_euclid(g.cx));
            let (r0, r1) = (f.y.div_euclid(g.cy), (f.y + fence_draw_h(g, f)).div_euclid(g.cy));
            for c in c0..c1 { for r in r0..r1 { s.insert((c, r)); } }
        });
        s
    }

    /// How many rows of icons a box holds and how many rows its contents take together (the title row is not one).
    fn fence_view(f: &Fence) -> i32 { (f.h - 1).max(1) }
    fn fence_rows(f: &Fence) -> i32 {
        let per = f.w.max(1);
        ((f.items.len() as i32 + per - 1) / per).max(0)
    }
    /// The furthest the contents of a box can be scrolled (in rows); 0 = everything is visible.
    fn fence_scroll_max(f: &Fence) -> i32 { if f.fold { 0 } else { (fence_rows(f) - fence_view(f)).max(0) } }

    /// True for a row the boxes have taken off the screen: a member of a rolled-up box, or one scrolled out of sight.
    /// Nothing is painted for such a row and the list must not take a click on it.
    pub fn hidden(i: usize) -> bool { FHID.with(|h| h.borrow().contains(&i)) || FHOLD.with(|h| h.borrow().contains(&i)) }

    /// Where an icon of a box that has taken it off the screen sits: on the box's own title band. It is not drawn there
    /// (desk_item skips it) and the frame window takes the clicks on the band, so the icon is simply gone until the box is
    /// unrolled. Two other places were tried and neither holds: a position outside the client area makes the list scroll
    /// itself there (and every relayout would drag the whole desktop along), and a position above the screen's own top edge
    /// only exists when a monitor happens to sit above the primary — on a single screen the icons simply stood in the
    /// desktop's top row, which is exactly the "icons spill out of a rolled-up box" that a Windows 11 machine showed.
    unsafe fn park_hidden(list: HWND, f: &Fence, i: usize, g: &Grid, taken: &mut HashSet<(i32, i32)>) {
        set_pos(list, i, (f.x, f.y));
        // the band's own cells are reserved already; the one under the band is not, and a new icon landing there would
        // stand in the way of the band's clicks
        let c = (f.x.div_euclid(g.cx), f.y.div_euclid(g.cy));
        taken.insert(c);
        taken.insert((c.0, c.1 + 1));
    }

    /// Where the k-th icon of a box goes: the row under the title, left to right, less what it is scrolled up by.
    /// Measured from the box's own corner, so the icons follow a box moved by any number of pixels.
    fn member_pos(f: &Fence, k: usize, g: &Grid) -> Option<(i32, i32)> {
        if f.fold { return None; } // rolled up: every member leaves the screen
        let per = f.w.max(1) as usize;
        let row = (k / per) as i32 - f.scroll;
        if row < 0 || row >= fence_view(f) { return None; }
        Some((f.x + (k % per) as i32 * g.cx, f.y + fence_toff(g) + row * g.cy))
    }

    /// Puts the members of every box on their cells; returns which rows were placed. Icons a box has taken off the
    /// screen (rolled up, or scrolled past) go on its title band and are marked hidden: nothing is painted for them and
    /// they take no clicks, but they stay the box's own — the caller must not treat them as free icons, which is what let
    /// icons spill out of a shrunk box.
    fn fence_place(list: HWND, g: &Grid, names: &[String], taken: &mut HashSet<(i32, i32)>) -> HashSet<usize> {
        let mut placed = HashSet::new();
        let fences: Vec<Fence> = FENCES.with(|v| v.borrow().clone());
        for f in fences {
            for (k, n) in f.items.iter().enumerate() {
                let Some(i) = names.iter().position(|x| x == n) else { continue };
                match member_pos(&f, k, g) {
                    Some(p) => { taken.insert((p.0.div_euclid(g.cx), p.1.div_euclid(g.cy))); set_pos(list, i, p); placed.insert(i); }
                    None => {
                        unsafe { park_hidden(list, &f, i, g, taken) };
                        FHID.with(|h| { let mut v = h.borrow_mut(); if !v.contains(&i) { v.push(i); } });
                        placed.insert(i);
                    }
                }
            }
        }
        placed
    }

    /// A box's top-left corner in the list's client pixels: the box lives in the primary monitor's icon area, the
    /// list starts at the virtual screen's corner.
    fn fence_xy(list: HWND, g: &Grid, f: &Fence) -> (i32, i32) {
        let _ = (list, g);
        let (ox, oy) = origin();
        let (dx, dy) = FOFF.get();
        (f.x + ox + dx, f.y + oy + dy)
    }

    /// The extra air a frame gets on its left side: the icons of a cell start at the cell's own left edge, so a
    /// frame sitting exactly on the cells cuts them. The right side keeps its plain gap (the scrollbar lives there).
    fn fence_pad(g: &Grid) -> i32 { (g.cx * 2 / 5).max(6) }

    /// The air above a box's first row of icons. A cell is taller than the title bar, so starting the rows one whole
    /// cell down (as the grid alone would) left half a cell of empty space under every title. The rows now start just
    /// below the title band, and the slack that frees up stays at the bottom of the box.
    /// The height of a box's title band. It was two fifths of a cell, which read a little heavy over a 13 pt name, so
    /// it gives up 5 px and keeps a floor for very small icon sizes.
    fn fence_band(g: &Grid) -> i32 { (g.cy * 2 / 5 - ui::sc(5)).max(ui::sc(26)) }

    fn fence_toff(g: &Grid) -> i32 { (fence_band(g) + ui::sc(5)).max(8) + ui::sc(3) }

    /// A box's height for `rows` rows of cells (the title band counts as one). The first row starts at fence_toff, not
    /// one whole cell down, so the height follows that too and the frame closes just under the last row instead of
    /// leaving the slack that the lifted first row freed up at the bottom.
    fn fence_box_h(g: &Grid, rows: i32) -> i32 {
        fence_toff(g) + (rows.max(1) - 1) * g.cy + ui::sc(3)
    }

    /// The outer height a box is drawn with: rolled up it is just the title band (plus the frame's own inset), else
    /// the band and its rows. Its icons keep their cells in the file while it is rolled up, they only leave the screen.
    fn fence_draw_h(g: &Grid, f: &Fence) -> i32 {
        if f.fold { fence_band(g) + ui::sc(6) } else { fence_box_h(g, f.h) }
    }

    /// The extra air a box gets above its cells when it sits at the screen's top edge. The desk keeps `desk_top()` pixels
    /// free under that edge (the bar's strip plus its own margin), so a box at y = 0 would stop that far short of it. The
    /// frame reaches up by the difference, so its own line lands the gap under the edge; its icons do not move.
    fn fence_upad(top: i32) -> i32 {
        if top > 6 || super::work_strips().0 > 0 { return 0; } // only the top row, and only with the bar elsewhere
        (super::desk_top() + ui::sc(3) - FGAP.get().clamp(0, 20)).max(0)
    }

    /// The primary monitor's icon area in icon pixels: the whole space a box may use.
    fn fence_area() -> (i32, i32, i32, i32) {
        let (.., sw, sh) = primary();
        let (l, r) = desk_sides();
        // the screen's own edges (less a bar that sits on one side), not the icon cells' margin: a box may go right up
        // to the border
        (l, 0, sw - r, sh - desk_top() - desk_bottom())
    }

    fn fence_at(list: HWND, p: (i32, i32), header: bool) -> Option<usize> {
        if bare() { return None; } // no boxes on screen: nothing to aim at
        let g = Grid::of(list);
        FENCES.with(|v| v.borrow().iter().enumerate().position(|(k, x)| {
            let r = fence_rect(list, &g, k, x);
            let band = if header { r.top + fence_band(&g) + ui::sc(2) } else { r.bottom };
            p.0 >= r.left && p.0 < r.right && p.1 >= r.top && p.1 < band
        }))
    }

    /// The box's rectangle as it is drawn right now: a box being dragged or resized lives from `FDRAG`.
    fn fence_rect(list: HWND, g: &Grid, k: usize, f: &Fence) -> RECT {
        let (mut l, mut t) = fence_xy(list, g, f);
        let (mut w, mut h) = (f.w * g.cx, fence_draw_h(g, f));
        // the icons sit against the left edge of their cell: the frame gets extra air on that side only (the
        // right side keeps its gap, that is where the scrollbar of the icon list shows up)
        let pad = fence_pad(g);
        l -= pad;
        w += pad;
        let (i, dx, dy, dw, dh, mode) = FDRAG.get();
        let mut top = f.y;
        if i == k {
            match mode {
                1 => { l += dx; t += dy; top += dy; }
                2 => { w = (w + dw).max(g.cx * 2); h = (h + dh).max(fence_box_h(g, 2)); }
                _ => {}
            }
        }
        // a box at the screen's top edge reaches up over the desk's own margin there (see fence_upad). A rolled-up box
        // does not: it is one solid pill the height of its band, and reaching up would only make it thicker than the
        // boxes it stands over
        let up = if f.fold { 0 } else { fence_upad(top) };
        t -= up;
        h += up;
        RECT { left: l, top: t, right: l + w, bottom: t + h }
    }

    /// The square in a box's bottom-right corner that resizes it.
    fn fence_grip(list: HWND, p: (i32, i32)) -> Option<usize> {
        let g = Grid::of(list);
        let s = ui::sc(16).max(12);
        FENCES.with(|v| v.borrow().iter().enumerate().position(|(k, x)| {
            if x.fold { return false; } // rolled up: there is no corner to pull
            let r = fence_rect(list, &g, k, x);
            p.0 >= r.right - s && p.0 < r.right && p.1 >= r.bottom - s && p.1 < r.bottom
        }))
    }

    /// The strip a box keeps for its scrollbar (only when the icons do not all fit): index, and where its track runs.
    /// One pixel of the wallpaper the desk is showing, as the COLORREF GetPixel would give — read straight out of the
    /// bitmap rather than through a device context.
    unsafe fn wall_sample(x: i32, y: i32) -> Option<u32> {
        let (bits, bw, bh) = WALLB.get();
        if bits == 0 || x < 0 || y < 0 || x >= bw || y >= bh { return None; }
        let d = *(bits as *const u32).add((y * bw + x) as usize);
        Some((d & 0xFF) << 16 | (d & 0xFF00) | ((d >> 16) & 0xFF))
    }

    // ---------- the drop slot ----------
    //
    // While an icon is dragged over a box, the cell it would land on is shown as a tinted place to drop. The frame layer
    // above the icon list repaints all of itself however small a part is asked for (a layered, colour-keyed window is
    // always painted whole), and its erase — the whole window set back to the colour key — is visible: drawing the slot
    // there made every box on the desk blink on each cell the pointer crossed. So the slot is a window of its own, one
    // icon cell, and moving it costs exactly that.

    unsafe fn slot_paint(dc: HDC) {
        let sw = FSLOT.get() as HWND;
        if sw.is_null() { return; }
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(sw, &mut cr);
        let bg = CreateSolidBrush(KEY);
        FillRect(dc, &cr, bg);
        DeleteObject(bg as _);
        let pal = ui::pal();
        // the tint, laid over the very wallpaper that is behind this cell: the boxes' own slots are drawn that way
        let mut o = POINT { x: 0, y: 0 };
        windows_sys::Win32::Graphics::Gdi::ClientToScreen(sw, &mut o);
        let (vx, vy, _, _) = virt();
        let under = wall_sample(o.x - vx + cr.right / 2, o.y - vy + cr.bottom / 2).unwrap_or(pal.bg);
        let fill = mixc(under, pal.accent, 40.0 / 255.0);
        let edge = mixc(pal.bg, pal.accent, 0.55);
        let rad = ui::sc(16);
        let rgn = CreateRoundRectRgn(0, 0, cr.right + 1, cr.bottom + 1, rad, rad);
        let hb = CreateSolidBrush(fill);
        FillRgn(dc, rgn, hb);
        DeleteObject(hb as _);
        let eb = CreateSolidBrush(edge);
        FrameRgn(dc, rgn, eb, 1, 1);
        DeleteObject(eb as _);
        DeleteObject(rgn as _);
    }

    /// Puts the slot on the cell a shown preview would drop the dragged icons into, or takes it off the screen.
    fn slot_show(list: HWND) {
        let sw = FSLOT.get() as HWND;
        if sw.is_null() || list.is_null() { return; }
        match hold_hole(list) {
            Some(hs) => unsafe {
                SetWindowPos(sw, HWND_TOP, hs.left, hs.top, hs.right - hs.left, hs.bottom - hs.top,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW);
                InvalidateRect(sw, ptr::null(), 1);
            },
            None => unsafe { ShowWindow(sw, SW_HIDE); },
        }
    }

    fn slot_hide() {
        let sw = FSLOT.get() as HWND;
        if sw.is_null() { return; }
        unsafe { ShowWindow(sw, SW_HIDE); }
    }

    pub extern "system" fn slot_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_ERASEBKGND => { unsafe { slot_paint(wp as _) }; 1 }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
                let dc = unsafe { BeginPaint(h, &mut ps) };
                unsafe { slot_paint(dc) };
                unsafe { EndPaint(h, &ps) };
                0
            }
            _ => unsafe { DefWindowProcW(h, m, wp, lp) },
        }
    }

    // ---------- the outline a box is carried under ----------
    //
    // The drop slot above is a window of its own for the same reason: the frame layer repaints every box it carries
    // however small a part of it is asked for, and it starts by setting all of itself back to the colour key, so anything
    // that moves and lives there blinks the whole desk. The outline never changes while a box is carried — the box keeps
    // its size — so this window is painted once per size and only moved after that, and the boxes cost nothing.

    unsafe fn dash_paint(dc: HDC) {
        let dw = FDASH.get() as HWND;
        if dw.is_null() { return; }
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(dw, &mut cr);
        let bg = CreateSolidBrush(KEY);
        FillRect(dc, &cr, bg);
        DeleteObject(bg as _);
        // the window stands on the union of the boxes carried, so the dashes run along their own edges
        let rects = FDASHR.with(|v| v.borrow().clone());
        if rects.is_empty() {
            fence_dash(dc, RECT { left: 0, top: 0, right: cr.right, bottom: cr.bottom });
        } else {
            for r in rects { fence_dash(dc, r); }
        }
    }

    /// Stands the outline on the union of `rs` — the icon area's own pixels, the places the boxes would settle — with one
    /// dashed edge around each of them; an empty list takes it off the screen.
    fn dash_show(rs: &[RECT]) {
        let dw = FDASH.get() as HWND;
        if dw.is_null() || rs.is_empty() { return; }
        let mut u = rs[0];
        for r in &rs[1..] {
            u = RECT { left: u.left.min(r.left), top: u.top.min(r.top), right: u.right.max(r.right), bottom: u.bottom.max(r.bottom) };
        }
        let (w, h) = ((u.right - u.left).max(1), (u.bottom - u.top).max(1));
        let local: Vec<RECT> = rs.iter()
            .map(|r| RECT { left: r.left - u.left, top: r.top - u.top, right: r.right - u.left, bottom: r.bottom - u.top })
            .collect();
        let same = FDASHR.with(|v| {
            let b = v.borrow();
            b.len() == local.len() && b.iter().zip(local.iter())
                .all(|(a, c)| a.left == c.left && a.top == c.top && a.right == c.right && a.bottom == c.bottom)
        });
        FDASHR.with(|v| *v.borrow_mut() = local);
        let mut cr: RECT = unsafe { std::mem::zeroed() };
        let sized = unsafe { GetClientRect(dw, &mut cr) } != 0 && (cr.right, cr.bottom) == (w, h);
        unsafe {
            if same && sized {
                // the common case by far: the boxes kept their size and their places against each other, so the dashes
                // stay as they were and the window just goes
                SetWindowPos(dw, HWND_TOP, u.left, u.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            } else {
                SetWindowPos(dw, HWND_TOP, u.left, u.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                InvalidateRect(dw, ptr::null(), 1);
            }
        }
    }

    fn dash_hide() {
        let dw = FDASH.get() as HWND;
        if dw.is_null() { return; }
        unsafe { ShowWindow(dw, SW_HIDE); }
    }

    pub extern "system" fn dash_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_ERASEBKGND => { unsafe { dash_paint(wp as _) }; 1 }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
                let dc = unsafe { BeginPaint(h, &mut ps) };
                unsafe { dash_paint(dc) };
                unsafe { EndPaint(h, &ps) };
                0
            }
            _ => unsafe { DefWindowProcW(h, m, wp, lp) },
        }
    }

    fn fence_bar(list: HWND, p: (i32, i32)) -> Option<(usize, i32, i32)> {
        let g = Grid::of(list);
        let (bw, inset) = (ui::sc(3).max(3) + ui::sc(4), ui::sc(5));
        FENCES.with(|v| v.borrow().iter().enumerate().find_map(|(k, x)| {
            if x.fold || fence_rows(x) <= fence_view(x) { return None; }
            let r = fence_rect(list, &g, k, x);
            let head = r.top + ui::sc(3) + fence_band(&g);
            let (bt, bb) = (head + ui::sc(4), r.bottom - ui::sc(3) - ui::sc(13) - ui::sc(6));
            let bx = r.right - ui::sc(3) - inset - bw;
            (p.0 >= bx && p.0 < r.right && p.1 >= bt && p.1 < bb).then_some((k, bt, bb))
        }))
    }

    /// The desk window paints the wallpaper behind the icons. The list's own background is see-through, so the pixels a
    /// row leaves behind are not its to clear: whenever a box takes rows off the screen, its area is handed back to the
    /// desk, or the icons stay there as leftovers (they are drawn once and never again).
    unsafe fn fence_backdrop(list: HWND, r: RECT) {
        let d = GetParent(list);
        if !d.is_null() {
            InvalidateRect(d, &r, 1);
        }
    }

    /// The boxes that ride with the one at `i` when its own height changes: the ones stacked under it — their top edge
    /// resting on its bottom edge, at the air the desk keeps between boxes, and across overlapping it — then the same
    /// question asked again of each of those, so a whole column follows and not just the first box of it. A box counts
    /// once, whatever its distance down the column. The chain is read off the outline the box had *before* the change
    /// (`old`), because by now it has already taken its new height and the box under it is no longer resting on it.
    /// Everything found moves by `dy`, and then closes up onto the box above it if the ride left it lapping over that
    /// box's edge — a magnet pair placed by hand often laps a few pixels, which is invisible while the box above keeps
    /// its rows and is not while it is rolled up to the bar. What comes back is the ground the column covered before and
    /// after, for the desk to paint the wallpaper back on.
    unsafe fn fence_follow(list: HWND, i: usize, dy: i32, old: Option<RECT>) -> Option<RECT> {
        if dy == 0 {
            return None;
        }
        let g = Grid::of(list);
        let air = FGAP.get().clamp(0, 20) + ui::sc(6); // the air between boxes, and a little slack for a hand-placed one
        let all = FENCES.with(|v| v.borrow().clone());
        if all.len() < 2 {
            return None;
        }
        let mut seen = vec![false; all.len()];
        seen[i] = true;
        let mut queue = vec![i];
        let mut ride: Vec<(usize, usize, i32)> = Vec::new(); // each box that follows, the box it hangs under, and the
                                                           // air the pair shows between its frames while both are open
        while let Some(k) = queue.pop() {
            let rk = if k == i { old.unwrap_or_else(|| fence_rect(list, &g, k, &all[k])) } else { fence_rect(list, &g, k, &all[k]) };
            for (j, o) in all.iter().enumerate() {
                if seen[j] {
                    continue;
                }
                let rj = fence_rect(list, &g, j, o);
                let drop = rj.top - rk.bottom; // its top against the bottom of the one above
                // the same column, not a neighbour that merely brushes past: boxes are placed by hand, and two columns
                // side by side can miss each other by a few pixels (a frame is even drawn a little wide on its left),
                // so the two have to share at least half an icon cell across before one counts as under the other
                let across = rj.right.min(rk.right) - rj.left.max(rk.left);
                // under it: it starts at or below the top of the one above, reaches further down than it, and its own top
                // does not stand more than half a row off that bottom edge — a hand-placed magnet pair often laps a few
                // pixels over it rather than sitting exactly on the line, so a little overlap counts as "on edge" too
                if across < g.cx / 2 || rj.top < rk.top || rj.bottom <= rk.bottom || drop > air || drop < -(g.cy / 2) {
                    continue;
                }
                seen[j] = true;
                queue.push(j);
                // the air the two frames show: each is painted an inset inside its own outline, so the outlines' own
                // distance says nothing on its own
                ride.push((j, k, (rj.top - rk.bottom + ui::sc(3) * 2).max(0)));
            }
        }
        if ride.is_empty() {
            return None;
        }
        // where the column stood, and where it stands after the move: the desk repaints that whole band
        let mut u: Option<RECT> = None;
        let mut grow = |u: &mut Option<RECT>, r: RECT| {
            *u = Some(match *u {
                None => r,
                Some(o) => RECT { left: o.left.min(r.left), top: o.top.min(r.top), right: o.right.max(r.right), bottom: o.bottom.max(r.bottom) },
            })
        };
        for &(j, k, air_vis) in &ride {
            // a box rolled up is only its band, so the outline it is drawn with is the one that matters here
            let before = fence_rect(list, &g, j, &all[j]);
            let floor = FENCES.with(|v| v.borrow().get(k).map(|f| fence_rect(list, &g, k, f).bottom)).unwrap_or(0);
            // the pair keeps its own air: the one the two frames showed while both were open, stood off the upper
            // outline's bottom by the lower one's own inset. Ridden plainly, a pair that laps a few pixels lands with its
            // band over the bar above; landed on the edge itself, it leaves twice the inset as slack — neither is the
            // air it had, and the air it had is what the user sees as the magnet's own spacing.
            let line = floor + air_vis - ui::sc(3) * 2;
            let mut y = (all[j].y + dy).max(0);
            let mut after = { let p = Fence { y, ..all[j].clone() }; fence_rect(list, &g, j, &p) };
            // settle it onto that line; a box landing near the top of the screen is drawn a little taller (it reaches up
            // under the bar), so the answer is taken twice rather than assumed
            for _ in 0..3 {
                let d = line - after.top;
                if d == 0 {
                    break;
                }
                let ny = (y + d).max(0);
                if ny == y {
                    break;
                }
                y = ny;
                after = { let p = Fence { y, ..all[j].clone() }; fence_rect(list, &g, j, &p) };
            }
            grow(&mut u, before);
            grow(&mut u, after);
            FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(j) { f.y = y; });
        }
        u
    }

    /// Rolls a box up to its title bar, or down again (a double click on the band). A rolled-up box keeps its members:
    /// their icons leave the screen but stay in the file, so unrolling puts them back on the same cells.
    unsafe fn fence_fold(list: HWND, i: usize) {
        let g = Grid::of(list);
        let before = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f)));
        let was = FENCES.with(|v| v.borrow().get(i).map(|f| fence_draw_h(&g, f))).unwrap_or(0);
        let Some(folded) = FENCES.with(|v| {
            let mut b = v.borrow_mut();
            let f = b.get_mut(i)?;
            f.fold = !f.fold;
            Some(f.fold)
        }) else { return };
        if folded { FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(i) { f.scroll = 0; }); }
        let now = FENCES.with(|v| v.borrow().get(i).map(|f| fence_draw_h(&g, f))).unwrap_or(was);
        // the boxes snapped under it come up with it, and go back down when it opens: two boxes held edge to edge stay
        // edge to edge instead of the roll leaving a hole the size of the rows it took away
        let rode = fence_follow(list, i, now - was, before);
        fence_save();
        relayout(list);
        deselect_hidden(list); // the icons are off the screen now: nothing may stay chosen behind it
        InvalidateRect(list, ptr::null(), 1);
        fence_invalidate();
        // the box's whole old outline, where its icons stood: the desk paints the wallpaper back under them
        if let Some(a) = before {
            let after = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f)));
            let b = after.unwrap_or(a);
            let mut u = RECT {
                left: a.left.min(b.left) - ui::sc(8), top: a.top.min(b.top) - ui::sc(8),
                right: a.right.max(b.right) + ui::sc(8), bottom: a.bottom.max(b.bottom) + ui::sc(8),
            };
            if let Some(r) = rode {
                u = RECT {
                    left: u.left.min(r.left) - ui::sc(8), top: u.top.min(r.top) - ui::sc(8),
                    right: u.right.max(r.right) + ui::sc(8), bottom: u.bottom.max(r.bottom) + ui::sc(8),
                };
            }
            fence_backdrop(list, u);
        }
    }

    /// Rolls every box up — or opens every one — in a single pass, from the desk's own menu: a desk full of boxes then
    /// reads as a list of its titles, and comes back exactly as it was. The boxes chained under a box ride it the way the
    /// single box's roll does, top first, so a column closes without leaving a hole, and the whole ground the boxes gave
    /// away is handed back to the wallpaper once rather than a box at a time.
    unsafe fn fence_fold_all(list: HWND, want: bool) {
        let g = Grid::of(list);
        let mut order: Vec<usize> = (0..FENCES.with(|v| v.borrow().len())).collect();
        order.sort_by_key(|&k| FENCES.with(|v| v.borrow().get(k).map(|f| f.y).unwrap_or(0)));
        let mut u: Option<RECT> = None;
        let mut any = false;
        for i in order {
            let Some((before, was)) = FENCES.with(|v| v.borrow().get(i).map(|f| (fence_rect(list, &g, i, f), fence_draw_h(&g, f)))) else { continue };
            FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(i) {
                f.fold = want;
                if want { f.scroll = 0; }
            });
            let now = FENCES.with(|v| v.borrow().get(i).map(|f| fence_draw_h(&g, f))).unwrap_or(was);
            if now == was { continue; } // already the way the menu asked for
            any = true;
            let rode = fence_follow(list, i, now - was, Some(before));
            let after = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f))).unwrap_or(before);
            let mut r = RECT {
                left: before.left.min(after.left), top: before.top.min(after.top),
                right: before.right.max(after.right), bottom: before.bottom.max(after.bottom),
            };
            if let Some(q) = rode {
                r = RECT { left: r.left.min(q.left), top: r.top.min(q.top), right: r.right.max(q.right), bottom: r.bottom.max(q.bottom) };
            }
            u = Some(match u {
                None => r,
                Some(a) => RECT { left: a.left.min(r.left), top: a.top.min(r.top), right: a.right.max(r.right), bottom: a.bottom.max(r.bottom) },
            });
        }
        if !any { return; }
        fence_save();
        relayout(list);
        deselect_hidden(list); // rolled up, their icons are off the screen: nothing may stay chosen behind it
        InvalidateRect(list, ptr::null(), 1);
        fence_invalidate();
        if let Some(r) = u {
            let m = ui::sc(8);
            fence_backdrop(list, RECT { left: r.left - m, top: r.top - m, right: r.right + m, bottom: r.bottom + m });
        }
    }

    /// Scrolls a box by `d` rows and puts its icons where that leaves them.
    unsafe fn fence_scroll(list: HWND, i: usize, d: i32) {
        let max = FENCES.with(|v| v.borrow().get(i).map(fence_scroll_max).unwrap_or(0));
        let now = FENCES.with(|v| v.borrow().get(i).map(|f| f.scroll).unwrap_or(0));
        let want = (now + d).clamp(0, max);
        if want == now { return; }
        FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(i) { f.scroll = want; });
        relayout(list);
        deselect_hidden(list); // the rows scrolled out of the box are off the screen too
        InvalidateRect(list, ptr::null(), 1);
        fence_invalidate();
        // rows that scrolled out left their pixels behind: the desk paints the wallpaper back there
        let g = Grid::of(list);
        if let Some(r) = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f))) {
            fence_backdrop(list, r);
        }
    }

    /// Drags a box's scrollbar: the thumb follows the pointer, a click on the track jumps a page.
    unsafe fn fence_bar_drag(h: HWND, list: HWND, i: usize, bt: i32, bb: i32, from: i32) {
        let max = FENCES.with(|v| v.borrow().get(i).map(fence_scroll_max).unwrap_or(0).max(1));
        let view = FENCES.with(|v| v.borrow().get(i).map(fence_view).unwrap_or(1));
        let rows = FENCES.with(|v| v.borrow().get(i).map(fence_rows).unwrap_or(1));
        let span = (bb - bt).max(1);
        let th = ((span as f32 * view as f32 / rows as f32).max(ui::sc(18) as f32) as i32).min(span);
        // a click under the thumb pages; dragging anywhere in the strip follows the pointer
        let start = FENCES.with(|v| v.borrow().get(i).map(|f| f.scroll).unwrap_or(0));
        let mut grabbed = false;
        let mut m: MSG = std::mem::zeroed();
        SetCapture(h);
        while GetCapture() == h && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
            match m.message {
                WM_MOUSEMOVE => {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    ScreenToClient(list, &mut p);
                    if !grabbed {
                        // only start moving once the pointer is clearly inside the thumb, otherwise page
                        let ty = bt + ((span - th) as f32 * start as f32 / max as f32) as i32;
                        if p.y < ty || p.y >= ty + th { break; }
                        grabbed = true;
                    }
                    let rel = ((p.y - bt - th / 2) as f32 / (span - th).max(1) as f32).clamp(0.0, 1.0);
                    let want = (rel * max as f32).round() as i32;
                    let now = FENCES.with(|v| v.borrow().get(i).map(|f| f.scroll).unwrap_or(0));
                    if want != now { FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(i) { f.scroll = want; }); relayout(list); InvalidateRect(list, ptr::null(), 1); fence_invalidate(); }
                }
                WM_LBUTTONUP => break,
                _ => { TranslateMessage(&m); DispatchMessageW(&m); }
            }
        }
        ReleaseCapture();
        if !grabbed {
            // a click beside the thumb scrolls one page towards where it landed
            let page = (view - 1).max(1);
            let ty = bt + ((span - th) as f32 * start as f32 / max as f32) as i32;
            fence_scroll(list, i, if from < ty { -page } else { page });
        }
    }

    /// Repaints a box twice: where it was and where it is now, on the frame layer as well as under the icons that
    /// moved with it. `now` forces the paint to happen before the next mouse move, which is what keeps a drag clean:
    /// coalesced repaints leave the old outlines of the previous positions behind.

    fn fence_redraw(i: usize, old: RECT, new: RECT, now: bool) {
        let fw = FENW.get() as HWND;
        let list = ST.with_borrow(|st| st.list);
        if fw.is_null() || list.is_null() { return; }
        let g = Grid::of(list);
        let band = fence_band(&g) + ui::sc(8);
        let _ = i;
        unsafe {
            // the whole union of the two places: the icons inside the box travel with it, so the list has to repaint
            // everything the box used to cover too
            let u = RECT {
                left: old.left.min(new.left) - 6, top: old.top.min(new.top) - 6,
                right: old.right.max(new.right) + 6, bottom: old.bottom.max(new.bottom) + 6,
            };
            fence_inv(u);
            if now { RedrawWindow(fw, ptr::null(), 0 as _, RDW_INVALIDATE | RDW_UPDATENOW); }
            // the plate under the box travels with it: the desk paints that one, the list puts the icons back on top
            for r in [old, new] {
                let b = RECT { left: r.left, top: r.top, right: r.right, bottom: r.top + band };
                InvalidateRect(list, &b, 0);
            }
        }
        fences_fit(list); // a box dragged towards the edge grows the layer, or its frame would be cut off
    }



    /// The window the boxes are drawn in: a see-through child of the desktop, above the icon list. Everything not
    /// painted stays the colour key, so the icons inside a box are visible and get the clicks there.
    pub fn fences_show(h: HWND) {
        unsafe {
            let (_, _, vw, vh) = virt();
            let fw = CreateWindowExW(WS_EX_LAYERED, w("rs-fences").as_ptr(), ptr::null(),
                WS_CHILD | WS_VISIBLE, 0, 0, vw, vh, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
            if fw.is_null() { return; }
            SetLayeredWindowAttributes(fw, KEY, 0, LWA_COLORKEY);
            SetWindowPos(fw, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            FENW.set(fw as isize);
            // the drop slot: its own little window, so showing it never costs a repaint of the boxes' layer
            let sw = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, w("rs-slot").as_ptr(),
                ptr::null(), WS_CHILD, 0, 0, 1, 1, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
            if !sw.is_null() {
                SetLayeredWindowAttributes(sw, KEY, 0, LWA_COLORKEY);
                FSLOT.set(sw as isize);
                ShowWindow(sw, SW_HIDE);
            }
            // the outline a carried box stands under: a window of its own too, or the drag would repaint the boxes
            let dwh = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, w("rs-dash").as_ptr(),
                ptr::null(), WS_CHILD, 0, 0, 1, 1, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
            if !dwh.is_null() {
                SetLayeredWindowAttributes(dwh, KEY, 0, LWA_COLORKEY);
                FDASH.set(dwh as isize);
                ShowWindow(dwh, SW_HIDE);
            }
        }
    }

    fn fence_invalidate() {
        let fw = FENW.get() as HWND;
        if !fw.is_null() { unsafe { InvalidateRect(fw, ptr::null(), 1) }; }
    }

    /// Sizes the frame layer to the part of the desk the boxes actually use. A layered window repaints all of itself
    /// however small the part asked for (Windows gives it the whole window as the clip box), so while the layer covered
    /// the whole virtual screen — 9600 x 2162 here, several monitors — every cell a drag crossed repainted twenty
    /// million pixels and the whole desk blinked. Only the boxes' own extent plus a margin is kept now.
    fn fences_fit(list: HWND) {
        let fw = FENW.get() as HWND;
        if fw.is_null() || list.is_null() { return; }
        let (_, _, vw, vh) = virt();
        let g = Grid::of(list);
        let mut u: Option<RECT> = None;
        FENCES.with(|v| for (k, f) in v.borrow().iter().enumerate() {
            let r = fence_rect(list, &g, k, f);
            u = Some(match u {
                None => r,
                Some(a) => RECT { left: a.left.min(r.left), top: a.top.min(r.top), right: a.right.max(r.right), bottom: a.bottom.max(r.bottom) },
            });
        });
        let Some(u) = u else { return };
        // the outline of a carried box is a window of its own (`rs-dash`), so the layer no longer has to reach past the
        // boxes to hold it; it carries the boxes and one cell of air around them, no more, because its own corner is the
        // origin the paint works from (a viewport shift) and the window only covers what they occupy
        let m = g.cx.max(g.cy);
        let r = RECT {
            left: (u.left - m).clamp(0, vw), top: (u.top - m).clamp(0, vh),
            right: (u.right + m).clamp(0, vw), bottom: (u.bottom + m).clamp(0, vh),
        };
        let (mut left, mut top) = (r.left, r.top);
        let (mut w, mut h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let old = FORGIN.get();
        let osz = FSIZE.get();
        // a box being dragged may leave the area at once, but the window is not shrunk under the pointer
        let (i, _, _, _, _, mode) = FDRAG.get();
        if i >= 0 && mode != 0 {
            if old.0 <= r.left && old.1 <= r.top && old.0 + osz.0 >= r.right && old.1 + osz.1 >= r.bottom { return; }
            left = old.0.min(r.left);
            top = old.1.min(r.top);
            w = (old.0 + osz.0).max(r.right) - left;
            h = (old.1 + osz.1).max(r.bottom) - top;
        }
        if old == (left, top) && osz == (w, h) { return; }
        FORGIN.set((left, top));
        FSIZE.set((w, h));
        unsafe {
            SetWindowPos(fw, HWND_TOP, left, top, w, h, SWP_NOACTIVATE);
            InvalidateRect(fw, ptr::null(), 1);
        }
    }

    /// Invalidates a rectangle given in the icon area's own pixels on the frame layer, which now only covers the boxes.
    fn fence_inv(r: RECT) {
        let fw = FENW.get() as HWND;
        if fw.is_null() { return; }
        let (ox, oy) = FORGIN.get();
        // every box paints its own shade, so a repaint of the box has to carry the shade too: a stale ring outside the
        // frame would otherwise stay on the desk after the box moved or the selection changed colour
        let s = FSHADOW + ui::sc(1);
        let r = RECT { left: r.left - s, top: r.top - s, right: r.right + s, bottom: r.bottom + s };
        let t = RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy };
        unsafe { InvalidateRect(fw, &t, 0) };
    }

    /// The RustShell style changed: the boxes are painted in their own see-through layer above the icon list, so
    /// repainting the desktop frame alone leaves them in the old colours until something else redraws that layer
    pub fn fences_restyle() { fence_invalidate(); }

    /// Marks a box as the selected one (`usize::MAX` = nothing selected). Only the frame and its title change colour,
    /// so only the box that loses the accent and the one that takes it are repainted: asking for the whole layer was
    /// a full-screen repaint on every click, and the other boxes blinked while it went out.
    fn fence_select(i: usize) {
        let was = FSEL.get();
        if was == i { return; }
        FSEL.set(i);
        for k in [was, i] { fence_touch(k); }
    }

    /// Paints one box again — the accent it wears when it is the selected one changes, and so does the frame it shares
    /// with a carried group. Only its own outline goes out; asking for the whole layer was a full-screen repaint on every
    /// click, and the other boxes blinked while it went.
    fn fence_touch(k: usize) {
        if k == usize::MAX { return; }
        let fw = FENW.get() as HWND;
        let list = ST.with_borrow(|st| st.list);
        if fw.is_null() || list.is_null() { return; }
        let g = Grid::of(list);
        let Some(r) = FENCES.with(|v| v.borrow().get(k).map(|f| fence_rect(list, &g, k, f))) else { return };
        // the frame's own edge and the corner tick reach a pixel or two outside the box's cells
        fence_inv(RECT { left: r.left - 4, top: r.top - 4, right: r.right + 4, bottom: r.bottom + 4 });
    }

    /// The boxes a ctrl click added: they wear the selected look and are carried together.
    fn fence_mult() -> Vec<usize> { FMULT.with(|v| v.borrow().clone()) }

    fn fence_mult_has(i: usize) -> bool { FMULT.with(|v| v.borrow().contains(&i)) }

    fn fence_mult_clear() {
        let ids = FMULT.with(|v| std::mem::take(&mut *v.borrow_mut()));
        for k in ids { fence_touch(k); }
    }

    /// A ctrl click on a box adds it to the carried set, or takes it out again.
    fn fence_mult_toggle(i: usize) {
        FMULT.with(|v| {
            let mut b = v.borrow_mut();
            match b.iter().position(|&k| k == i) {
                Some(p) => { b.remove(p); }
                None => b.push(i),
            }
        });
        fence_touch(i);
    }

    /// The boxes a drag of `i` carries: the whole set when `i` is in it, else the one box.
    fn fence_group(i: usize) -> Vec<usize> {
        let ids = fence_mult();
        if ids.contains(&i) && ids.len() > 1 { ids } else { vec![i] }
    }

    /// The boxes: a hairline frame and a tinted title bar, the body left see-through so the icons inside stay readable.
    /// The width `s` takes with whichever font is selected into `dc`.
    unsafe fn text_w(dc: HDC, s: &str) -> i32 {
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut sz: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32, &mut sz);
        sz.cx
    }

    /// One box as a paint needs it: the frame already inset inside its cell, the height of its title band, and what the
    /// scrollbar and the resize tick are drawn from.
    struct FBox {
        name: String,
        count: usize,
        r: RECT,
        band: i32,
        view: i32,
        rows: i32,
        scroll: i32,
        fold: bool,
        on: bool,
        /// the cell an icon in the air would land on, shown as an empty slot (only while that icon is dragged)
        hole: Option<RECT>,
    }

    pub unsafe fn fence_paint(dc: HDC) {
        // the layer is only as big as the boxes it carries now, and its corner is not the desk's: the viewport puts the
        // desk's own pixels back on the paint, so every rectangle below keeps meaning what it always meant
        let (ox, oy) = FORGIN.get();
        if ox == 0 && oy == 0 { return fence_paint_in(dc); }
        SetViewportOrgEx(dc, -ox, -oy, std::ptr::null_mut());
        fence_paint_in(dc);
        SetViewportOrgEx(dc, 0, 0, std::ptr::null_mut());
    }

    unsafe fn fence_paint_in(dc: HDC) {
        let fw = FENW.get() as HWND;
        if fw.is_null() { return; }
        // only what Windows asks for: filling the whole 9600x2162 window on every paint made dragging crawl
        let mut cb: RECT = std::mem::zeroed();
        if GetClipBox(dc, &mut cb) <= 1 { return; } // error / nothing to paint
        let bg = CreateSolidBrush(KEY);
        FillRect(dc, &cb, bg);
        DeleteObject(bg as _);
        if bare() { return; } // the boxes are off: nothing but the wallpaper behind the icons
        let list = ST.with_borrow(|st| st.list);
        if list.is_null() || !FLOADED.get() { return; }
        let g = Grid::of(list);
        let sel = FSEL.get();
        // a ctrl click collects boxes: each of them wears the accent, not just the one the click landed in
        let multi = fence_mult();
        let gap = ui::sc(3);
        let band = fence_band(&g);
        // where the control puts an icon's own box against the cell that icon was told to stand in: a slot drawn on the
        // plain cell sat visibly off from the icons around it (see cell_inset)
        let inset = cell_inset(list).unwrap_or((0, 0, g.cx, g.cy));
        let mut boxes: Vec<FBox> = Vec::new();
        FENCES.with(|v| for (k, x) in v.borrow().iter().enumerate() {
            let (view, rows) = if x.fold { (1, 0) } else { (fence_view(x), fence_rows(x)) };
            let r = fence_rect(list, &g, k, x);
            // an icon of this box in the air: the cell it would land on is drawn as a slot, so the box reads as making
            // room for it even though the icon itself is hidden while it is dragged. The slot wears the box the control
            // really gives an icon there (icon and label) instead of the bare cell: the control starts that box a little
            // up and left of the cell's corner, so a slot on the plain cell read visibly off from the icons beside it.
            // the slot window draws it; this is only the way out if that window could not be made
            let hole = if FSLOT.get() == 0 { hold_hole_at(list, Some(k)) } else { None };
            boxes.push(FBox {
                name: x.name.clone(),
                count: x.items.len(),
                // the frame is inset inside the cells, so two boxes side by side keep a visible seam
                r: RECT { left: r.left + gap, top: r.top + gap, right: r.right - gap, bottom: r.bottom - gap },
                band,
                view,
                rows,
                scroll: x.scroll,
                fold: x.fold,
                on: k == sel || multi.contains(&k),
                hole,
            });
        });
        // the shapes are rasterised into a layer and mixed with the wallpaper on the way out: this window is colour
        // keyed, which is one bit of transparency, so anything drawn straight into it would have staircase corners
        if !layer_paint(dc, cb, fw, &boxes) { flat_paint(dc, &boxes); }
        // the labels go on top as GDI text: ClearType needs the device, not a 32 bpp bitmap
        let pal = ui::pal();
        let (f_txt, f_dim): (HGDIOBJ, HGDIOBJ) = (ui::font(12, 400, ui::ui_face()) as _, ui::font(11, 400, ui::ui_face()) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        for b in &boxes {
            if b.r.right <= cb.left || b.r.bottom <= cb.top || b.r.left >= cb.right || b.r.top >= cb.bottom { continue; }
            let head = RECT { left: b.r.left, top: b.r.top, right: b.r.right, bottom: b.r.top + b.band };
            // the name sits in the middle of the title bar and stays there when the box is widened or narrowed (GDI
            // centres it inside the band on every paint, so a resize moves it without any stored offset); the count
            // keeps the right end, and a name long enough to reach it falls back to the left with an ellipsis
            let (al, ar) = (head.left + ui::sc(9), head.right - ui::sc(7));
            let old = SelectObject(dc, f_txt as _);
            let nw = text_w(dc, &b.name);
            SelectObject(dc, f_dim as _);
            let cs = b.count.to_string();
            let cw = text_w(dc, &cs);
            SelectObject(dc, f_txt as _);
            let fits = nw + cw + ui::sc(14) <= ar - al;
            let txt = if fits {
                RECT { left: al, right: ar, top: head.top, bottom: head.bottom + ui::sc(2) }
            } else {
                RECT { left: al, right: (ar - cw - ui::sc(8)).max(al + 1), top: head.top, bottom: head.bottom + ui::sc(2) }
            };
            ui::text(dc, &b.name, txt, pal.text, if fits { DT_CENTER } else { DT_LEFT });
            let cr = RECT { left: ar - cw, top: head.top, right: ar, bottom: head.bottom + ui::sc(2) };
            SelectObject(dc, f_dim as _);
            ui::text(dc, &cs, cr, pal.dim, DT_RIGHT);
            SelectObject(dc, old);
        }
        DeleteObject(f_txt as _);
        DeleteObject(f_dim as _);
        // the outline of a box being carried by its title: its own window normally (`rs-dash`), and only the way out if
        // that window could not be made — drawn there, over the boxes it passes across, so it never disappears behind one
        if FDASH.get() == 0 {
            if let Some(d) = FDRAG_RECT.get() {
                if d.right > cb.left && d.bottom > cb.top && d.left < cb.right && d.top < cb.bottom { fence_dash(dc, d); }
            }
        }
    }

    /// How far a box's shade reaches past its frame, and how dark it is where the frame begins. The shade is a rim: one
    /// band a pixel wide per step, each filled on its own (`ui::Layer::fill_ring_a`) so nothing of it lands under the plate —
    /// which is see-through and would otherwise take the tint over its whole face. The bands follow a quadratic ramp, so the
    /// rim fades out of the wallpaper over the width of the shade instead of ending on a line; ten steps of at most 120/255
    /// are far apart enough not to band, and GDI+ antialiases the arcs like it does for the plates themselves.
    const FSHADOW: i32 = 10;
    const FSHADOW_A: f32 = 120.0;

    /// The dashes of the outline a box shows while it is carried by its title: the classic drag rectangle, drawn edge by
    /// edge in the palette's accent, so it reads on a light wallpaper and a dark one alike. Square corners on purpose — it
    /// marks where the box will land, it does not pretend to be the box.
    unsafe fn fence_dash(dc: HDC, r: RECT) {
        if r.right - r.left < 2 || r.bottom - r.top < 2 { return; }
        let t = ui::sc(1).max(1);
        let (dash, gap) = (ui::sc(6).max(3), ui::sc(5).max(2));
        let c = ui::pal().accent;
        // the two horizontal edges, each run starting at the left so the corners are always painted
        for (y, e) in [(r.top, r.top + t), (r.bottom - t, r.bottom)] {
            let mut x = r.left;
            while x < r.right {
                let x1 = (x + dash).min(r.right);
                ui::fill(dc, RECT { left: x, top: y, right: x1, bottom: e }, c, 0);
                x = x1 + gap;
            }
        }
        // the two vertical ones, clear of the corners the rows above already took
        for (x, e) in [(r.left, r.left + t), (r.right - t, r.right)] {
            let mut y = r.top + t;
            while y < r.bottom - t {
                let y1 = (y + dash).min(r.bottom - t);
                ui::fill(dc, RECT { left: x, top: y, right: e, bottom: y1 }, c, 0);
                y = y1 + gap;
            }
        }
    }

    /// Draws one box's shade, at the depth Settings gives it (`style::plate_shadow`, percent of the tuned darkness — the same
    /// setting the floating bar's shade takes, so the boxes and the bar stay the same material), and only while the boxes' own
    /// switch is on (`style::fence_shadow`, off unless asked for). It sits a pixel lower than the frame, the way light comes from
    /// above: the bands grow only downwards and sideways, and the inner edge starts that same pixel inside the top of the frame —
    /// so the rim is thinner above than below and no bright pixel is left between the frame and its shade on any side.
    unsafe fn fence_shade(l: &ui::Layer, r: RECT, rad: i32) {
        if !rustshell_common::style::fence_shadow() {
            return; // the boxes sit flat on the wallpaper: switch off, or never asked for
        }
        let n = FSHADOW.max(1) as f32;
        let drop = ui::sc(1);
        let dark = FSHADOW_A * rustshell_common::style::plate_shadow() as f32 / 100.0;
        if dark < 0.5 {
            return; // Settings turned the depth to none
        }
        let at = |d: i32| RECT { left: r.left - d, top: r.top - d + drop, right: r.right + d, bottom: r.bottom + d };
        for d in 0..FSHADOW {
            let a = (dark * (1.0 - d as f32 / n).powi(2)).clamp(1.0, 255.0) as u8;
            l.fill_ring_a(
                at(d),
                at(d + 1),
                0, // black: mixed with the wallpaper on the way out it is a shade, whatever the palette
                a,
                rad + d,
                rad + d + 1,
            );
        }
    }

    /// The shapes into a layer and out to `dc` with their edges mixed against the wallpaper; false when no layer could
    /// be made, so the caller still has a way to show the boxes.
    unsafe fn layer_paint(dc: HDC, cb: RECT, _fw: HWND, boxes: &[FBox]) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, GetPixel};
        let Some(l) = ui::Layer::new(cb.left, cb.top, cb.right - cb.left, cb.bottom - cb.top) else { return false };
        let pal = ui::pal();
        let line = fence_line();
        let aur = fence_aurora();
        let rad = ui::sc(12);
        let gs = ui::sc(13);
        // the picture the boxes are laid on, read once: the edge pixels are mixed with it, and so is the bar of every box
        let (wbm, ww, wh) = WALL.get();
        let (wbits, bw, _) = WALLB.get();
        let live = wbm == 0 || LIVE.get(); // a live wallpaper is a window behind the desk: nothing of it here to read
        let bits = if live { 0 } else { wbits };
        // the bar of a box wears the very surface the topbar wears: the palette's colour at the strength Settings gives the
        // bar, mixed with what is behind it. The two plates then read as one material instead of two light greys. Without
        // the picture to mix against, the bar keeps that colour flat, as it always was.
        let glass: u8 = if bits != 0 { ((rustshell_common::style::bar_opacity() as u32 * 255) / 100).clamp(1, 255) as u8 } else { 255 };
        for b in boxes {
            if b.r.right <= cb.left || b.r.bottom <= cb.top || b.r.left >= cb.right || b.r.top >= cb.bottom { continue; }
            let (on, rr, rb) = (b.on, b.r.right, b.r.bottom);
            let head = RECT { left: b.r.left, top: b.r.top, right: rr, bottom: b.r.top + b.band };
            // a rolled-up box is only its title band, and its frame is drawn a little taller than that band so the two
            // come out the same after the frame's own inset: the face has to cover the whole frame, or the extra height
            // stays hollow and every rolled-up box shows a second, empty bar along its bottom edge — plainly so for the
            // top box of a column, whose lip no neighbour covers.
            let face = if b.fold { b.r } else { head };
            let fh = face.bottom - face.top;
            // the shade the plate casts first, so the plate itself covers its middle: the rim is all that shows
            if !live {
                fence_shade(&l, b.r, rad);
            }
            // the title bar first, then the frame on top of its edges; a selected box takes the theme accent, so it is
            // obvious which one a menu or a drag is about. An unselected box on a 炫彩 look wears the rainbow the top bar
            // wears instead of the flat plate: the same underlay, at the same strength, cut to the slice that stands over it.
            if aur > 0 && !on {
                l.fill_round_ramp(face, &fence_ramp(face, fh, aur), glass, rad);
            } else {
                l.fill_round_a(face, if on { mixc(pal.bg, pal.accent, 0.42) } else { pal.bg }, glass, rad);
            }
            // the corner that resizes the box: a small patch with three dots, so it is also a pixel to click (a rolled-up
            // box has no corner to pull, so it keeps just the frame). The corner it sits in is round now, so the patch
            // is round too: a square one would look like it was stuck on from outside. It goes under the frame, which is
            // drawn last of the three, so the box keeps one unbroken hairline all the way round and the patch only fills
            // the wedge the round corner leaves inside it
            if !b.fold {
                let gr = RECT { left: rr - gs, top: rb - gs, right: rr, bottom: rb };
                // a selected box's grip wears the frame's own colour: the pale chip used to sit in the corner as a
                // white blob that broke the accent outline, so the corner now reads as one accent corner. The dots
                // go a paler accent, so they still show up instead of disappearing into the fill.
                l.fill_corners(gr, if on { pal.accent } else { mixc(pal.bg, line, 0.45) }, [0, 0, rad, 0]);
                let s = ui::sc(2);
                for d in 0..3 {
                    let o = ui::sc(3 + d * 4);
                    let dot = RECT { left: rr - o - s, top: rb - o - s, right: rr - o, bottom: rb - o };
                    l.fill_rect(dot, if on { mixc(pal.accent, pal.bg, 0.45) } else { pal.dim });
                }
            }
            l.stroke_round(b.r, if on { pal.accent } else { line }, rad, if on { 2 } else { 1 });
            // the cell an icon in the air would land on: a tinted slot, so the gap the box made reads as a place to
            // drop rather than as a hole in its arrangement
            if let Some(hs) = b.hole {
                if hs.right > cb.left && hs.bottom > cb.top && hs.left < cb.right && hs.top < cb.bottom {
                    l.fill_round_a(hs, pal.accent, 40, ui::sc(8));
                    l.stroke_round(hs, mixc(pal.bg, pal.accent, 0.55), ui::sc(8), 1);
                }
            }
            // more icons than fit: a thin bar down the right side (the gap at the right is kept for exactly this)
            if b.rows > b.view {
                let (bw, inset) = (ui::sc(3).max(3), ui::sc(5));
                let (bt, bb) = (head.bottom + ui::sc(4), rb - gs - ui::sc(6));
                if bb - bt > ui::sc(16) {
                    let bx = rr - inset - bw;
                    l.fill_rect(RECT { left: bx, top: bt, right: bx + bw, bottom: bb }, mixc(pal.bg, line, 0.30));
                    let span = (bb - bt) as f32;
                    let th = (span * b.view as f32 / b.rows as f32).max(ui::sc(18) as f32).min(span);
                    let maxs = (b.rows - b.view).max(1) as f32;
                    let ty = bt as f32 + (span - th) * (b.scroll as f32 / maxs);
                    l.fill_rect(RECT { left: bx, top: ty as i32, right: bx + bw, bottom: (ty + th) as i32 }, mixc(line, pal.text, 0.45));
                }
            }
            // the corner that resizes the box: a small patch with three dots, so it is also a pixel to click (a rolled-up
            // box has no corner to pull, so it keeps just the frame). The corner it sits in is round now, so the patch
            // is round too: a square one would look like it was stuck on from outside
        }
        // what the edge pixels are mixed with: the very picture the boxes are laid on. A live wallpaper is a window
        // behind the desk rather than this bitmap, so there the edge keeps the plain key blend it had before.
        // The box rectangles are already in the icon area's own pixels, which are the virtual screen's pixels from its
        // own corner — the same numbering the wallpaper bitmap uses, so there is nothing to shift here. (The old paint
        // subtracted the frame window's screen position, which was zero while that window covered the whole desk and is
        // not zero now that it covers only the boxes: every sample landed outside the picture and the edge pixels, which
        // are mixed with it, came out as the nearly black key colour instead — the staircase the rounded corners had.)
        let (dx, dy) = (0, 0);
        // the pixels are read straight out of the DIB; the compatible DC is only for a build that has none to hand
        let wdc = if bits == 0 && !live { CreateCompatibleDC(dc) } else { std::ptr::null_mut() };
        let wold = if wdc.is_null() { std::ptr::null_mut() } else { SelectObject(wdc, wbm as _) };
        l.commit(dc, KEY, |x: i32, y: i32| {
            let (wx, wy) = (x + dx, y + dy);
            if wx < 0 || wy < 0 || wx >= ww || wy >= wh { return None; }
            if bits != 0 {
                // B, G, R, X per pixel, top row first: the COLORREF GetPixel would have returned, without the call
                let d = *(bits as *const u32).add((wy * bw + wx) as usize);
                return Some((d & 0xFF) << 16 | (d & 0xFF00) | ((d >> 16) & 0xFF));
            }
            if wdc.is_null() { return None; }
            let c = GetPixel(wdc, wx, wy);
            if c == CLR_NONE as u32 { None } else { Some(c) }
        });
        if !wdc.is_null() {
            SelectObject(wdc, wold);
            DeleteDC(wdc);
        }
        true
    }

    /// The plain way out, whole pixels only: what this paint did before the layer existed. Only reached when GDI+ hands
    /// out no bitmap, and the boxes then simply keep their hard corners instead of vanishing.
    unsafe fn flat_paint(dc: HDC, boxes: &[FBox]) {
        let pal = ui::pal();
        let line = fence_line();
        let aur = fence_aurora();
        let rad = ui::sc(12);
        let gs = ui::sc(13);
        for b in boxes {
            let (on, rr, rb) = (b.on, b.r.right, b.r.bottom);
            let head = RECT { left: b.r.left, top: b.r.top, right: rr, bottom: b.r.top + b.band };
            // a rolled-up box fills its whole frame, band and lip alike: see the same note in layer_paint
            let face = if b.fold { b.r } else { head };
            // the band is filled flat here: GDI has no ramp, so a 炫彩 band takes the middle of the rainbow it would have worn
            let hc = if on {
                mixc(pal.bg, pal.accent, 0.42)
            } else if aur > 0 {
                fence_ramp(face, face.bottom - face.top, aur)[2].1
            } else {
                pal.bg
            };
            let hr = CreateRoundRectRgn(face.left, face.top, face.right + 1, face.bottom + 1, rad * 2, rad * 2);
            let hb = CreateSolidBrush(hc);
            FillRgn(dc, hr, hb);
            DeleteObject(hb as _);
            DeleteObject(hr as _);
            let rgn = CreateRoundRectRgn(b.r.left, b.r.top, rr, rb, rad * 2, rad * 2);
            let br = CreateSolidBrush(if on { pal.accent } else { line });
            FrameRgn(dc, rgn, br, if on { 2 } else { 1 }, 1);
            DeleteObject(rgn as _);
            if b.rows > b.view {
                let (bw, inset) = (ui::sc(3).max(3), ui::sc(5));
                let (bt, bb) = (head.bottom + ui::sc(4), rb - gs - ui::sc(6));
                if bb - bt > ui::sc(16) {
                    let bx = rr - inset - bw;
                    let tb = CreateSolidBrush(mixc(pal.bg, line, 0.30));
                    FillRect(dc, &RECT { left: bx, top: bt, right: bx + bw, bottom: bb }, tb);
                    DeleteObject(tb as _);
                    let span = (bb - bt) as f32;
                    let th = (span * b.view as f32 / b.rows as f32).max(ui::sc(18) as f32).min(span);
                    let maxs = (b.rows - b.view).max(1) as f32;
                    let ty = bt as f32 + (span - th) * (b.scroll as f32 / maxs);
                    let cb2 = CreateSolidBrush(mixc(line, pal.text, 0.45));
                    FillRect(dc, &RECT { left: bx, top: ty as i32, right: bx + bw, bottom: (ty + th) as i32 }, cb2);
                    DeleteObject(cb2 as _);
                }
            }
            if !b.fold {
                // selected: the grip takes the frame colour and its dots a paler accent, exactly as the layer paint does
                let gb = CreateSolidBrush(if on { pal.accent } else { mixc(pal.bg, line, 0.45) });
                FillRect(dc, &RECT { left: rr - gs, top: rb - gs, right: rr, bottom: rb }, gb);
                DeleteObject(gb as _);
                let db = CreateSolidBrush(if on { mixc(pal.accent, pal.bg, 0.45) } else { pal.dim });
                let s = ui::sc(2);
                for d in 0..3 {
                    let o = ui::sc(3 + d * 4);
                    FillRect(dc, &RECT { left: rr - o - s, top: rb - o - s, right: rr - o, bottom: rb - o }, db);
                }
                DeleteObject(db as _);
            }
            DeleteObject(br as _);
        }
    }

    /// Messages of the box window: the title drags its box, a double click renames it, the frame has the menu, and
    /// everything the key colour leaves transparent goes to the icons underneath.
    pub unsafe extern "system" fn fences_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // a message that arrives while the state is borrowed (the shell pumps a nested loop while an icon is
        // fetched) is skipped: reaching into ST here would panic on the second borrow
        let Ok(Ok(list)) = ST.try_with(|c| c.try_borrow().map(|b| b.list)) else { return DefWindowProcW(h, m, wp, lp) };
        match m {
            // erase is left to the paint that follows it: BeginPaint sends this one, and painting here as well drew the
            // whole layer twice for every rectangle that went invalid
            WM_ERASEBKGND => 1,
            WM_PAINT => { let mut ps: PAINTSTRUCT = std::mem::zeroed(); let dc = BeginPaint(h, &mut ps); fence_paint(dc); EndPaint(h, &ps); 0 }
            WM_LBUTTONDOWN => {
                let p = desk_pt(lp);
                // ctrl + a click collects boxes instead of pressing one: each click adds the box under the pointer to the
                // set (or takes it out), and a drag of any of them then carries the whole set
                if GetKeyState(VK_CONTROL as i32) < 0 {
                    if let Some(i) = fence_at(list, p, false) {
                        fence_select(i);
                        fence_mult_toggle(i);
                        return 0;
                    }
                }
                // whichever part of a box is pressed, the box becomes the selected one; a press on a box outside the set
                // (or on the desk) leaves the set behind
                if let Some(i) = fence_at(list, p, false) {
                    fence_select(i);
                    if !fence_mult_has(i) { fence_mult_clear(); }
                } else {
                    fence_select(usize::MAX);
                    fence_mult_clear();
                }
                if let Some((i, bt, bb)) = fence_bar(list, p) {
                    fence_bar_drag(h, list, i, bt, bb, p.1);
                } else if let Some(i) = fence_grip(list, p) {
                    fence_resize(h, list, i);
                } else if let Some(i) = fence_at(list, p, true) {
                    fence_move(h, list, i, p);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let d = ((wp >> 16) as i16 as i32) / 120;
                let p = pt_of(lp); // screen pixels, the same low/high word split
                let mut c = POINT { x: p.0, y: p.1 };
                ScreenToClient(list, &mut c);
                if let Some(i) = fence_at(list, (c.x, c.y), false) { fence_scroll(list, i, -d * 3); return 0; }
                DefWindowProcW(h, m, wp, lp)
            }
            // a double click on the title rolls the box up to its bar, another one unrolls it (renaming is in the menu)
            WM_LBUTTONDBLCLK => { let p = desk_pt(lp); if fence_grip(list, p).is_none() { if let Some(i) = fence_at(list, p, true) { fence_fold(list, i); } } 0 }
            WM_RBUTTONUP => { let p = desk_pt(lp); if let Some(i) = fence_at(list, p, false) { fence_select(i); fence_menu(h, list, i); } 0 }
            WM_SETCURSOR => {
                // the corner dots say "resize": the pointer turns into the diagonal arrow there
                let mut c = POINT { x: 0, y: 0 };
                GetCursorPos(&mut c);
                ScreenToClient(list, &mut c);
                if fence_grip(list, (c.x, c.y)).is_some() { SetCursor(LoadCursorW(0 as _, IDC_SIZENWSE)); return 1; }
                DefWindowProcW(h, m, wp, lp)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }

    /// The mouse in the desk's own pixels: the frame window is only as big as the boxes, so its client pixels start
    /// wherever the boxes start
    fn desk_pt(lp: LPARAM) -> (i32, i32) {
        let (x, y) = pt_of(lp);
        let (ox, oy) = FORGIN.get();
        (x + ox, y + oy)
    }

    fn pt_of(lp: LPARAM) -> (i32, i32) {
        let v = lp as i32;
        ((v & 0xFFFF) as i16 as i32, ((v >> 16) & 0xFFFF) as i16 as i32)
    }

    /// Drags a box by its title: the icons inside follow it.
    /// Where a dragged box comes to rest: back onto the icon grid when it is only a hair off it, held a small gap away
    /// from the box nearest to it, and never on top of another one.
    fn fence_settle(g: &Grid, i: usize, x: i32, y: i32) -> (i32, i32) {
        const PULL: i32 = 16; // how close an edge has to come before it is caught
        let Some(f) = FENCES.with(|v| v.borrow().get(i).cloned()) else { return (x, y) };
        let pad = fence_pad(g);
        let gap_px = FGAP.get().clamp(0, 20); // the air the boxes and the screen edges are held at, as set by the user
        let inset = ui::sc(3); // each frame is painted this far inside its own cells
        let gap = gap_px - inset * 2 - 1; // the same air again, in the cells' own coordinates (the line eats one row)
        let (mut x, mut y) = (x.max(0), y.max(0));
        let (mx, my) = (x.rem_euclid(g.cx), y.rem_euclid(g.cy));
        if mx <= 6 { x -= mx } else if g.cx - mx <= 6 { x += g.cx - mx }
        if my <= 6 { y -= my } else if g.cy - my <= 6 { y += g.cy - my }
        let up = fence_upad(y); // the strip the frame reaches above its cells, so its top can sit under the screen's edge
        // the box as it is drawn *now*: rolled up it is only the title band, so a rolled up box can be brought right up
        // under another one (and another one right up under it) instead of being held off by the height it would have open
        let (fw, fh) = (f.w * g.cx + pad, fence_draw_h(g, &f) + up); // the frame's own outer box, pad and up included

        // the screen's own sides hold a box exactly like a neighbour does: same air, nothing clipped. The frame is drawn
        // pad to the left of the cells and inset inside them, and the list may rest the icons a bit off the cells (FOFF),
        // so both are taken off here.
        let (al, _, ar, _) = fence_area();
        let off = FOFF.get().0;
        // the frame's screen x is `x + off + desk_left - pad`, so the margin the list itself keeps on the left (desk_left)
        // has to come off as well, or a box stops that far short of the screen
        let dl = super::desk_left();
        // the right stroke is painted one pixel inside the frame's own rect, hence the +1 that the left side does not need
        let (el, er) = (al + gap_px - inset + pad - off - dl, ar - gap_px + inset - f.w * g.cx - off - dl + 1);
        let (min_x, max_x) = (el, er.max(el));
        let pin = |v: i32| v.clamp(min_x, max_x);
        x = pin(x);

        let others: Vec<(i32, i32, i32, i32)> = FENCES.with(|v| v.borrow().iter().enumerate()
            .filter(|(k, _)| *k != i)
            .map(|(_, o)| { // drawn heights too: a neighbour that is rolled up takes only its title band
                let (ol, ot) = (o.x - pad, o.y - fence_upad(o.y));
                (ol, ot, ol + o.w * g.cx + pad, ot + fence_draw_h(g, o) + fence_upad(o.y))
            })
            .collect());

        // a box that comes close to another one (or to the screen) sticks to it: edge to edge, or less the gap
        let (mut bx, mut by): (Option<(i32, i32)>, Option<(i32, i32)>) = (None, None); // (distance, where)
        for cand in [el, er] {
            let d = (cand - x).abs();
            if d <= PULL && bx.map_or(true, |(bd, _)| d < bd) { bx = Some((d, cand)); }
        }
        // the screen's top edge holds a box exactly like a neighbour: the frame reaches `up` above its cells, so cell
        // y = 0 puts the frame's own line the same gap under the edge
        if y <= PULL { by = Some((y, -fence_upad(0))); }
        let (l, t, r, b) = (x - pad, y - up, x - pad + fw, y - up + fh);
        for &(ol, ot, or, ob) in &others {
            if b > ot - PULL && t < ob + PULL {
                for cl in [ol - gap - fw, or + gap, ol, or - fw] {
                    let d = (cl + pad - x).abs();
                    if d <= PULL && bx.map_or(true, |(bd, _)| d < bd) { bx = Some((d, cl + pad)); }
                }
            }
            if r > ol - PULL && l < or + PULL {
                for ct in [ot - gap - fh, ob + gap, ot, ob - fh] {
                    let d = (ct - t).abs();
                    if d <= PULL && by.map_or(true, |(bd, _)| d < bd) { by = Some((d, ct)); }
                }
            }
        }
        if let Some((_, nx)) = bx { x = pin(nx); }
        if let Some((_, ny)) = by { y = (ny + up).max(0); } // back from the frame of the box to its cells
        (x, y)
    }

    /// Lets a box be dropped into the gap between two others: the one it lands on is pushed down (its own magnet chain
    /// going with it) instead of the box being shoved out of the way. The box keeps the place it was dropped on, snapped
    /// by `fence_settle`, and the pair it now makes keeps the same air as any magnet pair.
    unsafe fn fence_insert(list: HWND, i: usize, gap: i32, pad: i32) {
        let g = Grid::of(list);
        for _ in 0..6 {
            let Some(f) = FENCES.with(|v| v.borrow().get(i).cloned()) else { return };
            let up = fence_upad(f.y);
            let (l, t) = (f.x - pad, f.y - up);
            let (r, b) = (l + f.w * g.cx + pad, t + fence_draw_h(&g, &f));
            let hit = FENCES.with(|v| {
                v.borrow().iter().enumerate()
                    .filter(|(k, o)| *k != i)
                    .map(|(k, o)| {
                        let ou = fence_upad(o.y);
                        (k, o.x - pad, o.y - ou, o.x - pad + o.w * g.cx + pad, o.y - ou + fence_draw_h(&g, o))
                    })
                    .find(|&(_, ol, ot, or, ob)| {
                        l < or + gap - 1 && r > ol - gap + 1 && t < ob + gap - 1 && b > ot - gap + 1
                    })
            });
            let Some((k, _ol, ot, _or, ob)) = hit else { break };
            if ot >= t {
                // it sits below the landed box: that one goes down by the air the drop is meant to leave, and the boxes
                // magnetically under it ride along with the air they already had
                let dy = b + gap - ot;
                if dy <= 0 { break; }
                let before = FENCES.with(|v| v.borrow().get(k).map(|o| fence_rect(list, &g, k, o)));
                FENCES.with(|v| if let Some(o) = v.borrow_mut().get_mut(k) { o.y = (o.y + dy).max(0); });
                if let Some(br) = before { fence_follow(list, k, dy, Some(br)); }
            } else {
                // it sits above: the landed box takes the slot under it instead of lapping over it
                let ny = ob + gap + up;
                if ny <= f.y { break; }
                FENCES.with(|v| if let Some(o) = v.borrow_mut().get_mut(i) { o.y = (ny + up).max(0); });
            }
        }
    }

    /// A box lifted out of a magnet column leaves a hole the size of itself: the box that hung under it comes up into
    /// that hole, so the column stays one magnet chain instead of a gap opening where the box used to stand. The air it
    /// shows over whatever now stands above it is the air it had over the box that left. A box nudged a cell or two,
    /// with its follower still under it, leaves the column as it was.
    unsafe fn fence_compact(list: HWND, i: usize, old: &[RECT]) -> bool {
        let g = Grid::of(list);
        let air_max = FGAP.get().clamp(0, 20) + ui::sc(6); // the slack a hand-placed magnet pair is allowed
        let Some(r0) = old.get(i).copied() else { return false };
        // who hung right under the box that left, back when it still stood in the column
        let mut child: Option<(i32, usize)> = None;
        for (k, rk) in old.iter().enumerate() {
            if k == i { continue; }
            let across = rk.right.min(r0.right) - rk.left.max(r0.left);
            if across < g.cx / 2 || rk.top < r0.top || rk.bottom <= r0.bottom { continue; }
            let drop = rk.top - r0.bottom;
            if drop < -(g.cy / 2) || drop > air_max { continue; }
            if child.map_or(true, |(bd, _)| drop < bd) { child = Some((drop, k)); }
        }
        let Some((air_was, c)) = child else { return false };
        let Some(rc) = FENCES.with(|v| v.borrow().get(c).map(|f| fence_rect(list, &g, c, f))) else { return false };
        // the box that stood right over the one that left: the slot is put back the way that pair stood, so the child
        // takes the slot of the box that left and shows over its new neighbour the air that pair showed
        let mut up_air: Option<i32> = None;
        for (k, rk) in old.iter().enumerate() {
            if k == i || k == c { continue; }
            let across = rk.right.min(r0.right) - rk.left.max(r0.left);
            if across < g.cx / 2 || rk.bottom > r0.top + g.cy / 2 { continue; }
            let gap = r0.top - rk.bottom;
            if gap < -(g.cy / 2) || gap > air_max { continue; }
            if up_air.map_or(true, |bg| gap < bg) { up_air = Some(gap); }
        }
        // what stands over it now: the box it followed when that one is still in the column, else the nearest one above
        let n = FENCES.with(|v| v.borrow().len());
        let mut above: Option<i32> = None;
        for k in 0..n {
            if k == c { continue; }
            let Some(rk) = FENCES.with(|v| v.borrow().get(k).map(|f| fence_rect(list, &g, k, f))) else { continue };
            let across = rc.right.min(rk.right) - rc.left.max(rk.left);
            if across < g.cx / 2 || rk.bottom > rc.top + g.cy / 2 { continue; }
            if above.map_or(true, |ab| rk.bottom > ab) { above = Some(rk.bottom); }
        }
        // nothing over it any more (the box that left was the top of the column): it takes that box's own place
        let target = match above {
            Some(ab) => ab + up_air.unwrap_or_else(|| air_was.max(0)),
            None => r0.top,
        };
        // the hole is only filled when the box it hung under is gone: with it still over it the air is the air it always
        // had, and nothing is brought up
        let hole = rc.top - target;
        if hole <= ui::sc(2) { return false; }
        let before = rc;
        let mut y = (FENCES.with(|v| v.borrow().get(c).map(|f| f.y)).unwrap_or(0) - hole).max(0);
        // a box landing near the top edge reaches up under the bar and is drawn a little taller, so the answer is taken
        // twice rather than assumed
        for _ in 0..3 {
            let r = FENCES.with(|v| v.borrow().get(c).map(|f| fence_rect(list, &g, c, &Fence { y, ..f.clone() })));
            let Some(r) = r else { break };
            if r.top == target { break; }
            let ny = (y + target - r.top).max(0);
            if ny == y { break; }
            y = ny;
        }
        let dy = FENCES.with(|v| v.borrow().get(c).map(|f| y - f.y)).unwrap_or(0);
        if dy >= 0 { return false; }
        FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(c) { f.y = y; });
        // the boxes chained under it come along, keeping the air they show among themselves
        fence_follow(list, c, dy, Some(before));
        true
    }

    unsafe fn fence_move(h: HWND, list: HWND, i: usize, from: (i32, i32)) {
        let g = Grid::of(list);
        let Some((x0, y0)) = FENCES.with(|v| v.borrow().get(i).map(|x| (x.x, x.y))) else { return };
        let Some(f0) = FENCES.with(|v| v.borrow().get(i).cloned()) else { return };
        let fw = FENW.get() as HWND;
        let base = fence_rect(list, &g, i, &f0);
        // where every box stood before the press: a box that leaves a column takes the hole with it, and the box under
        // it has to come up into that hole, so the column as it was has to be known
        let before_all: Vec<RECT> = FENCES.with(|v| {
            let b = v.borrow();
            (0..b.len()).map(|k| fence_rect(list, &g, k, &b[k])).collect()
        });
        // a set collected with ctrl travels as one: every box in it takes the same step, so the air between them stays
        // exactly as the user left it
        let group = fence_group(i);
        let many = group.len() > 1;
        let mut off = (0, 0);
        SetCapture(h);
        let mut m: MSG = std::mem::zeroed();
        while GetCapture() == h && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
            match m.message {
                WM_MOUSEMOVE => {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    ScreenToClient(list, &mut p);
                    // the outline stands where the box would settle, so the snap to a neighbour is already visible before
                    // the button comes up; the box itself — and its icons — do not move until it is let go. Moving it live
                    // repainted the layer and re-seated every icon under the pointer on each cell crossed, which is what
                    // made a long drag stutter and the desk flicker
                    let (sx, sy) = fence_settle(&g, i, x0 + p.x - from.0, y0 + p.y - from.1);
                    let d = (sx - x0, sy - y0);
                    let now = RECT { left: base.left + d.0, top: base.top + d.1, right: base.right + d.0, bottom: base.bottom + d.1 };
                    let was = FDRAG_RECT.get();
                    // (RECT has no `==`: the four edges are compared by hand, so a mouse move inside the same cell — by
                    // far the common case — costs nothing)
                    if let Some(w) = was {
                        if w.left == now.left && w.top == now.top && w.right == now.right && w.bottom == now.bottom { continue; }
                    }
                    FDRAG_RECT.set(Some(now));
                    // the outline stands in a window of its own, so a move costs a move: the boxes' layer is not asked to
                    // paint, and the desk does not blink the way it did when the outline was drawn in it
                    if FDASH.get() != 0 {
                        // one dashed edge per carried box, so the whole set is seen going where it will land
                        let rects: Vec<RECT> = group.iter().map(|&k| {
                            let r = before_all.get(k).copied().unwrap_or(base);
                            RECT { left: r.left + d.0, top: r.top + d.1, right: r.right + d.0, bottom: r.bottom + d.1 }
                        }).collect();
                        dash_show(&rects);
                    } else {
                        // no outline window: fall back to the layer, which repaints all of itself
                        let u = match was {
                            None => now,
                            Some(w) => RECT {
                                left: w.left.min(now.left), top: w.top.min(now.top),
                                right: w.right.max(now.right), bottom: w.bottom.max(now.bottom),
                            },
                        };
                        fence_inv(u);
                        if !fw.is_null() { RedrawWindow(fw, ptr::null(), 0 as _, RDW_INVALIDATE | RDW_UPDATENOW); }
                    }
                    off = d;
                }
                WM_LBUTTONUP => break,
                _ => { TranslateMessage(&m); DispatchMessageW(&m); }
            }
        }
        ReleaseCapture();
        // the outline goes with the button, and it takes nothing of the desk with it: it was never part of the layer
        let out = FDRAG_RECT.take();
        if FDASH.get() != 0 { dash_hide(); }
        else if let Some(r) = out {
            fence_inv(r);
            if !fw.is_null() { RedrawWindow(fw, ptr::null(), 0 as _, RDW_INVALIDATE | RDW_UPDATENOW); }
        }
        // a press on the title that let go in the same cell moved nothing: the icons and every other box are still
        // where they were, so the full relayout and the two whole-window repaints at the end of a drag are skipped.
        // A plain click used to cost that, and the other boxes blinked while the desk was painted again
        if off == (0, 0) { return; }
        // a set carried by one of its boxes lands rigidly: nothing is pushed aside and no column is closed, because every
        // box in it simply stood somewhere else a moment later
        if many {
            FENCES.with(|v| {
                let mut b = v.borrow_mut();
                for &k in &group {
                    if let Some(f) = b.get_mut(k) { f.x = (f.x + off.0).max(0); f.y = (f.y + off.1).max(0); }
                }
            });
            fence_save();
            fences_fit(list);
            fence_invalidate();
            relayout(list);
            InvalidateRect(list, ptr::null(), 1);
            return;
        }
        // the box lands: only the two places it stood in change, so only those are painted — the rest of the desk keeps
        // the pixels it had (asking for the whole layer repainted every box for a box that moved)
        FENCES.with(|v| if let Some(x) = v.borrow_mut().get_mut(i) { x.x = (x0 + off.0).max(0); x.y = (y0 + off.1).max(0); });
        // dropped into the gap between two boxes: the one it lands on goes down (its magnet chain with it), the box keeps
        // the slot it was dropped on, and the pair keeps the same air every magnet pair has
        let gap_px = FGAP.get().clamp(0, 20);
        let gap = gap_px - ui::sc(3) * 2 - 1;
        fence_insert(list, i, gap, fence_pad(&g));
        // the column this box came out of closes up: the box that hung under it comes up into the hole it left
        fence_compact(list, i, &before_all);
        fence_save();
        fences_fit(list); // the layer may now have to reach a part of the desk it did not cover
        // `now` (which is where the box lands) was worked out per mouse move; a press that never moved was skipped above
        let (nx, ny) = FENCES.with(|v| v.borrow().get(i).map(|f| (f.x, f.y))).unwrap_or((x0 + off.0, y0 + off.1));
        let land = RECT { left: base.left + (nx - x0), top: base.top + (ny - y0), right: base.right + (nx - x0), bottom: base.bottom + (ny - y0) };
        fence_inv(base);
        fence_inv(land);
        // a box that was pushed down took its chain with it: those boxes are somewhere else now, and the layer is one
        // window — asking it for the whole of itself is the one cheap way to be sure no bar stays behind
        fence_invalidate();
        relayout(list);
        InvalidateRect(list, ptr::null(), 1);
    }

    /// The bottom-right corner: drag it to make the box wider or taller, a cell at a time.
    unsafe fn fence_resize(h: HWND, list: HWND, i: usize) {
        let g = Grid::of(list);
        let Some(f0) = FENCES.with(|v| v.borrow().get(i).cloned()) else { return };
        let base = fence_rect(list, &g, i, &f0);
        let pad = fence_pad(&g);
        let (w0, h0) = (f0.w * g.cx, fence_box_h(&g, f0.h));
        let mut p0 = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p0);
        let from = (p0.x, p0.y);
        let mut d = (0, 0);
        SetCapture(h);
        let mut m: MSG = std::mem::zeroed();
        while GetCapture() == h && GetMessageW(&mut m, 0 as _, 0, 0) > 0 {
            match m.message {
                WM_MOUSEMOVE => {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    let nd = (p.x - from.0, p.y - from.1);
                    if nd == d { continue; }
                    d = nd;
                    FDRAG.set((i, 0, 0, d.0, d.1, 2));
                    let (w, hh) = ((w0 + d.0).max(g.cx * 2), (h0 + d.1).max(fence_box_h(&g, 2)));
                    fence_redraw(i, base, RECT { left: base.left, top: base.top, right: base.left + pad + w.max(w0), bottom: base.top + hh.max(h0) }, true);
                }
                WM_LBUTTONUP => break,
                _ => { TranslateMessage(&m); DispatchMessageW(&m); }
            }
        }
        ReleaseCapture();
        FDRAG.set((usize::MAX, 0, 0, 0, 0, 0));
        if d == (0, 0) { return; } // a click on the corner that pulled nothing: no size, nothing to lay out again
        let w = (((w0 + d.0).max(g.cx * 2)) as f32 / g.cx as f32).round() as i32;
        // rows from the dragged height, against the same rule fence_box_h uses (its own bottom gap)
        let hh = ((((h0 + d.1).max(fence_box_h(&g, 2)) - fence_toff(&g) - ui::sc(3)) as f32 / g.cy as f32).round() as i32) + 1;
        FENCES.with(|v| if let Some(x) = v.borrow_mut().get_mut(i) { x.w = w.clamp(2, 12); x.h = hh.clamp(2, 24); });
        // a box made taller takes the ground under it, and the ones snapped below have to give it up: the column rides
        // by the rows the box gained or lost, each pair keeping the air it shows, so a magnet chain stays edge to edge
        // instead of the first box under it being covered or a hole opening where its rows went
        let was = fence_draw_h(&g, &f0);
        let now = FENCES.with(|v| v.borrow().get(i).map(|f| fence_draw_h(&g, f))).unwrap_or(was);
        let rode = fence_follow(list, i, now - was, Some(base));
        fence_save();
        relayout(list);
        InvalidateRect(list, ptr::null(), 1);
        fence_invalidate();
        // the ground the box and the column covered before and after goes back to the wallpaper
        let after = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f))).unwrap_or(base);
        let mut u = RECT {
            left: base.left.min(after.left), top: base.top.min(after.top),
            right: base.right.max(after.right), bottom: base.bottom.max(after.bottom),
        };
        if let Some(r) = rode {
            u = RECT { left: u.left.min(r.left), top: u.top.min(r.top), right: u.right.max(r.right), bottom: u.bottom.max(r.bottom) };
        }
        let m = ui::sc(8);
        fence_backdrop(list, RECT { left: u.left - m, top: u.top - m, right: u.right + m, bottom: u.bottom + m });
    }

    /// Rename box: Enter keeps the name, Esc drops it.
    unsafe extern "system" fn rename_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let old = FEDIT_OLD.get();
        match m {
            WM_KEYDOWN if wp == 13 => {
                let n = GetWindowTextLengthW(h) as usize + 1;
                let mut buf = vec![0u16; n];
                GetWindowTextW(h, buf.as_mut_ptr(), n as i32);
                let name = crate::wstr(buf.as_ptr());
                let i = FEDIT_AT.replace(-1);
                if !name.trim().is_empty() {
                    FENCES.with(|v| if let Some(x) = v.borrow_mut().get_mut(i as usize) { x.name = name.trim().to_string(); });
                    fence_save();
                }
                DestroyWindow(h); FEDIT.set(0);
                let fw = FENW.get() as HWND;
                if !fw.is_null() { InvalidateRect(fw, ptr::null(), 1); }
            }
            WM_KEYDOWN if wp == 27 => { FEDIT_AT.set(-1); DestroyWindow(h); FEDIT.set(0); }
            WM_KILLFOCUS => { if FEDIT.get() == h as isize { DestroyWindow(h); FEDIT.set(0); FEDIT_AT.set(-1); } }
            _ => {}
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), h, m, wp, lp)
    }

    unsafe fn fence_rename(h: HWND, list: HWND, i: usize) {
        let g = Grid::of(list);
        let Some((name, fw, p)) = FENCES.with(|v| v.borrow().get(i).map(|x| (x.name.clone(), x.w, fence_xy(list, &g, x)))) else { return };
        if FEDIT.get() != 0 { DestroyWindow(FEDIT.get() as HWND); FEDIT.set(0); }
        let e = CreateWindowExW(WS_EX_TOOLWINDOW, w("EDIT").as_ptr(), w(&name).as_ptr(),
            WS_POPUP | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32, p.0 + ui::sc(6), p.1 + ui::sc(3),
            fw * g.cx - ui::sc(12), ui::sc(20), h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
        SendMessageW(e, WM_SETFONT, ui::font(13, 600, ui::ui_face()) as usize, 1);
        FEDIT.set(e as isize);
        FEDIT_AT.set(i as i32);
        FEDIT_OLD.set(SetWindowLongPtrW(e, GWLP_WNDPROC, rename_proc as *const () as isize));
        SendMessageW(e, EM_SETSEL, 0, -1);
        SetFocus(e);
    }

    /// A box's own menu. 1 new box, 2 rename, 4 dissolve, 5 add a program, 6 settings, 7 tidy, 8 fold.
    /// Sorting the whole desk into the boxes is desk-wide, so it stays on the desktop's own menu (see `fence_submenu`)
    /// instead of being repeated on every box.
    /// The "分类框" submenu of the desktop's background menu: the boxes' own commands, in one place, because on an empty
    /// desktop there is no box title to right-click.
    pub unsafe fn fence_submenu(m: HMENU) {
        let f = CreatePopupMenu();
        let sel = FSEL.get();
        let has = sel != usize::MAX && FENCES.with(|v| v.borrow().get(sel).is_some());
        menu::item(f, 60, "\u{E8F4}", t!("Новая группа", "New group", ja: "新しいグループ", pt: "Novo grupo", zh: "新建分组"), false);
        menu::item(f, 61, "\u{E80A}", t!("Разложить по группам", "Sort into groups", ja: "グループに整理", pt: "Organizar em grupos", zh: "自动整理"), false);
        // the boxes on or off: off leaves plain icons on the wallpaper, the groups wait in the file
        menu::item(f, 66, "\u{E7B8}", t!("Показывать группы", "Show group boxes", ja: "グループ枠を表示", pt: "Mostrar grupos", zh: "显示分类框"), !bare());
        // every box at once: rolled up, a desk full of boxes reads as a list of its titles, and one click brings them back
        let boxes = FENCES.with(|v| v.borrow().len());
        let open = FENCES.with(|v| v.borrow().iter().any(|f| !f.fold));
        let (glyph, lbl) = if open {
            ("\u{E70D}", t!("Свернуть все группы", "Roll up every group", ja: "すべてのグループを折りたたむ", pt: "Recolher todos os grupos", zh: "收起全部分组"))
        } else {
            ("\u{E70E}", t!("Развернуть все группы", "Open every group", ja: "すべてのグループを展開", pt: "Expandir todos os grupos", zh: "展开全部分组"))
        };
        if boxes > 0 { menu::item(f, 67, glyph, lbl, false); } else { menu::item_off(f, 67, glyph, lbl); }
        menu::sep(f);
        let tail = [
            (65usize, "\u{E8EF}", t!("Упорядочить значки", "Tidy icons", ja: "アイコンを整列", pt: "Organizar ícones", zh: "排列图标")),
            (62, "\u{E710}", t!("Добавить программу…", "Add program…", ja: "プログラムの追加…", pt: "Adicionar programa…", zh: "添加程序…")),
            (63, "\u{E8AC}", t!("Переименовать группу", "Rename group", ja: "グループ名の変更", pt: "Renomear grupo", zh: "重命名分组")),
            (64, "\u{E74D}", t!("Удалить группу", "Remove group", ja: "グループを削除", pt: "Remover grupo", zh: "解散分组")),
        ];
        for (id, glyph, lbl) in tail {
            if has { menu::item(f, id, glyph, lbl, false); } else { menu::item_off(f, id, glyph, lbl); }
        }
        menu::submenu(m, "\u{E8F4}", t!("Группы", "Groups", ja: "グループ", pt: "Grupos", zh: "分类框"), f);
    }

    /// Runs one of the "分类框" commands; false: not one of ours.
    pub unsafe fn fence_cmd(h: HWND, id: i32) -> bool {
        let list = ST.with_borrow(|st| st.list);
        if list.is_null() { return true; }
        let sel = FSEL.get();
        let target = if sel != usize::MAX && FENCES.with(|v| v.borrow().get(sel).is_some()) { Some(sel) } else { None };
        match id {
            60 => {
                // right where the menu was opened, on the icon grid
                let mut q: POINT = std::mem::zeroed();
                GetCursorPos(&mut q);
                ScreenToClient(list, &mut q);
                let (ox, oy) = origin();
                let (sx, sy) = scroll(list);
                let g = Grid::of(list);
                let x = (q.x + sx - ox).max(0);
                let y = (q.y + sy - oy).max(0);
                let (x, y) = (x - x % g.cx, y - y % g.cy);
                FENCES.with(|v| v.borrow_mut().push(Fence { name: "新分组".into(), x, y, w: 3, h: 3, op: 40, fold: false, items: vec![], scroll: 0 }));
                FSEL.set(FENCES.with(|v| v.borrow().len() - 1));
                FMULT.with(|v| v.borrow_mut().clear()); // the indexes moved: a collected set would point at other boxes
                fence_save();
            }
            61 => fence_classify(&fence_names(), list),
            67 => fence_fold_all(list, FENCES.with(|v| v.borrow().iter().any(|f| !f.fold))),
            66 => {
                // the boxes step aside (or come back): the icons keep their cells, the groups wait in the file
                set_bare(!bare());
                // coming back from the boxes: pack the icons once into a tidy grid (relayout does the work)
                let _ = fs::remove_file(fence_file().with_file_name("desktop-bare-packed.txt"));
                fences_init();
            }
            65 => {
                let Some(i) = target else { return true };
                fence_tidy(list, i);
                return true;
            }
            62 => { if let Some(i) = target { fence_add_program(h, list, i); return true; } }
            63 => { if let Some(i) = target { fence_rename(h, list, i); return true; } }
            64 => {
                if let Some(i) = target {
                    FENCES.with(|v| { v.borrow_mut().remove(i); });
                    FSEL.set(usize::MAX);
                    FMULT.with(|v| v.borrow_mut().clear()); // the indexes moved
                    fence_save();
                }
            }
            _ => return false,
        }
        relayout(list);
        InvalidateRect(list, ptr::null(), 1);
        fence_invalidate();
        true
    }

    // ---------- a box's settings ----------
    //
    // One small plate: the air the boxes are held at (the gap they keep from each other and from the screen's edges) and
    // both are written to the same file as the boxes, so a restart keeps them.

    const FSET_W: i32 = 380; // the plate's own size, before the DPI scale
    const FSET_H: i32 = 182;

    /// Where a row's slider runs: row 0 the gap, row 1 the opacity.
    unsafe fn fset_row(h: HWND, row: i32) -> RECT {
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(h, &mut c);
        let pad = ui::sc(18);
        let top = ui::sc(70) + row * ui::sc(42);
        RECT { left: pad + ui::sc(96), top, right: c.right - pad - ui::sc(46), bottom: top + ui::sc(6) }
    }

    /// The close button in the plate's bottom-right corner.
    unsafe fn fset_btn(h: HWND) -> RECT {
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(h, &mut c);
        let pad = ui::sc(18);
        let (bw, bh) = (ui::sc(72), ui::sc(30));
        RECT { left: c.right - pad - bw, top: c.bottom - pad - bh, right: c.right - pad, bottom: c.bottom - pad }
    }

    unsafe fn fset_paint(h: HWND, dc: HDC) {
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(h, &mut c);
        let pal = ui::pal();
        let rad = ui::sc(14);
        let (ft, fl) = (ui::font(14, 600, ui::ui_face()), ui::font(12, 400, ui::ui_face()));
        ui::fill(dc, c, pal.bg, rad);
        let ring = CreateRoundRectRgn(0, 0, c.right, c.bottom, rad * 2, rad * 2);
        let pen = CreateSolidBrush(mixc(pal.bg, pal.line, 0.95));
        FrameRgn(dc, ring, pen, 1, 1);
        DeleteObject(pen as _);
        DeleteObject(ring as _);
        SetBkMode(dc, TRANSPARENT as i32);
        let pad = ui::sc(18);
        let old = SelectObject(dc, ft as _);
        ui::text(dc, "分组框设置", RECT { left: pad, top: ui::sc(14), right: c.right - pad, bottom: ui::sc(46) }, pal.text, DT_LEFT);
        SelectObject(dc, fl as _);
        let rows = [
            ("磁吸间隙", format!("{} px", FGAP.get()), FGAP.get().clamp(0, 20) as f32 / 20.0),
        ];
        for (row, (name, val, frac)) in rows.iter().enumerate() {
            let t = fset_row(h, row as i32);
            let mid = (t.top + t.bottom) / 2;
            let lab = RECT { left: pad, top: t.top - ui::sc(10), right: t.left - ui::sc(10), bottom: t.top + ui::sc(10) };
            ui::text(dc, name, lab, pal.text, DT_LEFT);
            ui::text(dc, val, RECT { left: t.right + ui::sc(4), top: t.top - ui::sc(10), right: c.right - pad, bottom: t.top + ui::sc(10) }, pal.text, DT_RIGHT);
            ui::fill(dc, t, mixc(pal.bg, pal.line, 0.8), (t.bottom - t.top) / 2);
            let kw = ((t.right - t.left) as f32 * frac) as i32;
            if kw > 1 {
                ui::fill(dc, RECT { left: t.left, top: t.top, right: t.left + kw, bottom: t.bottom }, pal.accent, (t.bottom - t.top) / 2);
            }
            let kr = ui::sc(7);
            let k = RECT { left: t.left + kw - kr, top: mid - kr, right: t.left + kw + kr, bottom: mid + kr };
            ui::fill(dc, k, pal.bg, kr);
            let krg = CreateRoundRectRgn(k.left, k.top, k.right, k.bottom, kr * 2, kr * 2);
            let kb = CreateSolidBrush(pal.accent);
            FrameRgn(dc, krg, kb, 2, 2);
            DeleteObject(kb as _);
            DeleteObject(krg as _);
        }
        ui::text(dc, "框与框、框与屏幕四边的间距，拖动时生效。", RECT { left: pad, top: ui::sc(130), right: c.right - pad, bottom: ui::sc(152) }, pal.dim, DT_LEFT);
        let b = fset_btn(h);
        ui::fill(dc, b, mixc(pal.bg, pal.accent, 0.16), (b.bottom - b.top) / 2);
        SelectObject(dc, ft as _);
        ui::text(dc, "关闭", RECT { left: b.left, top: b.top, right: b.right, bottom: b.bottom }, pal.accent, DT_CENTER);
        SelectObject(dc, old);
        DeleteObject(ft as _);
        DeleteObject(fl as _);
    }

    /// Applies the gap slider under the pointer: one rule for every box.
    unsafe fn fset_apply(h: HWND, row: i32, x: i32) {
        let t = fset_row(h, row);
        let rel = ((x - t.left) as f32 / (t.right - t.left).max(1) as f32).clamp(0.0, 1.0);
        FGAP.set((rel * 20.0).round() as i32);
        InvalidateRect(h, ptr::null(), 1);
    }

    unsafe fn fset_close(h: HWND) {
        FSET_DRAG.set(0);
        ReleaseCapture();
        fence_save();
        DestroyWindow(h);
        FSET_WIN.set(0);
    }

    /// Messages of the settings plate: a press on a slider drags it, the button (or Esc) puts the plate away.
    pub unsafe extern "system" fn fset_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(h, &mut ps);
                fset_paint(h, dc);
                EndPaint(h, &ps);
                0
            }
            WM_LBUTTONDOWN => {
                let p = pt_of(lp);
                let b = fset_btn(h);
                if p.0 >= b.left && p.0 < b.right && p.1 >= b.top && p.1 < b.bottom {
                    fset_close(h);
                    return 0;
                }
                for row in 0..1 {
                    let t = fset_row(h, row);
                    if p.0 >= t.left - ui::sc(12) && p.0 < t.right + ui::sc(12) && p.1 >= t.top - ui::sc(14) && p.1 < t.bottom + ui::sc(14) {
                        FSET_DRAG.set(row + 1);
                        SetCapture(h);
                        fset_apply(h, row, p.0);
                        return 0;
                    }
                }
                // anywhere else on the plate drags it: it is a floating tool window, free to sit where it is wanted
                let mut c: POINT = std::mem::zeroed();
                GetCursorPos(&mut c);
                let mut wr: RECT = std::mem::zeroed();
                GetWindowRect(h, &mut wr);
                FSET_MOVE.set((c.x, c.y, wr.left, wr.top));
                SetCapture(h);
                0
            }
            WM_MOUSEMOVE => {
                let row = FSET_DRAG.get();
                if row != 0 {
                    let p = pt_of(lp);
                    fset_apply(h, row - 1, p.0);
                    return 0;
                }
                let (mx, my, wx, wy) = FSET_MOVE.get();
                if (mx, my, wx, wy) == (0, 0, 0, 0) { return 0; }
                let mut c: POINT = std::mem::zeroed();
                GetCursorPos(&mut c);
                SetWindowPos(h, 0 as _, wx + c.x - mx, wy + c.y - my, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                0
            }
            WM_LBUTTONUP => {
                if FSET_DRAG.get() != 0 {
                    FSET_DRAG.set(0);
                    ReleaseCapture();
                    fence_save();
                } else {
                    // the last moves may have been coalesced away: settle on the cursor's final place before letting go
                    let (mx, my, wx, wy) = FSET_MOVE.get();
                    if (mx, my, wx, wy) != (0, 0, 0, 0) {
                        let mut c: POINT = std::mem::zeroed();
                        GetCursorPos(&mut c);
                        SetWindowPos(h, 0 as _, wx + c.x - mx, wy + c.y - my, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        FSET_MOVE.set((0, 0, 0, 0));
                        ReleaseCapture();
                    }
                }
                0
            }
            WM_KEYDOWN if wp == 27 => { fset_close(h); 0 }
            WM_DESTROY => {
                FSET_DRAG.set(0);
                fence_save();
                if FSET_WIN.get() == h as isize { FSET_WIN.set(0); }
                0
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }

    /// Opens the box's settings plate just under its title (the one already open moves to the new box).
    unsafe fn fence_settings(h: HWND, list: HWND, i: usize) {
        let g = Grid::of(list);
        let Some(r) = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f))) else { return };
        let old = FSET_WIN.get() as HWND;
        if !old.is_null() && IsWindow(old) != 0 { DestroyWindow(old); }
        FSET_WIN.set(0);
        FSET_AT.set(i);
        let (pw, ph) = (ui::sc(FSET_W), ui::sc(FSET_H));
        // the plate opens beside its box, but always on the primary monitor: a box at the top of a tall virtual screen
        // would otherwise put it above every display, where it cannot be seen or grabbed
        let (vx, vy, _, _) = virt();
        let (px, py, pw2, ph2) = primary();
        let x = (r.left + vx).clamp(px, (px + pw2 - pw).max(px));
        let y = (r.top + vy + ui::sc(40)).clamp(py, (py + ph2 - ph).max(py));
        let win = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w("rs-fset").as_ptr(), w("分组框设置").as_ptr(),
            WS_POPUP | WS_VISIBLE, x, y, pw, ph, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
        if win.is_null() { return; }
        let rad = ui::sc(14);
        SetWindowRgn(win, CreateRoundRectRgn(0, 0, pw + 1, ph + 1, rad * 2, rad * 2), 1);
        FSET_WIN.set(win as isize);
        InvalidateRect(win, ptr::null(), 1);
    }

    /// Puts a box's icons back to back: a name that is gone from the desktop leaves no hole behind it, and the box keeps
    /// only the rows its icons fill. Titles stay as they are - the icons keep the order they had.
    unsafe fn fence_tidy(list: HWND, i: usize) {
        let names = fence_names();
        let g = Grid::of(list);
        let old = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f)));
        FENCES.with(|v| {
            let mut b = v.borrow_mut();
            let Some(f) = b.get_mut(i) else { return };
            let per = f.w.max(1) as usize;
            let mut keep: Vec<String> = Vec::with_capacity(f.items.len());
            for n in f.items.drain(..) {
                if names.contains(&n) && !keep.contains(&n) { keep.push(n); } // gone from the desktop, or named twice
            }
            f.items = keep;
            f.scroll = 0;
            let rows = ((f.items.len() + per - 1) / per).max(1) as i32;
            f.h = (rows + 1).clamp(2, 12); // the title band is one row
        });
        let new = FENCES.with(|v| v.borrow().get(i).map(|f| fence_rect(list, &g, i, f)));
        if let (Some(a), Some(b)) = (old, new) { fence_redraw(i, a, b, true); }
        fence_save();
        relayout(list);
        InvalidateRect(list, ptr::null(), 1);
    }

    unsafe fn fence_menu(h: HWND, list: HWND, i: usize) {
        let m = CreatePopupMenu();
        let fold_label = if FENCES.with(|v| v.borrow().get(i).is_some_and(|f| f.fold)) { "展开分组" } else { "收起分组" };
        // a box's own menu carries what applies to that box; sorting the whole desk into the boxes stays on the desk's
        // menu, where it belongs, so it is not repeated here
        for (id, label) in [(1u32, "新建分组"), (2, "重命名"), (8, fold_label), (7, "排列图标"), (5, "添加程序…"), (6, "设置…")] {
            AppendMenuW(m, MF_STRING, id as usize, w(label).as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(m, MF_STRING, 4, w("解散分组").as_ptr());
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, ptr::null());
        DestroyMenu(m);
        match id as u32 {
            1 => {
                let mut q = p;
                ScreenToClient(list, &mut q);
                let (ox, oy) = origin();
                let (sx, sy) = scroll(list);
                let x = (q.x + sx - ox).max(0);
                let y = (q.y + sy - oy).max(0);
                FENCES.with(|v| v.borrow_mut().push(Fence { name: "新分组".into(), x, y, w: 3, h: 3, op: 40, fold: false, items: vec![], scroll: 0 }));
                fence_save();
                relayout(list);
                InvalidateRect(list, ptr::null(), 1);
            }
            2 => fence_rename(h, list, i),
            8 => fence_fold(list, i),
            4 => {
                // the icons stay on the desktop, they just leave the box
                let n = FENCES.with(|v| v.borrow().len());
                if i < n { FENCES.with(|v| { v.borrow_mut().remove(i); }); }
                FSEL.set(usize::MAX);
                FMULT.with(|v| v.borrow_mut().clear()); // the indexes moved
                fence_save();
                relayout(list);
                InvalidateRect(list, ptr::null(), 1);
            }
            5 => fence_add_program(h, list, i),
            6 => fence_settings(h, list, i),
            7 => fence_tidy(list, i),
            _ => {}
        }
    }

    /// "添加程序…": a shortcut on the desktop, then into the box (a box is a view of the desktop, not a second place for
    /// files, so what is added is a real shortcut Explorer sees too).
    unsafe fn fence_add_program(h: HWND, _list: HWND, i: usize) {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OPENFILENAMEW};
        let mut buf = [0u16; 1024];
        let filter: Vec<u16> = "程序 (*.exe)\0*.exe\0所有文件\0*.*\0\0".encode_utf16().collect();
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = windows::Win32::Foundation::HWND(h);
        ofn.lpstrFilter = PCWSTR(filter.as_ptr());
        ofn.lpstrFile = windows::core::PWSTR(buf.as_mut_ptr());
        ofn.nMaxFile = buf.len() as u32;
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_HIDEREADONLY;
        if !GetOpenFileNameW(&mut ofn).as_bool() { return; }
        let target = PathBuf::from(crate::wstr(buf.as_ptr()));
        let Some(dir) = sh::desktop_dirs().into_iter().next() else { return };
        let stem = target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "程序".into());
        let lnk = dir.join(format!("{stem}.lnk"));
        if sh::create_shortcut(&target, &lnk).is_err() { return; }
        let name = format!("{stem}.lnk");
        FENCES.with(|v| if let Some(f) = v.borrow_mut().get_mut(i) { f.items.push(name); });
        fence_save();
        PostMessageW(h, WM_APP, 0, 0); // reload the desktop: the shortcut is a row now
    }

    /// Clears the selection of every row a box has just taken off the screen: a box rolled up while its icons were chosen
    /// would otherwise keep them chosen, and Delete would take files that nothing on the desktop shows.
    unsafe fn deselect_hidden(list: HWND) {
        FHID.with(|h| for &i in h.borrow().iter() {
            let mut s: LVITEMW = std::mem::zeroed();
            s.stateMask = LVIS_SELECTED;
            put(list, LVM_SETITEMSTATE, i, &s as *const _ as isize);
        });
    }

    /// Whether a mouse message lands on a row a box has taken off the screen (the point of WM_CONTEXTMENU is on the
    /// screen, the one of the others in the list's own pixels).
    unsafe fn hidden_at(list: HWND, m: u32, lp: LPARAM) -> bool {
        let mut pt = POINT { x: 0, y: 0 };
        if m == WM_CONTEXTMENU {
            GetCursorPos(&mut pt);
            ScreenToClient(list, &mut pt);
        } else {
            let (x, y) = pt_of(lp);
            pt = POINT { x, y };
        }
        let mut ht: LVHITTESTINFO = std::mem::zeroed();
        ht.pt = pt;
        let i = put(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        usize::try_from(i).ok().is_some_and(hidden)
    }

    /// Takes the list's messages through fence_list_proc, so a box's title sees the mouse before the list does.
    pub fn hook_list(list: HWND) {
        unsafe {
            let old = SetWindowLongPtrW(list, GWLP_WNDPROC, fence_list_proc as *const () as isize);
            LIST_OLD.set(old);
        }
    }

    /// The list's own messages, so a box's title can be dragged and right-clicked (the list would take both otherwise).
    pub unsafe extern "system" fn fence_list_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let old = LIST_OLD.get();
        if old == 0 { return DefWindowProcW(h, m, wp, lp); }
        // a click that arrives from a nested dispatch (the shell pumping while an icon is fetched) is left alone
        if ST.with(|c| c.try_borrow().is_err()) || FENCES.with(|c| c.try_borrow().is_err()) {
            return CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), h, m, wp, lp);
        }
        // a click on a row that a box has taken off the screen is a click on the desktop: the row paints nothing, so the
        // list must not select it, open it, rename it or put its menu up
        if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONUP | WM_CONTEXTMENU) && hidden_at(h, m, lp) {
            return 0;
        }
        match m {
            WM_MOUSEWHEEL => {
                // the wheel over a box scrolls the box, not the whole desktop: a box whose icons do not all fit
                // takes it, everything else falls through to the list
                let d = ((wp >> 16) as i16 as i32) / 120;
                let p = pt_of(lp);
                let mut c = POINT { x: p.0, y: p.1 };
                ScreenToClient(h, &mut c);

                let over = fence_at(h, (c.x, c.y), false).filter(|i| {
                    FENCES.with(|v| v.borrow().get(*i).map(|f| fence_rows(f) > fence_view(f)).unwrap_or(false))
                });
                if let Some(i) = over { fence_scroll(h, i, -d * 3); return 0; }
            }
            WM_LBUTTONDOWN => {
                let p = pt_of(lp);
                if let Some((i, bt, bb)) = fence_bar(h, p) { fence_select(i); fence_bar_drag(GetParent(h), h, i, bt, bb, p.1); return 0; }
                // a click on a box makes it the selected one: the frame and its title take the theme accent. A click
                // anywhere else is a click on the desk itself, and the desk carries nothing: the box it landed in goes
                // and the set ctrl clicks collected goes with it
                if let Some(i) = fence_at(h, p, false) {
                    fence_select(i);
                    if !fence_mult_has(i) { fence_mult_clear(); }
                } else {
                    fence_select(usize::MAX);
                    fence_mult_clear();
                }
                if let Some(i) = fence_at(h, p, true) { fence_move(h, h, i, p); return 0; }
            }
            WM_LBUTTONDBLCLK => {
                // a double click on the title starts a rename, like the shell's own boxes
                let p = pt_of(lp);
                if let Some(i) = fence_at(h, p, true) { fence_rename(GetParent(h), h, i); return 0; }
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let p = pt_of(lp);
                if let Some(i) = fence_at(h, p, false) {
                    fence_select(i);
                    fence_menu(GetParent(h), h, i);
                    return 0;
                }
                fence_select(usize::MAX);
                fence_mult_clear();
            }
            _ => {}
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), h, m, wp, lp)
    }

    /// A drop on a box: the icons join it (and leave any other); a drop elsewhere leaves every box.
    pub fn fence_drop(list: HWND, p: (i32, i32), names: &[String]) {
        if names.is_empty() { return; }
        // bare desktop: the boxes are not on screen, so a drop only moves the icon and leaves its group alone
        if bare() { return; }
        let target = fence_at(list, p, false);

        let mut changed = false;
        FENCES.with(|v| {
            let mut v = v.borrow_mut();
            for f in v.iter_mut() {
                let before = f.items.len();
                f.items.retain(|n| !names.contains(n));
                changed |= f.items.len() != before;
            }
            if let Some(i) = target {
                if let Some(f) = v.get_mut(i) { f.items.extend(names.iter().cloned()); changed = true; }
            }
        });
        if changed { fence_save(); relayout(list); }
    }

    // ---------- rearranging the icons of a box ----------
    //
    // A drag over a box previews the arrangement it would take: the dragged icons leave the screen, the ones behind them
    // walk up into the free cell, and a tinted slot marks where the drop lands. Letting the button up there commits that
    // order; dropping anywhere else puts the box back exactly as it was.

    /// The selected rows' names: the icons a drag is carrying.
    fn sel_names(list: HWND) -> Vec<String> {
        let mut out = vec![];
        let mut i = -1isize;
        loop {
            i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 { break; }
            if let Some(n) = ST.with_borrow(|st| st.rows.get(i as usize).map(|r| r.name.clone())) { out.push(n); }
        }
        out
    }

    /// The cell of a box the pointer asks for, as an index into its order: row-major inside the box, its end when the
    /// pointer is past the last icon (a drop there appends). The pointer comes in the list's own pixels, so the box's
    /// corner has to be taken the same way the frame is drawn (the icon area's origin plus where the icons settled).
    fn hold_slot(list: HWND, f: &Fence, g: &Grid, p: (i32, i32)) -> usize {
        let per = f.w.max(1) as i32;
        let (bx, by) = fence_xy(list, g, f);
        // read against the boxes the icons really take up, not the bare cells: the control stands an icon's box a little
        // up and left of its cell, so a cell-based read chose the column to the left of the icon under the pointer and
        // the slot showed one place off
        let (dx, dy, _, _) = cell_inset(list).unwrap_or((0, 0, g.cx, g.cy));
        let col = (p.0 - bx - dx).div_euclid(g.cx).clamp(0, per - 1);
        let row = (p.1 - by - dy - fence_toff(g)).div_euclid(g.cy) + f.scroll;
        (row.clamp(0, fence_rows(f).max(1)) * per + col).clamp(0, f.items.len() as i32) as usize
    }

    /// The order a box would take with `dragged` sitting in `slot`: everything else keeps its sequence, the dragged
    /// icons keep theirs among themselves, and an icon from another box (or the bare desk) joins at the slot.
    fn hold_order(f: &Fence, dragged: &[String], slot: usize) -> Vec<String> {
        let mut rest: Vec<String> = f.items.iter().filter(|n| !dragged.contains(n)).cloned().collect();
        let mut ins: Vec<String> = f.items.iter().filter(|n| dragged.contains(n)).cloned().collect();
        for n in dragged { if !ins.contains(n) { ins.push(n.clone()); } }
        let at = f.items.iter().take(slot.min(f.items.len())).filter(|n| !dragged.contains(n)).count().min(rest.len());
        let tail = rest.split_off(at);
        rest.extend(ins);
        rest.extend(tail);
        rest
    }

    /// Where the control puts an icon's own box (icon and label) against the cell the icon was told to stand in: the box
    /// does not start at the cell's corner, it is nudged up and left, so anything drawn on the bare cell (the slot a
    /// drop leaves, for one) sits visibly off from the icons beside it. Returns (dx, dy, w, h) in pixels; the height is
    /// kept to the shortest sampled box, so a two-line label does not make the slot taller than the icons.
    fn cell_inset(list: HWND) -> Option<(i32, i32, i32, i32)> {
        let (o, s) = (origin(), scroll(list));
        let n = put(list, LVM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let mut out: Option<(i32, i32, i32, i32)> = None;
        for i in 0..n {
            if hidden(i) { continue; }
            let mut r: RECT = unsafe { std::mem::zeroed() };
            r.left = 0; // LVIR_BOUNDS: the icon's box and its label together
            if put(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 { continue; }
            let p = pos(list, i);
            let dx = r.left - (p.0 + o.0 + s.0);
            let dy = r.top - (p.1 + o.1 + s.1);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w <= 0 || h <= 0 { continue; }
            out = Some(match out {
                None => (dx, dy, w, h),
                Some((dx0, dy0, w0, h0)) => (dx0, dy0, w0, h0.min(h)),
            });
        }
        out
    }

    /// Tracks the pointer during a drag of our own icons: the box under it previews the drop, and a pointer that is
    /// over no box (or over a rolled-up one) takes the preview back down.
    pub fn hold_update(x: i32, y: i32) {
        let list = ST.with_borrow(|st| st.list);
        if list.is_null() { return; }
        let mut p = POINT { x, y };
        unsafe { ScreenToClient(list, &mut p) };
        if bare() { hold_clear(); return; }
        let Some(i) = fence_at(list, (p.x, p.y), false) else { hold_clear(); return };
        // the icons the drag is carrying, taken the first time it reaches a box and then kept for the whole drag
        let mut dragged = HDRAG.with(|v| v.borrow().clone());
        if dragged.is_empty() {
            dragged = sel_names(list);
            if dragged.is_empty() { hold_clear(); return; }
            HDRAG.with(|v| *v.borrow_mut() = dragged.clone());
        }
        let g = Grid::of(list);
        let Some(f) = FENCES.with(|v| v.borrow().get(i).cloned()) else { return };
        if f.fold { hold_clear(); return; }
        let slot = hold_slot(list, &f, &g, (p.x, p.y));
        let order = hold_order(&f, &dragged, slot);
        // the same cell as last time: the box already shows it, and repainting it again on every mouse move would crawl
        if HOLD.with(|h| h.borrow().as_ref().is_some_and(|hh| hh.fence == i && hh.order == order)) { return; }
        HOLD.with(|h| *h.borrow_mut() = Some(Hold { fence: i, order, names: dragged }));
        hold_show(list);
    }

    /// The cell the previewed drop would fill, in the icon area's own pixels: where the slot is shown. `only` limits it to
    /// one box, which is how a paint asks whether the slot belongs to the box it is drawing.
    fn hold_hole_at(list: HWND, only: Option<usize>) -> Option<RECT> {
        let hd = HOLD.with(|h| h.borrow().clone())?;
        if list.is_null() { return None; }
        if let Some(k) = only { if hd.fence != k { return None; } }
        let g = Grid::of(list);
        let f = FENCES.with(|v| v.borrow().get(hd.fence).cloned())?;
        let slot = hd.order.iter().position(|n| hd.names.contains(n))?;
        let per = f.w.max(1) as usize;
        let row = (slot / per) as i32 - f.scroll;
        let view = if f.fold { 1 } else { fence_view(&f) };
        if row < 0 || row >= view { return None; } // the slot is scrolled out of the box: nothing to mark
        let (o, s) = (origin(), scroll(list));
        let (fx, fy) = FOFF.get();
        let (dx, dy, w, h) = cell_inset(list).unwrap_or((0, 0, g.cx, g.cy));
        let left = f.x + (slot % per) as i32 * g.cx + o.0 + s.0 + fx + dx;
        let top = f.y + fence_toff(&g) + row * g.cy + o.1 + s.1 + fy + dy;
        Some(RECT { left, top, right: left + w, bottom: top + h })
    }

    fn hold_hole(list: HWND) -> Option<RECT> { hold_hole_at(list, None) }

    /// Puts the preview on screen: the dragged rows paint nothing (their cells read as the slot a drop would fill), the
    /// rest take the cells the previewed order gives them.
    fn hold_show(list: HWND) {
        let Some(hd) = HOLD.with(|h| h.borrow().clone()) else { return };
        let g = Grid::of(list);
        let Some(f0) = FENCES.with(|v| v.borrow().get(hd.fence).cloned()) else { return };
        let f = Fence { items: hd.order.clone(), ..f0 };
        let mut taken = fence_cells(&g);
        let hide: Vec<usize> = hd.names.iter().filter_map(|n| {
            ST.with_borrow(|st| st.rows.iter().position(|r| r.name == *n))
        }).collect();
        FHOLD.with(|v| *v.borrow_mut() = hide);
        for (k, n) in hd.order.iter().enumerate() {
            if hd.names.contains(n) { continue; }
            let Some(i) = ST.with_borrow(|st| st.rows.iter().position(|r| r.name == *n)) else { continue };
            unsafe {
                match member_pos(&f, k, &g) {
                    Some(p) => { taken.insert((p.0.div_euclid(g.cx), p.1.div_euclid(g.cy))); set_pos(list, i, p); }
                    None => park_hidden(list, &f, i, &g, &mut taken),
                }
            }
        }
        // only the box: the rest of the desk is not moving, and asking for the whole list made a drag across cells crawl
        let r = FENCES.with(|v| v.borrow().get(hd.fence).map(|x| fence_rect(list, &g, hd.fence, x)));
        if let Some(r) = r {
            let u = RECT {
                left: r.left - g.cx, top: r.top - g.cy,
                right: r.right + ui::sc(8), bottom: r.bottom + ui::sc(8),
            };
            unsafe {
                InvalidateRect(list, &u, 0);
                // the desk behind is not asked to repaint: doing that handed its whole screen back to the wallpaper, and
                // the frame layer above had to be repainted whole with it, which made every box on the desk blink on each
                // cell the drag crossed. The list clears the cells an icon left as it repaints them (its background is the
                // colour key), so the wallpaper behind is still right.
            }
        }
        // the slot is its own one-cell window, and the boxes' layer is left alone: repainting it is a whole-layer job
        // whatever is asked for, and that is what used to make every box blink while an icon crossed cells
        slot_show(list);
    }

    /// Takes the preview back down: the drag ended elsewhere (or over no box), so the box returns to the order it has in
    /// the file. A drop that already committed its order clears only the paint state — the commit repaints everything.
    pub fn hold_clear() {
        let had = HOLD.with(|h| h.borrow_mut().take().is_some());
        if !had { return; }
        FHOLD.with(|v| v.borrow_mut().clear());
        slot_hide();
        if HDROP.with(|h| h.borrow().is_some()) { return; }
        let list = ST.with_borrow(|st| st.list);
        if list.is_null() { return; }
        unsafe {
            relayout(list);
            InvalidateRect(list, ptr::null(), 1);
            fence_invalidate();
        }
    }

    /// The drop landed on the desk: keep the arrangement that is on screen, for the drag loop to commit once it ends.
    pub fn hold_snapshot() {
        if let Some(hd) = HOLD.with(|h| h.borrow().clone()) {
            HDROP.with(|h| *h.borrow_mut() = Some((hd.fence, hd.order, hd.names)));
        }
    }

    /// Commits a previewed arrangement: the icons join the box at the cells they were shown on and leave whichever box
    /// they came from. false = nothing was previewed.
    fn hold_commit(list: HWND) -> bool {
        let Some((i, order, names)) = HDROP.with(|h| h.borrow_mut().take()) else { return false };
        HOLD.with(|h| *h.borrow_mut() = None);
        FHOLD.with(|v| v.borrow_mut().clear());
        FENCES.with(|v| {
            let mut v = v.borrow_mut();
            for f in v.iter_mut() { f.items.retain(|n| !names.contains(n)); }
            if let Some(f) = v.get_mut(i) { f.items = order; }
        });
        fence_save();
        unsafe {
            relayout(list);
            InvalidateRect(list, ptr::null(), 1);
            fence_invalidate();
            save(list);
        }
        true
    }

    // ---------- Wallpaper Engine (and other live wallpapers) ----------
    //
    // They look for the "Progman" window (that is our desktop's class), send it 0x052C and put their window into the
    // "WorkerW" that appears: Windows 11 24H2 has it as a child of Progman, under the icons. Ours is the same, and while it
    // holds a wallpaper the icon list turns see-through (colour key) so the wallpaper shows between the icons.

    pub unsafe fn spawn_workerw(h: HWND) {
        if WORKERW.get() != 0 && IsWindow(WORKERW.get() as HWND) != 0 { return; }
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(h, &mut r);
        let ww = CreateWindowExW(0, w("WorkerW").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, r.right, r.bottom, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
        SetWindowPos(ww, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // under the icon list
        WORKERW.set(ww as isize);
    }

    /// Every couple of seconds: a wallpaper window inside WorkerW = live mode on, none = back to the picture.
    pub unsafe fn check_live(list: HWND) {
        let ww = WORKERW.get() as HWND;
        let live = !ww.is_null() && IsWindow(ww) != 0 && !GetWindow(ww, GW_CHILD).is_null();
        if live == LIVE.replace(live) { return; }
        // the list stays "transparent" (its background is what the desktop paints: the key colour while live, see erase()),
        // so it keeps drawing the label shadows; the colour key then cuts the background out
        let ex = GetWindowLongPtrW(list, GWL_EXSTYLE);
        if live {
            SetWindowLongPtrW(list, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
            SetLayeredWindowAttributes(list, KEY, 0, LWA_COLORKEY);
        } else {
            SetWindowLongPtrW(list, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        }
        InvalidateRect(list, ptr::null(), 1);
    }

    /// The desktop's background: the key colour while a live wallpaper shows through, else the picture. false = none to paint.
    pub unsafe fn erase(dc: HDC, h: HWND) -> bool {
        let (bmp, cw, ch) = WALL.get();
        if LIVE.get() {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(h, &mut r);
            let b = CreateSolidBrush(KEY);
            FillRect(dc, &r, b);
            DeleteObject(b);
        } else if bmp != 0 {
            wall::paint(dc, bmp, cw, ch);
        } else {
            return false;
        }
        true
    }

    /// WorkerW without a wallpaper in it shows the picture wallpaper, like the desktop behind it.
    pub unsafe extern "system" fn workerw_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if m == WM_ERASEBKGND {
            let (bmp, cw, ch) = WALL.get();
            if bmp != 0 { wall::paint(wp as _, bmp, cw, ch); } else { let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r); FillRect(wp as _, &r, windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _); }
            return 1;
        }
        DefWindowProcW(h, m, wp, lp)
    }

    #[cfg(test)]
    mod tests {
        use super::Grid;
        use std::collections::HashSet;

        #[test]
        fn grid_cells() {
            let g = Grid::new(100, 90, &[(0, 0, 500, 360)]);
            assert_eq!(g.cell((0, 0)), Some((0, 0)));
            assert_eq!(g.cell((149, 44)), Some((1, 0))); // rounds to the nearest cell
            assert_eq!(g.cell((900, 0)), None); // off the grid
            let mut taken: HashSet<_> = [(0, 0), (0, 1)].into();
            assert_eq!(g.free(&taken, None), (0, 2)); // down the first column first
            taken.insert((2, 2));
            assert_eq!(g.free(&taken, Some((2, 2))), (1, 2)); // nearest free to the wish (ties: lowest)
        }

        #[test]
        fn grid_spans_monitors() {
            // primary 200x180, one monitor left of it that does not start on a cell edge
            let g = Grid::new(100, 90, &[(0, 0, 200, 180), (-250, 0, -10, 90)]);
            assert_eq!(g.cell((-200, 0)), Some((-2, 0)));
            assert_eq!(g.cell((-300, 0)), None); // that cell would stick out of the left monitor
            assert_eq!(g.cell((200, 0)), None); // right of the primary there is nothing
            let mut taken = HashSet::new();
            for want in [(0, 0), (0, 1), (1, 0), (1, 1), (-2, 0)] {
                assert_eq!(g.free(&taken, None), want); // the primary fills first
                taken.insert(want);
            }
        }
    }
}

/// Trace of the icon drags (%TEMP%\rx-drag.log), to find out where one stops working. Cheap: a few lines per drag.
fn drag_log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-drag.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Ctrl+Backspace in an edit box (it arrives as WM_CHAR 0x7F): deletes back to the start of the previous word.
unsafe fn delete_word(h: HWND) {
    unsafe {
        let (mut a, mut b) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
        if a == b {
            let n = GetWindowTextLengthW(h) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(h, buf.as_mut_ptr(), n as i32 + 1);
            let mut i = a as usize;
            while i > 0 && buf[i - 1] == b' ' as u16 { i -= 1; }
            while i > 0 && buf[i - 1] != b' ' as u16 { i -= 1; }
            SendMessageW(h, EM_SETSEL, i, a as isize);
        }
        SendMessageW(h, EM_REPLACESEL, 1, w("").as_ptr() as isize);
    }
}

/// Rename box subclass: only Ctrl+Backspace is ours.
unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_CHAR && wp == 0x7F { delete_word(h); return 0; }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp)
    }
}

/// Address bar subclass: Enter / Esc go to the main window, everything else is the normal edit control.
unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(wp, 13 | 27) && matches!(m, WM_KEYDOWN | WM_CHAR) {
            if m == WM_KEYDOWN { PostMessageW(GetAncestor(h, GA_ROOT), WM_GO, wp, 0); }
            return 0; // WM_CHAR swallowed so there is no beep
        }
        if m == WM_CHAR && wp == 0x7F { delete_word(h); return 0; }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp)
    }
}

/// A desktop item, painted by hand: the icon, the name and the selection. The list-view's own shadow flag
/// (LVS_EX_TRANSPARENTSHADOWTEXT) draws nothing on some Windows 11 machines, which leaves the white names unreadable on a
/// light wallpaper (and Windows' own "shadow under icon labels" setting has no say over it), so the shadow is ours: every
/// line is drawn twice, black one pixel down and right, then white. The rectangles come from the control itself, so the
/// cells, the hover copy, the drop targets and renaming stay exactly as they were.
/// How far below the control's own label rect the desktop's names are painted: the two pixels of air between an icon and the
/// name under it that the boxes were short of.
const DESK_TEXT_DROP: i32 = 4;

unsafe fn desk_item(cd: &NMLVCUSTOMDRAW) -> LRESULT {
    let list = cd.nmcd.hdr.hwndFrom;
    let i = cd.nmcd.dwItemSpec;
    let dc = cd.nmcd.hdc;
    // a row a box has rolled up (or scrolled past) stands on the box's title band and is not drawn at all: it used to be
    // parked above the screen's top edge, which on a single screen is the desktop's own first row — the icons that spilled
    // out of a rolled-up box there
    if desk::hidden(i) { return CDRF_SKIPDEFAULT as LRESULT; }
    let mut ir = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
    if put(list, LVM_GETITEMRECT, i, &mut ir as *mut _ as isize) == 0 {
        return CDRF_DODEFAULT as LRESULT; // not laid out yet: the control draws it this once
    }
    let mut lr = RECT { left: LVIR_LABEL as i32, ..std::mem::zeroed() };
    put(list, LVM_GETITEMRECT, i, &mut lr as *mut _ as isize);
    let mut buf = [0u16; 260];
    let mut it: LVITEMW = std::mem::zeroed();
    it.iSubItem = 0;
    it.cchTextMax = buf.len() as i32;
    it.pszText = buf.as_mut_ptr();
    let n = put(list, LVM_GETITEMTEXTW, i, &mut it as *mut _ as isize).max(0) as usize;
    let text = String::from_utf16_lossy(&buf[..n]);
    let font = put(list, WM_GETFONT, 0, 0) as HGDIOBJ;
    let old = if font.is_null() { ptr::null_mut() } else { SelectObject(dc, font) };
    SetBkMode(dc, TRANSPARENT as i32);
    // the label: at most two lines, centred, the rest of a long name an ellipsis (what Windows' desktop does)
    let mut tm: TEXTMETRICW = std::mem::zeroed();
    GetTextMetricsW(dc, &mut tm);
    let lh = (tm.tmHeight + tm.tmExternalLeading).max(ui::sc(14));
    let lines = desk_lines(dc, &text, lr.right - lr.left - ui::sc(2));
    let sel = put(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32
        & (LVIS_SELECTED | LVIS_DROPHILITED) as u32 != 0;
    // the name stands DESK_TEXT_DROP below where the control puts it: the icons of a box (and of the desktop) were hugging
    // their names, and the cell grew by the same two pixels (see set_desktop_spacing) so nothing moves into the next row
    let ty0 = lr.top + ui::sc(DESK_TEXT_DROP);
    if sel {
        // the plate under a chosen name: how deep it is set in Settings › Personalization (off, pale, the default, deep)
        let a = rustshell_common::style::desk_plate();
        if a > 0 {
            let plate = RECT { left: lr.left - ui::sc(1), top: ty0, right: lr.right + ui::sc(1), bottom: ty0 + lh * lines.len() as i32 + ui::sc(2) };
            ui::fill_alpha(dc, plate, ui::pal().accent, a, ui::sc(4));
        }
    }
    for (k, line) in lines.iter().enumerate() {
        let ty = ty0 + k as i32 * lh;
        let tr = RECT { left: lr.left, top: ty, right: lr.right, bottom: ty + lh };
        ui::name_text(dc, line, tr, 0x00FF_FFFF);
    }
    // the icon: the control's own picture for this row, in the box it reserved for it (a row the control has not asked
    // about yet has no system index: take it here, as the medium view does)
    let (art, ipath, idir) = ST.with(|c| {
        let mut st = c.try_borrow_mut().ok()?;
        let State { dir, rows, .. } = &mut *st;
        let r = rows.get_mut(usize::try_from(i).ok()?)?;
        if r.icon < 0 { r.icon = icon_of(&dir.join(&r.name), r.dir); }
        Some((desktop_icon(r.icon), dir.join(&r.name), r.dir))
    }).unwrap_or((I_IMAGENONE, PathBuf::new(), false));
    let himl = put(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0) as isize;
    if himl != 0 && art >= 0 {
        let (mut iw, mut ih) = (0, 0);
        ImageList_GetIconSize(himl, &mut iw, &mut ih);
        let (x, y) = (ir.left + ((ir.right - ir.left) - iw) / 2, ir.top + ((ir.bottom - ir.top) - ih) / 2);
        // the macOS theme's own picture for this kind of item, straight from the set: the desktop's list must not have to
        // have learned the index first, and its cells are their own size
        let painted = !ipath.as_os_str().is_empty() && icons::draw_path(dc, &ipath, idir, x, y, iw.max(ih));
        // the soft shadow the Dock's icons carry, under this one too: Settings › Personalization › icon shadow
        if !painted && rustshell_common::style::dock_icon_shadow() { ui::icon_shadow(dc, himl, art, iw, ih, x, y); }
        if !painted { ImageList_Draw(himl, art, dc, x, y, ILD_TRANSPARENT); }
    }
    if !old.is_null() { SelectObject(dc, old); }
    CDRF_SKIPDEFAULT as LRESULT
}

/// The desktop's own rename box. comctl32's in-place label edit never opens on our desktop list (LVM_EDITLABEL answers 0
/// there, in this build and in the ones before it, whatever the styles say), so F2 and the menu's Rename put a real edit
/// control over the name instead: Enter keeps the new name, Esc or a click elsewhere drops it, and a name with a
/// separator in it is refused the same way (a rename must never move the item).
static DESK_EDIT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static DESK_EDIT_AT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(-1);
static DESK_EDIT_OLD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Closes the box: keeps the typed name when `keep`, then reloads the desktop so the row shows it.
unsafe fn desk_edit_close(e: HWND, keep: bool) {
    unsafe {
        if DESK_EDIT.swap(0, Relaxed) != e as isize {
            return; // a box that is already gone (the kill-focus after a commit)
        }
        let i = DESK_EDIT_AT.swap(-1, Relaxed);
        let mut text = String::new();
        if keep {
            let n = GetWindowTextLengthW(e) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(e, buf.as_mut_ptr(), n as i32 + 1);
            text = wstr(buf.as_ptr()).trim().to_string();
        }
        let list = GetParent(e);
        let main = GetParent(list);
        DestroyWindow(e);
        if !list.is_null() {
            SetFocus(list);
        }
        if keep && !text.is_empty() && !text.contains(['\\', '/', ':']) {
            let renamed = ST.with_borrow(|st| {
                let Some(r) = usize::try_from(i).ok().and_then(|k| st.rows.get(k)) else { return false };
                if r.name == text {
                    return false;
                }
                let src = st.dir.join(&r.name);
                // an item of the public desktop is not in this folder: it stays as it is, as it always did
                if src.is_file() || src.is_dir() { fs::rename(&src, st.dir.join(&text)).is_ok() } else { false }
            });
            if renamed && !main.is_null() {
                PostMessageW(main, WM_APP, 0, 0); // reload once the box is gone
            }
        }
    }
}

unsafe extern "system" fn desk_edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_KEYDOWN if wp == 13 => { desk_edit_close(h, true); return 0; } // Enter keeps it
            WM_KEYDOWN if wp == 27 => { desk_edit_close(h, false); return 0; } // Esc drops it
            WM_CHAR if wp == 13 || wp == 27 => return 0, // no beep
            WM_CHAR if wp == 0x7F => { delete_word(h); return 0; }
            WM_KILLFOCUS if DESK_EDIT.load(Relaxed) == h as isize => { desk_edit_close(h, true); return 0; }
            _ => {}
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(DESK_EDIT_OLD.load(Relaxed)), h, m, wp, lp)
    }
}

/// Puts the rename box over row `i` of the desktop's list, the name selected the way Explorer does it (the extension of a
/// file left out of the selection, the whole name of a folder taken).
unsafe fn desk_rename(list: HWND, i: usize) {
    unsafe {
        let old = DESK_EDIT.swap(0, Relaxed) as HWND;
        if !old.is_null() {
            DestroyWindow(old);
        }
        let Some((name, dir)) = ST.with_borrow(|st| st.rows.get(i).filter(|r| !r.hdr && !is_ns(&r.name)).map(|r| (r.name.clone(), r.dir))) else { return };
        let mut lr = RECT { left: LVIR_LABEL as i32, ..std::mem::zeroed() };
        if put(list, LVM_GETITEMRECT, i, &mut lr as *mut _ as isize) == 0 {
            return; // not laid out: nothing to sit on
        }
        // one line tall, as Windows' own rename box is: the label rect covers both lines of a long name
        let dc = GetDC(list);
        let font = put(list, WM_GETFONT, 0, 0) as HGDIOBJ;
        let old = if font.is_null() { ptr::null_mut() } else { SelectObject(dc, font) };
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);
        if !old.is_null() { SelectObject(dc, old); }
        ReleaseDC(list, dc);
        let h = (tm.tmHeight + tm.tmExternalLeading).max(ui::sc(14)) + ui::sc(6);
        let e = CreateWindowExW(WS_EX_CLIENTEDGE, w("EDIT").as_ptr(), w(&name).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | ES_CENTER as u32 | ES_AUTOHSCROLL as u32,
            lr.left - ui::sc(2), lr.top + ui::sc(DESK_TEXT_DROP) - ui::sc(1), (lr.right - lr.left) + ui::sc(4), h, list, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
        if e.is_null() {
            return;
        }
        let font = put(list, WM_GETFONT, 0, 0) as usize;
        if font != 0 {
            SendMessageW(e, WM_SETFONT, font, 1);
        }
        DESK_EDIT.store(e as isize, Relaxed);
        DESK_EDIT_AT.store(i as isize, Relaxed);
        DESK_EDIT_OLD.store(SetWindowLongPtrW(e, GWLP_WNDPROC, desk_edit_proc as *const () as isize), Relaxed);
        // the extension of a file stays out of the selection, a folder's whole name goes in
        let end = name[..if dir { name.len() } else { name.rfind('.').filter(|&k| k > 0).unwrap_or(name.len()) }].encode_utf16().count();
        SendMessageW(e, EM_SETSEL, 0, end as isize);
        SetFocus(e);
        InvalidateRect(list, &lr, 1);
    }
}

/// Starts renaming row `i`: on the desktop our own box, everywhere else the list-view's own label edit.
unsafe fn edit_label(list: HWND, i: usize) {
    unsafe {
        if desk() {
            desk_rename(list, i);
        } else {
            SetFocus(list);
            put(list, LVM_EDITLABELW, i, 0);
        }
    }
}

/// The name as Windows' desktop lays it out: one line, cut with an ellipsis when the name is a single word too long to
/// fit; two lines when it can break at a separator (or between CJK characters), the second cut with an ellipsis if the
/// rest still does not fit.
unsafe fn desk_lines(dc: windows_sys::Win32::Graphics::Gdi::HDC, name: &str, width: i32) -> Vec<String> {
    let u: Vec<u16> = name.encode_utf16().collect();
    if width <= 0 || u.is_empty() || ui::text_width(dc, &u) <= width { return vec![name.to_string()]; }
    let (mut cut, mut soft) = (0usize, 0usize);
    for k in 1..=u.len() {
        if ui::text_width(dc, &u[..k]) > width { break; }
        cut = k;
        match char::from_u32(u[k - 1] as u32) {
            Some(' ') => soft = k, // Windows breaks a desktop name at spaces, between CJK characters, and nowhere else
            Some(c) if ('\u{2E80}'..='\u{9FFF}').contains(&c) => soft = k,
            _ => {}
        }
    }
    if cut == 0 { return vec![name.to_string()]; }
    if soft == 0 { return vec![ui::ellipsized(dc, &u, width)]; }
    let head = String::from_utf16_lossy(&u[..soft]).trim_end().to_string();
    let tail = &u[soft..];
    let rest = if ui::text_width(dc, tail) <= width { String::from_utf16_lossy(tail) } else { ui::ellipsized(dc, tail, width) };
    vec![head, rest]
}

/// CDDS dispatcher for the desktop: the control asks once for the items, each item is ours to paint (see desk_item).
unsafe fn desk_draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
        CDDS_ITEMPREPAINT => desk_item(cd),
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(m, 0x0204 | 0x0205 | 0x020A | 0x007B | 0x004E | 0x000F) {
            let _code = if m == 0x004E { (*(lp as *const NMHDR)).code as i32 } else { -1 };
        }
        // the topbar switched the RustShell style: the desktop half is taken before the state guard below, since it
        // only reloads a file into atomics and asks for a repaint. Behind the guard a broadcast that arrived while a
        // nested dispatch held the state was dropped, and the boxes kept their old colours until a click redrew them
        if m == rustshell_common::style::msg() {
            rustshell_common::style::reload();
            if desk() {
                desk::fences_restyle(); // the boxes are painted in a see-through layer of their own, above the icon list
                InvalidateRect(h, ptr::null(), 1);
                return 0;
            }
        }
        // same guard as the box window: a nested dispatch (the shell pumping while we hold ST) is dropped
        if ST.with(|c| c.try_borrow().is_err()) { return DefWindowProcW(h, m, wp, lp); }
        if m == rustshell_common::style::msg() {
            // a window with chrome: the tabs, the toolbar and the address pill follow, and the window frame too
            ui::restyle(h);
            return 0;
        }
        match m {
            WM_CREATE => {
                let inst = GetModuleHandleW(ptr::null());
                // desktop mode has no tab bar / address bar: the null handles are harmless to every SendMessage below
                let (mut tab, mut edit) = (0 as HWND, 0 as HWND);
                if !desk() {
                    ui::dark_title(h);
                    mark("dark title");
                    // the chrome (tabs, toolbar, address pill) is one painted window; the address box is a real edit inside its pill
                    tab = CreateWindowExW(0, w("RxChrome").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                    mark("chrome");
                    // the paired window is the file area only: the tree (and its ~330 ms of shell icons) and the Network
                    // ribbon stay with the window it was paired from
                    if !pane_mode() {
                        ui::nav_attach(CreateWindowExW(0, w("RxNav").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()));
                        // the tree itself is built once the window is on screen (WM_NAVBUILD): its shell icons cost ~330 ms of
                        // shell start-up, and a window that waits for them is a window that is not there yet
                        PostMessageW(h, WM_NAVBUILD, 0, 0);
                        mark("nav pane");
                        // the 网络 ribbon: hidden until Network is open (it takes its height from the list then)
                        ui::ribbon_init(CreateWindowExW(0, w("RxRibbon").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 0, 0, h, 0 as _, inst, ptr::null()));
                    }
                    edit = CreateWindowExW(0, w("EDIT").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32, 0, 0, 0, 0, tab, 0 as _, inst, ptr::null());
                    put(edit, WM_SETFONT, ui::font(14, 400, ui::ui_face()) as usize, 1);
                    EDIT_OLD.store(SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
                    thispc::create(h, inst); // This PC's own page: hidden until This PC is open in an icon view
                    mark("this pc page");
                }
                let view = if desk() { LVS_ICON } else { LVS_REPORT };
                // the desktop never scrolls: it is the whole virtual screen, and a scrolling list would move the icons
                // under the boxes (and every position written outside the client rectangle would drag it along)
                let bare = false;
                let extra = if desk() { LVS_NOSCROLL } else if bare { LVS_OWNERDATA } else { LVS_OWNERDATA | LVS_AUTOARRANGE };
                // WS_CLIPCHILDREN: the desktop's rename box is a child of the list, and the hand-painted items must not
                // land on it (they would paint the white name and its shadow over the box)
                let style = if bare { WS_CHILD | WS_VISIBLE | view | extra } else { WS_CHILD | WS_VISIBLE | view | extra | WS_CLIPCHILDREN | LVS_EDITLABELS | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS };
                let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), style, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                if !bare { put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize); }
                mark("list window");
                mark("list window");
                let mut fi: SHFILEINFOW = std::mem::zeroed();
                let il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
                put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
                if desk() {
                    apply_icon_size(list);
                    // transparent background (the desktop paints it) and shadowed labels, readable on light wallpapers too:
                    // the shadow is painted by name_shadow (see WM_NOTIFY), not by LVS_EX_TRANSPARENTSHADOWTEXT, which
                    // some Windows 11 machines ignore
                    let ex = LVS_EX_TRANSPARENTBKGND; // LVS_EX_TRANSPARENTSHADOWTEXT
                    put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
                    for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { put(list, msg, 0, CLR_NONE); }
                    put(list, LVM_SETTEXTCOLOR, 0, 0x00FF_FFFF);
                    reload_wall();
                    // grey (not ClearType) smoothing: on a live wallpaper the labels sit on a colour key, where ClearType leaves coloured fringes
                    // like explorer's desktop: wallpaper apps look for a SHELLDLL_DefView under Progman
                    CreateWindowExW(0, w("SHELLDLL_DefView").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 0, 0, h, 0 as _, inst, ptr::null());
                    watch_desktop(h as isize);
                    SetTimer(h, 7, 2000, None); // live wallpaper on / off (desk::check_live)
                    SetTimer(h, 9, 800, None); // one more icon layout, once the window has its final place
                } else {
                    let himl = ImageList_Create(THUMB, THUMB, ILC_COLOR32, 64, 64);
                    put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl as isize);
                    put(list, LVM_SETICONSPACING, 0, ((THUMB as isize + 34) << 16) | (THUMB as isize + 24));
                    let _ = TX.set(sh::start_thumbs(h as isize));
                    ST.with_borrow_mut(|st| st.himl = himl as isize);
                    // the same columns, in the same order, as Explorer's details view
                    col(list, 0, t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称"), ui::sc(360), false);
                    col(list, 1, t!("Дата изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期"), ui::sc(160), false);
                    col(list, 2, t!("Тип", "Type", ja: "種類", pt: "Tipo", zh: "类型"), ui::sc(140), false);
                    col(list, 3, t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小"), ui::sc(96), true);
                    if !bare {
                    ui::style_list(list);
                    mark("list styled");
                    if single_click() { put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE as usize, LVS_EX_ONECLICKACTIVATE as isize); }
                    preview::attach(list);
                    }
                }
                    ST.with_borrow_mut(|st| { st.list = list; st.tab = tab; st.edit = edit; st.tabs = vec![PathBuf::new()]; });
                    if desk() {
                        // the boxes' titles answer to the mouse before the list does (drag them, right-click them)
                        desk::fences_init();
                        desk::hook_list(list);
                        deskmag::attach(list); // the hover copy grows out of the cell, above the list
                        desk::fences_show(h);
                    }
                apply_view(h, false); // the saved view; the rows are listed once, by load() below
                if !desk() { ui::place_edit(tab); }
                mark("view applied");
                let _ = sh::register_drop(list as _, h as isize);
                if !desk() { let _ = sh::register_drop(ui::nav_window() as _, h as isize); } // drops onto the left pane's folders                if desk() && icons_hidden() { ShowWindow(list, SW_HIDE); }
                // live wallpaper: the list is see-through (colour key), so over empty desktop OLE finds the wallpaper window under it,
                // and walks up from there to the desktop window: it must accept the drop too
                if desk() { let _ = sh::register_drop(h as _, h as isize); }
                let (start, pick) = if desk() { (sh::desktop_dirs().into_iter().next().unwrap_or_default(), None) } else { start_target() };
                mark("window built (classes, chrome, columns)");
                load(h, start);
                mark("first folder listed");

                // the list is still 0x0 here, so scrolling to the row now is lost: select it once the window is shown and sized
                if let Some(name) = pick { PostMessageW(h, WM_SELECT, Box::into_raw(Box::new(name)) as usize, 0); }
                if desk() {
                    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
                    let mut dirs: Vec<PathBuf> = [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos].iter().filter_map(|id| sh::known_dir(id)).collect();
                    dirs.extend(ui::pins());
                    shellwin::register_resident(&dirs);
                } else {
                    shellwin::navigated(&cur_dir());
                    shellwin::register(h as isize);
                }
                // a paired window says hello to the window that started it: that one can close it again, and it notices
                // when the user closes this side instead
                if pane_mode() {
                    if let Some(t) = env::var("RX_PAIR_TOKEN").ok().and_then(|v| v.trim().parse::<isize>().ok()) {
                        if t != 0 { PostMessageW(t as HWND, WM_PAIRED, 0, h as isize); }
                    }
                }
                0
            }
            // the bar came, went or changed size (it sets the work area), or the screen changed: the icon list follows
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE if desk() => {
                if m == WM_DISPLAYCHANGE {
                    reload_wall(); // monitors came, went or changed resolution: each one gets its picture again
                    let (vx, vy, vw, vh) = virt();
                    SetWindowPos(h, HWND_BOTTOM, vx, vy, vw, vh, SWP_NOACTIVATE); // WM_SIZE lays out
                    InvalidateRect(h, ptr::null(), 1);
                    // and once more after the list has its own size: that is when the boxes learn which screen they are
                    // on (a 4K screen unplugged leaves them past the laptop's edge, and the desk would hang on them)
                    SetTimer(h, 9, 700, None);
                } else if wp == SPI_SETDESKWALLPAPER as usize {
                    follow_wallpaper(h);
                } else if wp == SPI_SETWORKAREA as usize {
                    place_desk_list(ST.with_borrow(|st| st.list));
                }
                0
            }
            // mouse buttons 4 / 5 (and keyboard media keys) arrive as APPCOMMAND_BROWSER_BACKWARD / _FORWARD
            0x0319 if !desk() && matches!((lp >> 16) & 0x7FF, 1 | 2) => { nav(h, (lp >> 16) & 0x7FF == 1); 1 }
            // the list reports its button downs here: middle click on a folder row opens it in a new tab
            WM_PARENTNOTIFY if !desk() && (wp & 0xFFFF) as u32 == WM_MBUTTONDOWN => {
                let list = ST.with_borrow(|st| st.list);
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                if WindowFromPoint(pt) == list {
                    ScreenToClient(list, &mut pt);
                    let mut ht: LVHITTESTINFO = std::mem::zeroed();
                    ht.pt = pt;
                    let i = put(list, LVM_SUBITEMHITTEST, 0, &mut ht as *mut _ as isize);
                    let dir = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| r.dir && !r.hdr).map(|r| st.dir.join(&r.name)));
                    if let Some(d) = dir { tab_open(d); }
                }
                0
            }
            WM_SIZE => {
                let list = ST.with_borrow(|st| st.list);
                let (cw, ch) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
                if desk() {
                    place_desk_list(list);
                    desk::size_workerw(cw, ch);
                } else {
                    ui::layout_children(cw, ch);
                    InvalidateRect(h, ptr::null(), 0);
                }
                0
            }
            // the window was dragged to a monitor with another scaling: take the new one and the size the system suggests
            0x02E0 if !desk() => {
                ui::set_scale((wp & 0xFFFF) as u32);
                apply_view(h, false); // the icon cells and rows are measured in the new scale
                if lp != 0 {
                    let r = &*(lp as *const RECT);
                    SetWindowPos(h, 0 as _, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                0
            }
            WM_PAINT if !desk() => { ui::paint_status(h); 0 }
            // the second window of the side-by-side view has come up: keep its handle, so this one can close it again
            WM_PAIRED => { PAIR_H.store(lp, Relaxed); 0 }
            // Ctrl+Shift+D from the message loop (the switch does the same thing when clicked)
            WM_PAIRTOGGLE => { if !desk() && !pane_mode() { pair_toggle(h); } 0 }
            ui::WM_UI => {
                match wp {
                    1 => { let n = ST.with_borrow(|st| st.tabs.len()); if (lp as usize) < n { tab_select(h, lp as usize); } }
                    2 => tab_close_at(h, lp as usize),
                    3 => tab_new(),
                    4 => nav(h, true),
                    5 => nav(h, false),
                    6 => { if let Some(p) = up_of(&cur_dir()) { load(h, p) } }
                    7 => { ui::nav_refresh(); if is_net(&cur_dir()) { net_ask(h, t!("Обновление списка сети…", "Looking at the network again…", ja: "ネットワークを再確認しています…", pt: "Verificando a rede novamente…", zh: "正在刷新网络设备…")); } else if addr_view(&cur_dir()) { NS_ROWS.with_borrow_mut(|(k, _, m)| { k.clear(); m.clear(); }); ns_ask(h, cur_dir().to_string_lossy().into_owned(), t!("Обновление панели управления…", "Reading the Control Panel again…", ja: "コントロール パネルを再読み込みしています…", pt: "Lendo o Painel de Controle novamente…", zh: "正在刷新控制面板…")); } reload(h) }
                    8 => toggle_view(h),
                    9 => search_focus(),
                    10..=14 => {
                        let (list, dir, paths) = selected();
                        match wp {
                            10 | 11 if !paths.is_empty() => match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, wp == 10 && !in_zip()); } Err(e) => warn(h, &e) },
                            12 => { paste(h, &dir); reload(h); }
                            13 if !in_zip() => {
                                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                                if i >= 0 { edit_label(list, i as usize); }
                            }
                            14 if !paths.is_empty() && !in_zip() => { let _ = sh::fileop(h, sh::Op::Delete, &paths, &dir); reload(h); }
                            _ => {}
                        }
                    }
                    15 => tool_menu_new(h),
                    16 => tool_menu_sort(h),
                    18 => tool_menu_view(h),
                    19 => pair_toggle(h), // the side-by-side switch in the toolbar
                    20 => { if let Some(p) = ui::nav_path(lp as usize) { load(h, p); } } // a folder in the left pane
                    21 => { if let Some(p) = ui::crumb_path(lp as usize) { load(h, p); } } // a part of the path in the address pill
                    // the 网络 ribbon's buttons: each one hands the work to the Windows page that owns it
                    30 => net_ribbon_props(h),
                    31 => { if let Some(p) = selected().2.into_iter().next() { activate(h, p, true); } }
                    32 => net_ribbon_rdp(),
                    33 => net_ribbon_add(),
                    34 => net_ribbon_more(h),
                    35 => net_ribbon_center(),
                    22 => { // right-click in the left pane: a Quick access folder gets its own pin / unpin menu, the rest the shell's
                        if ui::nav_qa(lp as usize) {
                            ui::nav_menu(h, lp as usize);
                        } else if let Some(p) = ui::nav_path(lp as usize).filter(|p| !sh::is_portable(p)) {
                            // Eject / Properties of a drive or folder: built on a throwaway thread first, so one extension
                            // that never answers leaves the window alive, and never silently nothing (the same rule the list uses)
                            let paths = vec![p];
                            let picked = if shell_menu_ok(h, &paths) {
                                sh::show(h, &paths, &[]).ok().flatten().or_else(|| unsafe { own_menu(h, &paths, &[], false) })
                            } else {
                                unsafe { own_menu(h, &paths, &[], false) }
                            };
                            match picked {
                                Some(MENU_OPEN) => { if let [p] = &paths[..] { let (p, d) = (p.clone(), p.is_dir()); unsafe { activate(h, p, d) }; } }
                                Some(MENU_COPYPATH) => sh::copy_text(&format!("\"{}\"", paths[0].display())),
                                Some(MENU_PROPS) => properties(&paths[0].clone()),
                                Some(MENU_PIN) => ui::toggle_pin(&paths[0]),
                                _ => {}
                            }
                            ui::nav_init(ui::nav_wnd()); ui::nav_dirty();
                        }
                    }
                    _ => {}
                }
                0
            }
            // WM_DEVICECHANGE: a drive came or went (device tree changed, arrival, removal): the pane lists them (#186)
            0x0219 if !desk() && matches!(wp, 0x0007 | 0x8000 | 0x8004) => { ui::nav_refresh(); 1 }
            WM_ERASEBKGND if desk() && desk::erase(wp as _, h) => 1,
            WM_WINDOWPOSCHANGING if desk() => { // the desktop never rises above other windows
                let wp = &mut *(lp as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags |= SWP_NOACTIVATE;
                0
            }
            // the wheel follows the focus, so the left pane and the This PC page take it when the pointer is over them
            WM_MOUSEWHEEL if !desk() => {
                let d = ((wp >> 16) & 0xFFFF) as i16 as i32;
                let (sx, sy) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
                let nav = ui::nav_wnd();
                let mut r: RECT = std::mem::zeroed();
                if !nav.is_null() { GetWindowRect(nav, &mut r); }
                if !nav.is_null() && sx >= r.left && sx < r.right && sy >= r.top && sy < r.bottom && IsWindowVisible(nav) != 0 {
                    ui::nav_wheel(nav, d);
                } else if thispc::wheel_at(sx, sy, d) {
                } else {
                    return DefWindowProcW(h, m, wp, lp);
                }
                0
            }
            WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
            WM_INITMENUPOPUP if sh::menu_msg(m, wp, lp) => 0,
            WM_DRAWITEM | WM_MEASUREITEM if sh::menu_msg(m, wp, lp) => 1,
            WM_NOTIFY => {
                let nm = &*(lp as *const NMHDR);
                let list = ST.with_borrow(|st| st.list);
                match nm.code {
                    NM_CUSTOMDRAW if nm.hwndFrom == list && desk() => return desk_draw(lp), // the desktop's items are painted by hand
                    NM_CUSTOMDRAW if nm.hwndFrom == list && !desk() && matches!(view(), V_DETAILS | V_MEDIUM | V_SMALL) => return ui::list_draw(lp), // the rows are painted by hand
                    LVN_ITEMCHANGED | LVN_ODSTATECHANGED => { ui::status_dirty(h); if is_net(&cur_dir()) { ui::ribbon_dirty(); } size_pick(lp);
                        // medium icons: the plate wraps the name below the control's item rectangle, so the control's own
                        // repaint of the item leaves the part of a plate that it does not cover behind — the list repaints
                        if view() == V_MEDIUM && !list.is_null() { InvalidateRect(list, ptr::null(), 0); } }
                    // typing a letter jumps to the next row that starts with it (#81): a virtual list asks us to search
                    LVN_ODFINDITEMW if nm.hwndFrom == list => {
                        let f = &*(lp as *const NMLVFINDITEMW);
                        if f.lvfi.flags & (LVFI_STRING | LVFI_PARTIAL) == 0 || f.lvfi.psz.is_null() { return -1; }
                        let mut n = 0;
                        while *f.lvfi.psz.add(n) != 0 { n += 1; }
                        let q = String::from_utf16_lossy(std::slice::from_raw_parts(f.lvfi.psz, n)).to_lowercase();
                        return ST.with_borrow(|st| {
                            let len = st.rows.len();
                            let start = usize::try_from(f.iStart).unwrap_or(0);
                            (0..len).map(|k| (start + k) % len).find(|&i| !st.rows[i].hdr && st.rows[i].name.to_lowercase().starts_with(&q)).map_or(-1, |i| i as isize)
                        });
                    }
                    LVN_GETDISPINFOW => {
                        let it = &mut (*(lp as *mut NMLVDISPINFOW)).item;
                        // a request that arrives while ST is borrowed is skipped; the list repaints later
                        ST.with(|c| {
                            let Ok(mut st) = c.try_borrow_mut() else { return };
                            let State { dir, rows, thumbs, himl, .. } = &mut *st;
                            let Some(i) = usize::try_from(it.iItem).ok() else { return };
                            let Some(r) = rows.get_mut(i) else { return };
                            let net = is_net(dir); // Network's rows are devices, an address page's are panel items: no date, no size, no thumbnails
                            let cp = is_cp(dir);
                            let addr = addr_view(dir);
                            let ns = net || addr;
                            if it.mask & LVIF_TEXT != 0 && it.cchTextMax > 0 {
                                let tiles = view() == V_TILES; // tiles show the type and the size, like Explorer
                                let device = if cp { t!("Элемент панели управления", "Control Panel item", ja: "コントロール パネル項目", pt: "Item do Painel de Controle", zh: "控制面板项").to_string() } else if addr { t!("Элемент", "Item", ja: "項目", pt: "Item", zh: "项目").to_string() } else { t!("Сетевое устройство", "Network device", ja: "ネットワーク デバイス", pt: "Dispositivo de rede", zh: "网络设备").to_string() };
                                let s = if r.hdr { if it.iSubItem == 0 { r.name[1..].to_string() } else { String::new() } } else if ns && !tiles { match it.iSubItem { 0 => r.name.clone(), 2 => device, _ => String::new() } } else if ns { match it.iSubItem { 0 => r.name.clone(), 1 => device, _ => String::new() } } else if tiles { match it.iSubItem { 0 => shown_name(&r.name, desk()), 1 => type_text(&r.name, r.dir), 2 if !r.dir => size_text(r.size), _ => String::new() } } else { match it.iSubItem { 0 => shown_name(&r.name, desk()), 1 => date_text(r.time), 2 => type_text(&r.name, r.dir), _ if r.dir && !r.sized => String::new(), _ => size_text(r.size) } };
                                let u: Vec<u16> = s.encode_utf16().take(it.cchTextMax as usize - 1).collect();
                                ptr::copy_nonoverlapping(u.as_ptr(), it.pszText, u.len());
                                *it.pszText.add(u.len()) = 0;
                            }
                            if r.hdr { if it.mask & LVIF_IMAGE != 0 { it.iImage = I_IMAGENONE; } return; }
                            if it.mask & LVIF_IMAGE != 0 && *thumbs {
                                if r.thumb == -2 {
                                    r.thumb = -1;
                                    if ns { r.thumb = stock_in_thumbs(*himl, r.icon).unwrap_or(-1); }
                                    else {
                                        // the plain icon first: folders and files without a picture keep it, a thumbnail
                                        // replaces it when it arrives
                                        if let Some(idx) = icon_in_thumbs(*himl, &dir.join(&r.name), r.dir) { r.thumb = idx; }
                                        if let Some(tx) = TX.get() { let _ = tx.send((GEN.load(std::sync::atomic::Ordering::Relaxed), i, dir.join(&r.name))); }
                                    }
                                }
                                it.iImage = if r.thumb >= 0 { r.thumb } else { I_IMAGENONE };
                            } else if it.mask & LVIF_IMAGE != 0 {
                                if r.icon < 0 && !ns { r.icon = icon_of(&dir.join(&r.name), r.dir); } // a Network / Control Panel row brought its own
                                // a row listed before the theme was known: let the set learn what its index means
                                if !ns && icons::on() { icons::learn_path(r.icon, &dir.join(&r.name), r.dir); }
                                it.iImage = if desk() { desktop_icon(r.icon) } else { r.icon };
                            }
                        });
                    }
                    LVN_ODFINDITEMW if nm.hwndFrom == list => {
                        // typing a name in the list selects the matching row (#130); -1 = no match, the selection stays
                        let f = &*(lp as *const NMLVFINDITEMW);
                        if f.lvfi.flags & LVFI_STRING == 0 || f.lvfi.psz.is_null() { return -1; }
                        let mut n = 0;
                        while *f.lvfi.psz.add(n) != 0 { n += 1; }
                        let typed = String::from_utf16_lossy(std::slice::from_raw_parts(f.lvfi.psz, n));
                        let start = usize::try_from(f.iStart).unwrap_or(0);
                        let hit = ST.with(|c| c.try_borrow().ok().and_then(|st| {
                            find_row(st.rows.len(), start, &typed, |i| st.rows.get(i).filter(|r| !r.hdr).map(|r| shown_name(&r.name, desk())))
                        }));
                        return hit.map_or(-1, |i| i as LRESULT);
                    }
                    LVN_ITEMACTIVATE => {
                        let a = &*(lp as *const NMITEMACTIVATE);
                        // single-click mode: Ctrl / Shift clicks (2 | 4) only extend the selection
                        if !desk() && a.uKeyFlags & 6 != 0 && single_click() { return 0; }
                        let i = a.iItem;
                        let hit = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| !r.hdr).map(|r| (st.dir.join(&r.name), r.dir)));
                        if let Some((p, is_dir)) = hit { activate(h, p, is_dir); }
                    }
                    // a double click on empty space (a single one in single-click mode) goes up one folder, like QTTabBar
                    // (#139); not on the desktop
                    NM_CLICK | NM_DBLCLK if nm.hwndFrom == list && !desk() && (*(lp as *const NMITEMACTIVATE)).iItem < 0 && (nm.code == NM_CLICK) == single_click() => {
                        PostMessageW(h, WM_NAV, 4, 0);
                    }
                    NM_RCLICK if nm.hwndFrom == list => {
                        // the row under the cursor: This PC and Network have a Properties page of their own. The item the
                        // list names is used when it names one; on the desktop it sometimes does not, so the point it
                        // reports is hit tested then (#the desktop's 属性 must stay on the icon it was asked from)
                        let a = &*(lp as *const NMITEMACTIVATE);
                        let hit = usize::try_from(a.iItem).ok()
                            .and_then(|i| ST.with_borrow(|st| st.rows.get(i).map(|r| r.name.clone())))
                            .filter(|n| n == THIS_PC || n == NET || n == CP)
                            .or_else(|| icon_under_list(list, a.ptAction));
                        let (_, dir, paths) = selected();
                        if !paths.is_empty() { item_menu(h, &dir, &paths); }
                        else if desk() { bg_menu_at(h, hit.as_deref()); }
                        else { bg_menu(h); }
                        return 1; // else WM_CONTEXTMENU opens a second menu (#262)
                    }
                    LVN_COLUMNCLICK => {
                        let c = (*(lp as *const NMLISTVIEW)).iSubItem as usize;
                        let asc = if SORT_COL.load(Relaxed) == c { !SORT_ASC.load(Relaxed) } else { true };
                        SORT_COL.store(c, Relaxed);
                        SORT_ASC.store(asc, Relaxed);
                        let n = ST.with_borrow_mut(|st| {
                            st.rows.retain(|r| !r.hdr);
                            sort_rows(&mut st.rows, c, asc);
                            add_headers(&mut st.rows);
                            st.rows.iter_mut().for_each(|r| r.thumb = -2); // rows moved: thumbnails are asked for again
                            st.rows.len()
                        });
                        reset_thumbs();
                        put(list, LVM_REDRAWITEMS, 0, n as isize - 1);
                    }
                    LVN_BEGINDRAG => {
                        let (_, _, paths) = selected();
                        let paths = match real_paths(&paths) { Ok(p) => p, Err(e) => { warn(h, &e); return 0; } }; // out of a zip: real files first
                        drag_log(&format!("BEGINDRAG desk={} selected={}", desk(), paths.len()));
                        if desk() && paths.is_empty() { // only the Recycle Bin: no file for OLE (#261)
                            let p = (*(lp as *const NMLISTVIEW)).ptAction;
                            desk::drag_start((p.x, p.y));
                            desk::drag_icon(h, list);
                        }
                        if !paths.is_empty() {
                            if desk() { let p = (*(lp as *const NMLISTVIEW)).ptAction; desk::drag_start((p.x, p.y)); }
                            let r = sh::drag(h, &paths);
                            drag_log(&format!("drag finished: {r:?}"));
                            // dropped on the desktop itself: the icons were moved (or went into a folder icon), no reload needed
                            let handled = desk() && desk::drag_end(h, list);
                            drag_log(&format!("moved on the desktop: {handled}"));
                            if !handled { reload(h); }
                        }
                    }
                    LVN_KEYDOWN => {
                        let vk = (*(lp as *const NMLVKEYDOWN)).wVKey as u32;
                        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                        if desk() && matches!(vk, 0x08 | 0x46 | 0x4D | 0x54 | 0x57 | 0x09 | 0x4C | 0x73) { return 0; } // browsing keys make no sense on the desktop
                        let (list, dir, paths) = selected();
                        match vk {
                            0x08 => if let Some(p) = up_of(&dir) { load(h, p) },
                            0x1B if jobs::busy() => { jobs::cancel(); return 0; } // Esc stops packing / unpacking
                            0x2E if !paths.is_empty() && !in_zip() && !is_this_pc(&dir) && !is_net(&dir) && !addr_view(&dir) => { let _ = sh::fileop(h, sh::Op::Delete, &paths, &dir); }
                            // Space: a quick look. Pictures open in photoview, videos / text / anything else in its default app
                            0x20 if !desk() => if let Some(p) = paths.first().filter(|p| p.is_file()) { activate(h, p.clone(), false); },
                            0x71 if !in_zip() && !is_this_pc(&dir) && !is_net(&dir) && !addr_view(&dir) => { // a drive is not renamed here, as in Explorer
                                let i = put(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                                if i >= 0 { edit_label(list, i as usize); }
                                return 0; // a reload would close the box
                            }
                            0x46 if ctrl => { search_focus(); return 0; } // Ctrl+F: address bar in search mode
                            0x73 | 0x4C if vk == 0x73 || ctrl => { // F4 / Ctrl+L: address bar
                                let edit = ST.with_borrow(|st| st.edit);
                                SetFocus(edit);
                                put(edit, EM_SETSEL, 0, -1);
                                return 0;
                            }
                            0x5D if !paths.is_empty() => item_menu(h, &dir, &paths),
                            0x43 | 0x58 if ctrl && !paths.is_empty() => { // from a zip: real files in the temp folder, and only a copy (nothing can be cut out of an archive)
                                match real_paths(&paths) { Ok(p) => { let _ = sh::clip_set(h, &p, vk == 0x58 && !in_zip()); } Err(e) => warn(h, &e) }
                                return 0;
                            }
                            0x41 if ctrl => { // Ctrl+A: select all (state mask LVIS_SELECTED, item -1 = every row)
                                let mut it: LVITEMW = std::mem::zeroed();
                                it.stateMask = LVIS_SELECTED;
                                it.state = LVIS_SELECTED;
                                put(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
                                return 0;
                            }
                            0x56 if ctrl => paste(h, &dir),
                            0x4E if ctrl => {
                                let made = new_entry(&dir, t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹"), true);
                                reload(h);
                                rename_new(made);
                                return 0;
                            }
                            0x48 if ctrl => { SHOW_HIDDEN.fetch_xor(true, Relaxed); } // Ctrl+H: hidden files
                            0x74 => {} // F5: just the reload below
                            0x4D if ctrl => { toggle_view(h); return 0; } // Ctrl+M: the next view
                            0x54 if ctrl => tab_new(),
                            0x57 if ctrl => { tab_close(h); return 0; }
                            0x09 if ctrl => {
                                let next = ST.with_borrow(|st| (st.active + 1) % st.tabs.len());
                                tab_select(h, next);
                                return 0;
                            }
                            _ => return 0,
                        }
                        reload(h);
                    }
                    LVN_BEGINLABELEDITW => {
                        let hdr = ST.with_borrow(|st| usize::try_from((*(lp as *const NMLVDISPINFOW)).item.iItem).ok().and_then(|i| st.rows.get(i)).is_some_and(|r| r.hdr));
                        if hdr || ST.with_borrow(|st| usize::try_from((*(lp as *const NMLVDISPINFOW)).item.iItem).ok().and_then(|i| st.rows.get(i)).is_some_and(|r| is_ns(&r.name) || is_net(&st.dir) || addr_view(&st.dir))) { return 1; } // a heading, a namespace row, a network device or a control panel item cannot be renamed
                        let e = SendMessageW(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) as HWND;
                        if e != 0 as HWND { LABEL_OLD.store(SetWindowLongPtrW(e, GWLP_WNDPROC, label_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed); }
                    }
                    LVN_ENDLABELEDITW => {
                        let it = &(*(lp as *const NMLVDISPINFOW)).item;
                        if !it.pszText.is_null() {
                            let new = wstr(it.pszText);
                            // reject separators so a rename can never move the item
                            if !new.is_empty() && !new.contains(['\\', '/', ':']) {
                                ST.with_borrow(|st| if let Some(r) = usize::try_from(it.iItem).ok().and_then(|i| st.rows.get(i)) { let _ = fs::rename(st.dir.join(&r.name), st.dir.join(&new)); });
                                PostMessageW(h, WM_APP, 0, 0); // reload after the edit control is gone
                            }
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_SETFOCUS => { SetFocus(ST.with_borrow(|st| st.list)); 0 }
            WM_APP => { reload(h); 0 }
            WM_SELECT => { select_row(&Box::from_raw(wp as *mut String)); 0 }
            // the left pane's rows, once the window is on screen: the shell's icons for its folders are the slowest part of a
            // start, and nothing in the window waits for them any more
            WM_NAVBUILD => {
                ui::nav_init(ui::nav_wnd());
                ui::nav_dirty();
                mark("nav tree built");
                0
            }
            shellwin::WM_SHELL_SELECT => { shell_select(h as isize, *Box::from_raw(lp as *mut PathBuf)); 0 }
            // the shell's answer for the Network folder: the devices it found just now
            WM_NET => {
                let v = *Box::from_raw(wp as *mut Vec<(String, String, i32)>);
                NET_BUSY.store(false, Relaxed);
                let changed = NET_ROWS.with_borrow_mut(|m| if *m == v { false } else { *m = v; true });
                if !desk() {
                    ui::set_note(None);
                    if changed && is_net(&cur_dir()) { reload(h) } else { ui::status_dirty(h) }
                }
                0
            }
            // while Network is open the shell is asked again now and then: the devices come and go
            WM_TIMER if !desk() && wp == 11 => { if is_net(&cur_dir()) { net_ask(h, "") } 0 }
            // the details list shows sizes: the folders it is showing that are still unmeasured are asked for here, so a
            // folder's walk never blocks the listing itself and scrolling into view is what starts it
            WM_TIMER if !desk() && wp == 13 => { size_visible(h); 0 }
            // the side-by-side view: when the user closes the other window, this one goes back where it stood and the
            // switch goes off, rather than the two staying half a screen wide with a switch that lies
            WM_TIMER if !desk() && wp == 14 => {
                if PAIR.load(Relaxed) {
                    let p = PAIR_H.load(Relaxed);
                    if p != 0 && IsWindow(p as HWND) == 0 { pair_close(h); }
                }
                0
            }
            // the open folder is watched: a file that lands there from outside the window (a compressor, a download, a
            // copy made by another program) changes the folder's own stamp, and the list follows it without an F5. Our own
            // jobs touch it too, so this stands still while one runs: WM_JOB lists the folder when it ends
            WM_TIMER if !desk() && wp == 15 => {
                let moved = DIR_SEEN.with(|d| {
                    let mut d = d.borrow_mut();
                    let Some((p, seen)) = d.as_mut() else { return false };
                    let now = fs::metadata(p.as_str()).and_then(|m| m.modified()).ok();
                    if now == *seen { return false; }
                    *seen = now;
                    true
                });
                if moved && !jobs::busy() { reload(h); }
                0
            }
            // the safety net for a window laid out before the shell settled the monitor's scaling: one more layout
            WM_TIMER if !desk() && wp == 12 => {
                KillTimer(h, 12);
                let mut cr: RECT = std::mem::zeroed();
                GetClientRect(h, &mut cr);
                ui::layout_children(cr.right, cr.bottom);
                ui::nav_dirty();
                ui::nav_log(format!("timer: relayout cw={} ch={}", cr.right, cr.bottom));
                0
            }
            // the shell's answer for an address page (Control Panel, 字体, 程序和功能 …): its name and its items as it lists them now
            WM_NS => {
                let (addr, name, v) = *Box::from_raw(wp as *mut (String, String, Vec<(String, String, i32, bool, Vec<u8>)>));
                NS_BUSY.store(false, Relaxed);
                let changed = NS_ROWS.with_borrow_mut(|(k, n, m)| { let same = *k == addr && *m == v && *n == name; *k = addr.clone(); *n = name; *m = v; !same });
                if !desk() {
                    ui::set_note(None);
                    if changed && cur_dir().to_string_lossy() == addr.as_str() { reload(h) } else { ui::status_dirty(h) }
                }
                0
            }
            WM_JOB => {
                let err = *Box::from_raw(wp as *mut Option<String>);
                reload(h);
                ui::status_dirty(h);
                if let Some(e) = err { MessageBoxW(h, w(&e).as_ptr(), w("RustShell Explorer").as_ptr(), MB_ICONWARNING); }
                0
            }
            WM_NAV => {
                match wp {
                    1 => nav(h, true),
                    2 => nav(h, false),
                    3 => { let (_, dir, sel) = selected(); properties(&sel.first().cloned().unwrap_or(dir)); }
                    _ => if let Some(p) = up_of(&cur_dir()) { load(h, p) },
                }
                0
            }
            WM_DIRSIZE => {
                let (era, name, n) = *Box::from_raw(wp as *mut (u32, String, u64));
                if era == GEN.load(Relaxed) {
                    let (list, row) = ST.with_borrow_mut(|st| (st.list, st.rows.iter_mut().position(|r| r.dir && r.name == name).inspect(|&i| { st.rows[i].size = n; st.rows[i].sized = true; })));
                    if let Some(i) = row { put(list, LVM_REDRAWITEMS, i, i as isize); }
                }
                0
            }
            // the view was switched and its rows listed; repaint now that no call is holding the state, so every row's
            // picture is resolved and drawn (the first paint runs while the rows are still being set up)
            WM_REPAINT => {
                let list = ST.with_borrow(|st| st.list);
                if !list.is_null() { InvalidateRect(list, ptr::null(), 1); }
                0
            }
            WM_THUMB => {                let (era, row, bmp) = *Box::from_raw(wp as *mut (u32, usize, isize));
                let (list, himl) = ST.with_borrow(|st| (st.list, st.himl));
                if era == GEN.load(std::sync::atomic::Ordering::Relaxed) {
                    let idx = ImageList_Add(himl as _, bmp as _, ptr::null_mut());
                    let ok = idx >= 0 && ST.with_borrow_mut(|st| st.rows.get_mut(row).map(|r| r.thumb = idx).is_some());
                    if ok { put(list, LVM_REDRAWITEMS, row, row as isize); }
                }
                windows_sys::Win32::Graphics::Gdi::DeleteObject(bmp as _);
                0
            }
            WM_GO => {
                let (edit, list) = ST.with_borrow(|st| (st.edit, st.list));
                if wp == 13 {
                    let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
                    let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) as usize;
                    let p = PathBuf::from(String::from_utf16_lossy(&buf[..n]).trim().trim_matches('"'));
                    let text = String::from_utf16_lossy(&buf[..n]);
                    if let Some(q) = text.trim().strip_prefix('?') {
                        if !q.trim().is_empty() { search(h, q.trim()); SetFocus(list); return 0; } // keep the query in the bar
                    } else if p.is_dir() || zipx::split_zip(&p).is_some() { load(h, p); } // also a path inside a .zip
                }
                SetWindowTextW(edit, w(&cur_dir().to_string_lossy()).as_ptr()); // also undoes a bad path / Esc
                SetFocus(list);
                0
            }
            // a click on the desktop itself, not on the icon list (which has its own NM_RCLICK menu): icons hidden, or
            // a secondary monitor, where the list does not reach (#125)
            WM_CONTEXTMENU if desk() && (icons_hidden() || wp as HWND == h) => { bg_menu(h); 0 }
            WM_DESKCHANGED => { SetTimer(h, 8, 300, None); 0 } // debounce
            // waits out a drag or an open name box
            WM_TIMER if desk() && wp == 8 => {
                if !desk::dragging() && put(ST.with_borrow(|st| st.list), LVM_GETEDITCONTROL, 0, 0) == 0 {
                    KillTimer(h, 8);
                    reload(h);
                }
                0
            }
            desk::SPAWN_WORKERW if desk() => { desk::spawn_workerw(h); 0 }
            // the icon grid is laid out once more after the window has its place: the first pass may run while the list is
            // still at its start size, which would leave the icons on the wrong monitor (#288)
            WM_TIMER if desk() && wp == 9 => {
                KillTimer(h, 9);
                let list = ST.with_borrow(|st| st.list);
                if !list.is_null() { desk::relayout(list); InvalidateRect(list, ptr::null(), 1); }
                0
            }
            WM_TIMER if desk() && wp == 7 => {
                follow_wallpaper(h);
                // the style may have moved on without the broadcast reaching this window: the boxes and the icons
                // wear the new colours from here, two seconds at most after the switch. The bar's opacity is part of what
                // the boxes are painted with, since their bar is as see-through as the topbar's — and so is the depth of
                // their shade, which Settings cycles (the broadcast carries colours, not that number).
                let st = (rustshell_common::style::style() as u32)
                    | ((rustshell_common::style::bar_opacity() as u32) << 8)
                    | ((rustshell_common::style::plate_shadow() as u32) << 16);
                if PAINTED_STYLE.with(|c| c.replace(st)) != st {
                    desk::fences_restyle();
                    InvalidateRect(h, ptr::null(), 1);
                }
                let list = ST.with_borrow(|st| st.list);
                // the face and the size of the desktop's names are Settings' to change: taken on here, two seconds at
                // most after the click, because a font may only be swapped between paints, never inside one
                let refont = !list.is_null() && desk_font_stale();
                if refont { apply_icon_size(list); }
                let spaced = set_desktop_spacing(list);
                desk::check_live(list);
                follow_bin(list);
                if spaced || refont { reload(h); }
                0
            }
            // Alt+F4 on the desktop or its icon list (Windows passes it up to us) ends up here. Like Explorer's desktop it
            // offers to shut down; DefWindowProcW would destroy the desktop, wallpaper and icons included (#189)
            WM_CLOSE if desk() => { power::ask(); 0 }
            // the size is remembered as soon as the drag ends, not only on a clean close: a window that is killed
            // (a restart of the shell, a crash) otherwise comes back with the size it had before the user resized it
            // a half screen window of the side-by-side view is not a place the user chose: window.txt keeps the place it
            // had before the split (pair.txt), so the next window opens the size it always had
            WM_EXITSIZEMOVE => { if !desk() && !pane_mode() && !PAIR.load(Relaxed) { save_place(h); } 0 }
            WM_DESTROY => {
                // closing this side closes the other one too: a paired window left on its own would have nothing to come
                // back to, and the switch lives in this window
                let paired = PAIR.swap(false, Relaxed);
                let p = PAIR_H.swap(0, Relaxed);
                if paired && p != 0 && IsWindow(p as HWND) != 0 { PostMessageW(p as HWND, WM_CLOSE, 0, 0); }
                if !desk() && !pane_mode() && !paired { save_place(h); }
                shellwin::revoke();
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// Control Panel, Recycle Bin, "This PC" arrive as shell addresses (`::{GUID}`, `shell:...`), not folders: not ours to show (#85, #80, #70).
fn namespace_target() -> Option<String> {
    env::args().skip(1).find_map(|a| {
        let t = a.trim_matches('"').rsplit(',').next().unwrap_or("").to_string(); // `/e,::{...}`
        let l = t.to_lowercase();
        (l.starts_with("::{") || l.starts_with("shell:")).then_some(t)
    })
}

/// "This PC" arrives as its address from a shortcut, Start or this program's own desktop row.
fn this_pc_addr(t: &str) -> bool {
    let l = t.trim_matches('"').to_lowercase();
    l.contains("20d04fe0-3aea-1069-a2d8-08002b30309d") || l == "shell:mycomputerfolder"
}

/// `--bin`, or the Recycle Bin's own address (`::{645FF040-...}`, `shell:RecycleBinFolder`) from Start, search or a shortcut.
fn bin_wanted() -> bool {
    env::args().any(|a| a == "--bin") || namespace_target().is_some_and(|t| { let l = t.to_lowercase(); l.contains("645ff040-5081-101b-9f08-00aa002f954e") || l.ends_with("recyclebinfolder") })
}

/// Startup tracing, off unless RS_START=1 is in the environment: each mark appends the milliseconds since the first one to
/// %TEMP%\rust-explorer-start.log. It is how a start that feels slow is cut into phases worth looking at, instead of guessed at.
pub(crate) fn mark(what: &str) {
    use std::{io::Write, sync::OnceLock};
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    if env::var_os("RS_START").is_none() { return; }
    let ms = T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(env::temp_dir().join("rust-explorer-start.log")) {
        let _ = writeln!(f, "{ms:8.1} ms  {what}");
    }
}

/// Per-monitor DPI awareness v2 (SetProcessDpiAwarenessContext(-4)), looked up at run time because the Win32 feature that
/// would declare it is not enabled. Falls back to the old system awareness on a Windows without it.
fn dpi_aware_per_monitor() {
    unsafe {
        let u = GetModuleHandleW(w("user32.dll").as_ptr());
        let f = if u.is_null() { None } else { windows_sys::Win32::System::LibraryLoader::GetProcAddress(u, w("SetProcessDpiAwarenessContext").as_ptr().cast()) };
        if let Some(f) = f {
            let f: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(f);
            if f(-4) != 0 { return; }
        }
        SetProcessDPIAware();
    }
}

fn main() {
    // a delete Explorer was asked to do for us (see recycle::via_shell): no window, no shell, delete and go
    if recycle::run_shell_job() { return; }
    mark("main");
    let bin = bin_wanted();
    if let Some(t) = namespace_target().filter(|_| !bin) {
        // a panel item that draws a page of its own (Windows Defender Firewall, 电源选项, 网络和共享中心, the entries of
        // 系统和安全 …): Explorer draws that page, this program would show an empty window (#a panel item's own page)
        if cp_item_addr(&t) {
            explorer_open(&t);
            return;
        }
        // This PC and Network are ours to show: their items, in this program's own window (#85 gave This PC to Explorer,
        // which is what to stop; Network followed it to a real Explorer window, which is what this replaces)
        if !this_pc_addr(&t) && !net_addr(&t) && !cp_addr(&t) {
            // control.exe opens its own window; explorer.exe given a namespace address opens it directly (no folder verb involved)
            // Only the "open" verb of folders is ours: control.exe and explorer.exe <address> both come back here through it
            // (an endless control.exe <-> rust-explorer loop, flickering cursor). The "explore" verb still has Explorer's own
            // handler, so it shows the panel / Recycle Bin in a real Explorer window. The hop mark stops any loop that remains.
            if env::var_os("RX_NS_HOP").is_none() {
                let addr = if t.starts_with("::") { format!("shell:{t}") } else { t };
                unsafe { env::set_var("RX_NS_HOP", "1") }; // inherited by whatever the shell starts from here
                let (f, v) = (w(&addr), w("explore"));
                let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
                sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
                sei.fMask = 0x0000_0100 | 0x0000_0400; // SEE_MASK_NOASYNC (we exit right after) | SEE_MASK_FLAG_NO_UI
                sei.lpVerb = v.as_ptr();
                sei.lpFile = f.as_ptr();
                sei.nShow = SW_SHOWNORMAL;
                unsafe { ShellExecuteExW(&mut sei) };
            }
            return;
        }
        // fall through: start_target hands the address on, load() reads it as This PC and lists the drives
    }
    sh::init();
    mark("shell + COM ready");
    unsafe {
        let desktop = env::args().nth(1).as_deref() == Some("--desktop");
        // --pane: the file area only, opened by the side-by-side switch of another window
        if env::args().any(|a| a == "--pane") { PANE.store(true, Relaxed); }
        // A folder window is per-monitor DPI aware, so 150 % draws 9 pt text at 18 px, exactly like Explorer, instead of a
        // 96 dpi drawing stretched by the system (which is why its text came out smaller than Explorer's). The desktop stays
        // system aware: its fences are stored in the old pixel space and must not move.
        if desktop { SetProcessDPIAware(); } else { dpi_aware_per_monitor(); }
        ui::init_scale();
        ui::gdiplus_start();
        ui::dark_mode();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
        mark("dpi + gdiplus + theme + common controls");
        if bin { sh::init(); return recycle::run(); } // OLE: for dragging out
        let inst = GetModuleHandleW(ptr::null());
        let cls = w("RustExplorer");
        // desktop without a wallpaper file shows black, not window white
        // desktop: COLOR_BACKGROUND, the user's solid colour when there is no picture, never black (#108, #111)
        let bg = if desktop { windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(1) as _ } else { windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(ui::pal().bg) };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::proc), hInstance: inst, lpszClassName: w("RxChrome").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::nav_proc), hInstance: inst, lpszClassName: w("RxNav").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ui::ribbon_proc), hInstance: inst, lpszClassName: w("RxRibbon").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(thispc::proc), hInstance: inst, lpszClassName: w("RxThisPc").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
        if desktop {
            // one desktop only: a second copy would list the same icons again, cost its own hundred megabytes and paint
            // under the first one (a supervisor restarting it while the old one is still alive is how that happens)
            // one desktop only: a second copy would list the same icons again, cost its own hundred megabytes and paint
            // under the first one (a supervisor restarting it while the old one is still alive is how that happens).
            // But the old window outliving a killed process for a moment is not a reason to step aside: wait for it to go,
            // up to fifteen seconds. Returning at once left the screen with no desktop at all after every redeploy.
            if !FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()).is_null() {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
                while !FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()).is_null() && std::time::Instant::now() < until {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                if !FindWindowW(w("Progman").as_ptr(), w("rs-desktop").as_ptr()).is_null() { return; }
            }
            DESKTOP.store(true, Relaxed);
            // the whole screen: it paints the wallpaper too; the icon list sits above the bar (desk_top / desk_bottom)
            // class "Progman" like explorer's desktop, so Wallpaper Engine & co. find it; title "rs-desktop" tells it apart
            // from explorer's ("Program Manager") for rs-shell
            let pm = w("Progman");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: pm.as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: bg, ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::workerw_proc), hInstance: inst, lpszClassName: w("WorkerW").as_ptr(), ..std::mem::zeroed() });
            // CS_DBLCLKS: a double click on a box's title rolls it up (without it the window never gets WM_LBUTTONDBLCLK)
            RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(desk::fences_proc), hInstance: inst, lpszClassName: w("rs-fences").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::slot_proc), hInstance: inst, lpszClassName: w("rs-slot").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::dash_proc), hInstance: inst, lpszClassName: w("rs-dash").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(desk::fset_proc), hInstance: inst, lpszClassName: w("rs-fset").as_ptr(), hCursor: LoadCursorW(0 as _, IDC_ARROW), ..std::mem::zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: inst, lpszClassName: w("SHELLDLL_DefView").as_ptr(), ..std::mem::zeroed() });
            let (vx, vy, vw, vh) = virt(); // every monitor: the wallpaper reaches the secondary ones too (#67)
            let d = CreateWindowExW(WS_EX_TOOLWINDOW, pm.as_ptr(), w("rs-desktop").as_ptr(), WS_POPUP, vx, vy, vw, vh, 0 as _, 0 as _, inst, ptr::null());
            SetWindowPos(d, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        } else {
            if let Some((c, a)) = fs::read_to_string(sort_file()).ok().as_deref().and_then(parse_sort) {
                SORT_COL.store(c, Relaxed); // the order the last window had (#218)
                SORT_ASC.store(a, Relaxed);
            }
            // where it was last closed, maximized again if it was (#71); a first start gets the default size
            let win = CreateWindowExW(0, cls.as_ptr(), ptr::null(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, ui::sc(1000), ui::sc(660), 0 as _, 0 as _, inst, ptr::null());
            ui::init_scale_for(win); // this monitor's real DPI, now that there is a window to ask
            // a place that covers the work area is the shell's full screen layout rather than a window the user sized (an
            // older build wrote one down): the default size is used then, as on a first start
            // a paired window is placed by the window that started it (RX_PAIR_RECT, screen pixels): that place is not
            // its own to keep, so window.txt is neither read nor written for it
            let pair_rect = env::var("RX_PAIR_RECT").ok().and_then(|v| {
                let n: Vec<i32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                match &n[..] { [l, t, w, ht] if *w > 100 && *ht > 100 => Some(RECT { left: *l, top: *t, right: l + w, bottom: t + ht }), _ => None }
            });
            let start = pair_rect.map(|r| (false, r)).or_else(|| saved_place().filter(|p| p.0 || !fills_work(&p.1)));
            match start {
                // screen pixels, which is what save_place writes: the window comes back at the size it was closed at
                Some((max, r)) => {
                    SetWindowPos(win, 0 as _, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    // a paired window takes the half its partner handed it: clamping it to nine tenths of the screen
                    // would leave it shorter than the window beside it, and the two would not line up
                    if !max && pair_rect.is_none() { fit_saved(win); } // a saved size off another screen / scale still fits this one
                    ShowWindow(win, if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
                    // an ordinary window says where it belongs, so that the dock brings it back there rather than over the
                    // screen; a maximized one already has the screen as its own place
                    if !max { note_restore(win); }
                }
                None => {
                    // the default size is in scaled pixels too, now that the scale is known
                    SetWindowPos(win, 0 as _, 0, 0, ui::sc(1000), ui::sc(660), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    ShowWindow(win, SW_SHOWNORMAL);
                    note_restore(win);
                }
            }
            // A window opened at login is sized while the scaling is still the login screen's, and the pane was once laid
            // out from that width and stayed 0 px wide until the window was resized by hand: lay the children out from the
            // size the window really has now, then once more after the shell has settled (the timer below).
            mark("shown");
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(win, &mut cr);
            mark("client rect");
            ui::layout_children(cr.right, cr.bottom);
            mark("children laid out");
            SetTimer(win, 12, 4000, None);
            SetTimer(win, 13, 700, None); // the details list: sizes of the folders it shows, asked as they come into view
            SetTimer(win, 14, 900, None); // the side-by-side view: has the other window been closed?
            mark("window shown, children laid out");
        }
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0 as _, 0, 0) > 0 {
            // Alt+Left / Right / Up / Enter arrive as WM_SYSKEYDOWN at the list, which never reports them: handle them here
            if msg.message == WM_SYSKEYDOWN && !desk() {
                let act = match msg.wParam { 0x25 => 1, 0x27 => 2, 0x0D => 3, 0x26 => 4, _ => 0 };
                if act != 0 { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_NAV, act, 0); continue; }
            }
            // Ctrl+Shift+D: the side-by-side view on / off, wherever the focus is in the window
            if msg.message == WM_KEYDOWN && msg.wParam == 0x44 && !desk() && !pane_mode() {
                let down = |v: i32| (GetKeyState(v) as u16 & 0x8000) != 0;
                if down(VK_CONTROL as i32) && down(0x10) { PostMessageW(GetAncestor(msg.hwnd, GA_ROOT), WM_PAIRTOGGLE, 0, 0); continue; }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}


#[cfg(test)]
mod tests {
    #[test]
    fn desktop_grid_reaches_the_bottom_row() {
        let cy = super::desktop_row_spacing(1038, 82);
        assert_eq!(cy, 79);
        assert_eq!(1038 / cy, 13);
        assert_eq!(super::desktop_row_spacing(120, 96), 96); // do not squeeze short views excessively
    }

    #[test]
    fn desktop_icons_render_in_a_custom_size_list() {
        unsafe {
            let _ = super::InitCommonControlsEx(&super::INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<super::INITCOMMONCONTROLSEX>() as u32,
                dwICC: super::ICC_LISTVIEW_CLASSES,
            });
            let list = super::ImageList_Create(27, 27, super::ILC_COLOR32 | super::ILC_MASK, 1, 1);
            assert_ne!(list, 0);
            super::DESK_IL.set(list as isize);
            let index = super::desktop_icon(0);
            assert!(index >= 0);
            let icon = super::ImageList_GetIcon(list, index, super::ILD_NORMAL as u32);
            assert!(!icon.is_null());
            super::DestroyIcon(icon);
            super::ImageList_Destroy(list);
            super::DESK_IL.set(0);
        }
    }

    #[test]
    fn desktop_follows_the_bars_current_edge() {
        use rustshell_common::style::{Side, Style};
        let top = super::RECT { left: 0, top: 0, right: 1920, bottom: 34 };
        let bottom = super::RECT { left: 0, top: 1046, right: 1920, bottom: 1080 };
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Normal, false, bottom, 1080), (0, 34));
        assert_eq!(super::bar_strips(Side::Bottom, Style::Tiling, false, top, 1080), (34, 0));
        assert_eq!(super::bar_strips(Side::Top, Style::Normal, true, top, 1080), (0, 0));
    }

    #[test]
    fn typing_a_name_finds_the_row_not_the_first_one() {
        let rows = [None, Some("Apps"), Some("Documentos"), Some("docs.txt"), None, Some("Música"), Some("zip")];
        let at = |i: usize| rows[i].map(str::to_string);
        let find = |start, typed| super::find_row(rows.len(), start, typed, at);
        assert_eq!(find(0, "z"), Some(6)); // used to land on row 0
        assert_eq!(find(0, "DOC"), Some(2)); // case is ignored
        assert_eq!(find(3, "doc"), Some(3)); // the search starts at the given row ...
        assert_eq!(find(4, "doc"), Some(2)); // ... and wraps round to the top
        assert_eq!(find(0, "mú"), Some(5)); // accents are plain characters
        assert_eq!(find(0, "x"), None); // no match: the selection stays
        assert_eq!(find(0, ""), None);
        assert_eq!(find(99, "a"), Some(1)); // a stale start row is clamped
        assert_eq!(super::find_row(0, 0, "a", |_| None), None);
    }

    #[test]
    fn window_place_parses_and_rejects_junk() {
        let (max, r) = super::parse_place("max 10 20 1010 680").unwrap();
        assert!(max);
        assert_eq!((r.left, r.top, r.right, r.bottom), (10, 20, 1010, 680));
        assert!(!super::parse_place("normal -1900 5 -900 700").unwrap().0); // a monitor left of the primary
        assert!(super::parse_place("max 0 0 50 50").is_none()); // collapsed
        assert!(super::parse_place("max 0 0 800").is_none());
        assert!(super::parse_place("big 0 0 800 600").is_none());
        assert!(super::parse_place("").is_none());
        assert_eq!(super::parse_sort("1 0\n"), Some((1, false)));
        assert_eq!(super::parse_sort("3 1"), Some((3, true)));
        assert!(super::parse_sort("9 1").is_none() && super::parse_sort("").is_none());
    }

    #[test]
    fn a_zip_opens_like_a_folder_and_gives_real_files() {
        let d = std::env::temp_dir().join(format!("rx-zipview-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("f.txt"), "hello").unwrap();
        let z = d.join("a.zip");
        let mut w = zipx::Writer::new(fs::File::create(&z).unwrap());
        w.add_prepared(zipx::prepare("inner/f.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("top.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let names = |dir: &PathBuf| rows_of(dir).unwrap().into_iter().map(|r| format!("{}{}", r.name, if r.dir { "/" } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(&z), ["inner/", "top.txt"]); // folders first
        assert_eq!(names(&z.join("inner")), ["f.txt"]);
        assert!(rows_of(&d.join("nothing.zip")).is_none());
        let paths = [z.join("inner").join("f.txt"), z.join("top.txt")];
        let real = real_paths(&paths).unwrap();
        assert!(real.iter().all(|p| p.is_file() && fs::read_to_string(p).unwrap() == "hello"), "{real:?}");
        assert_eq!(real_paths(&[d.join("f.txt")]).unwrap(), [d.join("f.txt")], "ordinary files stay as they are");
        assert!(zip_names(&[z.join("top.txt"), d.join("f.txt")]).is_none(), "mixed selections are not archive selections");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(real[0].parent().unwrap());
    }

    /// By hand (needs the real shell): `cargo test -p rust-explorer system_zip -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn system_zip_is_not_in_the_menu() {
        sh::init();
        let f = std::env::temp_dir().join("rx-menu-dump.txt");
        std::fs::write(&f, "x").unwrap();
        let menu = sh::menu_dump(&[f.clone()]);
        let _ = std::fs::remove_file(f);
        println!("{}", menu.join("
"));
        assert!(menu.iter().any(|l| l.contains("Se&nd to") || l.contains("Send to") || l.contains("&Delete") || l.contains("Delete")), "the menu is there");
        if let Some(n) = sh::system_zip_name() { assert!(!menu.iter().any(|l| l.trim().starts_with(&n)), "{n} should be gone"); }
    }

    use super::*;

    fn r(name: &str, dir: bool, size: u64, time: u64) -> Row { Row { name: name.into(), dir, size, sized: !dir, time, icon: -1, thumb: -2 , hdr: false } }
    fn names(v: &[Row]) -> Vec<&str> { v.iter().map(|r| r.name.as_str()).collect() }

    #[test]
    fn desktop_rows_show_file_names_without_shortcut_extensions() {
        assert_eq!(shown_name(r"C:\Users\Public\Desktop\Steam.lnk", true), "Steam");
        assert_eq!(shown_name("Notes.txt", true), "Notes.txt");
        assert_eq!(shown_name(super::BIN, true), "Корзина");
        assert_eq!(shown_name(r"C:\x\Game.URL", true), "Game");
        assert_eq!(shown_name(r"C:\x\Steam.lnk", false), "Steam.lnk"); // a folder list shows the name, not the path
    }

    #[test]
    fn folders_first_then_by_the_chosen_column() {
        let mut v = vec![r("b.txt", false, 5, 1), r("A", true, 0, 2), r("a.txt", false, 9, 3)];
        sort_rows(&mut v, 0, true);
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 3, false); // biggest first, the folder still on top
        assert_eq!(names(&v), ["A", "a.txt", "b.txt"]);
        sort_rows(&mut v, 1, true); // oldest first
        assert_eq!(names(&v), ["A", "b.txt", "a.txt"]);
    }

    #[test]
    fn search_hit_paths_sort_by_file_name() {
        let mut v = vec![r("C:\\z\\b.txt", false, 1, 1), r("D:\\a\\a.txt", false, 1, 1)];
        sort_rows(&mut v, 0, true);
        assert_eq!(names(&v), ["D:\\a\\a.txt", "C:\\z\\b.txt"]);
    }

    #[test]
    fn history_goes_back_and_forward_and_a_new_visit_drops_the_forward_trail() {
        let mut h = Hist::default();
        for p in ["a", "b", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("b".into()));
        h.visit("x".into()); // from b: c is no longer ahead
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("b".into()));
        h.visit("x".into()); h.visit("x".into()); // same folder twice is one step
        assert_eq!(h.v.len(), 3);
    }

    #[test]
    fn type_and_size_read_like_explorers() {
        // the tests run in Russian (lang!() in a test build), like Explorer's own Type column
        assert_eq!(type_text("x", true), "Папка с файлами");
        assert_eq!(type_text("a.txt", false), "Файл TXT");
        assert_eq!(type_text("C:\\d\\b.tar.gz", false), "Файл GZ");
        assert_eq!(type_text(".gitignore", false), "Файл"); // a dot file has no extension
        assert_eq!(type_text("Makefile", false), "Файл");
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(size_text(3 << 30), "3.00 GB");
    }

    #[test]
    fn dates_are_formatted_and_zero_is_blank() {
        assert_eq!(date_text(0), "");
        let t = date_text(132_000_000_000_000_000); // some day in 2019, local time zone
        assert!(t.len() == 16 && t.starts_with("20"), "{t}");
    }
}

#[cfg(test)]
mod search_tests {
    #[test]
    fn local_search_finds_names_below_the_folder() {
        let d = std::env::temp_dir().join(format!("rx-search-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"sub\deep")).unwrap();
        for f in [r"Report.txt", r"sub\notes.md", r"sub\deep\REPORT-2.pdf"] { std::fs::write(d.join(f), "x").unwrap(); }
        let (rows, cut, flipped) = super::local_search(&d, "report");
        let (wrong, _, was_flipped) = super::local_search(&d, "кузщке"); // "report" typed in the Russian layout
        let mut names: Vec<String> = rows.iter().map(|r| std::path::Path::new(&r.name).file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(names, ["REPORT-2.pdf", "Report.txt"]); // any case, any depth, absolute paths
        assert!(!cut && !flipped);
        assert!(was_flipped && wrong.len() == 2);
    }

    #[test]
    fn layout_flip_both_ways() {
        assert_eq!(super::flip_layout("сфкпщ"), "cargo");
        assert_eq!(super::flip_layout("ljrevtyns"), "документы");
        assert_eq!(super::flip_layout("Ыфму"), "Save");
    }
}
