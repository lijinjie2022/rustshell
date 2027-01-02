// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
// topbar: replaces the Windows taskbar with a panel on the chosen screen edge,
// drawn in the Windows 11 taskbar palette: Start, pinned apps and open windows in the center; tray apps, language, wifi,
// volume, battery and date/time on the right. `--restore` brings the normal taskbar back (used by uninstall).
#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
    thread,
    sync::Mutex,
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
};
#[macro_use]
extern crate rustshell_common;
use rustshell_common as i18n;
use rustshell_common::style::{Style, card, on_accent, pal, rgb, style, ui_face};
mod clip;
mod widgets; // the mods' widgets on the bar
mod hist;
mod fly;
mod quick;
mod tray;
mod hotplug; // the hot-plug icon: the USB sticks and cards in the tray, and taking them out safely
mod status;
mod run;
mod shot;
mod lang;
mod settings;
mod second; // a bar on every other monitor
mod dockbar; // the macOS dock: the app buttons, floating at the bottom
mod glass; // a bar frame composed with its own alpha: see-through background, opaque icons
mod blur; // the frosted glass under a bar, so the plate reads as blurred and not merely see-through
mod shadow; // the shade a floating bar casts on what is under it, on a pane of its own: see-through to the mouse
mod menubar; // the macOS menu bar: File / Edit / View / Go / Window / Help right of Start
mod appmenu; // a maximized window's title bar and menus, taken over by the bar above it
mod notif; // notifications under the calendar
mod lunar; // 农历 and the festivals: the second line of the calendar's days, in Chinese
mod thumbs;
mod wmi;
mod btbat; // the battery levels of the connected Bluetooth devices, as the system's own settings read them
mod update; // the periodic look for a newer release, and its prompt
use {tray::*, status::*, run::*, shot::*, lang::*, settings::*};
use windows::{
    Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender},
        System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::*,
    Globalization::{GetDateFormatW, GetLocaleInfoW, GetTimeFormatW},
    Graphics::{
        Dwm::DwmGetWindowAttribute,
        Gdi::*,
        GdiPlus::{
            FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipFillPath, GdipSetPixelOffsetMode,
            GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpSolidFill, PixelOffsetModeHalf, SmoothingModeAntiAlias,
            GdipCreatePen1, GdipDeletePen, GdipDrawArc, GdipDrawLine, GdipFillEllipse, GdipSetPenEndCap, GdipSetPenStartCap, GpPen, LineCapRound, UnitPixel,
        },
    },
    NetworkManagement::WiFi::*,
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GetLocalTime, GetTickCount64},
        Threading::{CreateMutexW, OpenProcess, QueryFullProcessImageNameW, TerminateProcess},
    },
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

/// A window has just grown onto the screen: the bar posts itself this to take its title bar and menus over at once, in the
/// same pass, instead of a tick later.
const TAKE_NOW: u32 = WM_APP + 41;

/// A corner radius in logical px, 0 in the square styles.
fn rr(v: i32) -> i32 {
    if style().square() { 0 } else { sc(v) }
}
/// The corner size a highlight or a group pill is drawn with, in the units `RoundRect` wants (the width and height of the corner
/// ellipse, i.e. twice the radius): the box's short side in the macOS shape, which rounds it into a lozenge the way the Mac's own
/// bar draws a hovered title or icon, and the small tile everywhere else.
pub(crate) fn lozenge(r: RECT) -> i32 {
    if style().mac_like() { (r.bottom - r.top).min(r.right - r.left).max(2) } else { sc(8) }
}
/// How far the bar's contents keep from its two ends. The macOS bar ends in a semicircle, so a cell at the plain 6 px would have
/// its outermost corner cut by the curve: 12 px keeps every icon, title and the clock's date clear of it.
fn end_pad() -> i32 {
    if style().mac_like() { sc(12) } else { sc(6) }
}
/// The air the macOS bar keeps off the screen's left and right edge. With its ends rounded it reads as a lozenge floating a
/// couple of pixels in from the sides instead of a strip glued to them. Its top is flush with the screen's own top edge (`top =
/// 0`) — the 2 px of air it once kept up there left a sliver of wallpaper above the plate, which read as a gap — and its bottom
/// edge stays on the last row of the strip it reserves, so a maximized window below is untouched. The dock has its own air
/// (`dock_gap`), and a side bar has none.
fn bar_air() -> i32 {
    if style().mac_like() && !vert() && !dock() { sc(2) } else { 0 }
}
/// The bar sits at the top of the screen (by position setting or tiling theme).
fn at_top() -> bool {
    !vert() && (i18n::style::side() == i18n::style::Side::Top || style() == Style::Tiling)
}
/// The bar stands on the left or right edge of the screen (its "width" is bar_h(), it spans the screen height).
fn vert() -> bool {
    matches!(i18n::style::side(), i18n::style::Side::Left | i18n::style::Side::Right)
}
/// The floating dock (a pill in the middle of the bottom edge).
fn dock() -> bool {
    style() == Style::Dock && i18n::style::side() == i18n::style::Side::Bottom
}
/// Screen x of a side bar's current left edge, slid away by the show/hide animation.
unsafe fn bar_x() -> i32 {
    if i18n::style::side() == i18n::style::Side::Left { -bar_off() } else { GetSystemMetrics(SM_CXSCREEN) - bar_h() + bar_off() }
}
/// Top-left of the bar window now.
unsafe fn bar_pos() -> (i32, i32) {
    if vert() { (bar_x(), 0) } else { (bar_x_w().0, bar_y()) }
}
/// Screen x of a popup of width `w` next to a side bar.
unsafe fn side_x(w: i32) -> i32 {
    if i18n::style::side() == i18n::style::Side::Left { bar_h() + sc(8) } else { GetSystemMetrics(SM_CXSCREEN) - bar_h() - sc(8) - w }
}
/// Length of the bar's long axis: the screen height for a side bar, the width otherwise.
unsafe fn axis_len() -> i32 {
    GetSystemMetrics(if vert() { SM_CYSCREEN } else { SM_CXSCREEN })
}
/// Gap under the floating dock.
fn dock_gap() -> i32 {
    if dock() { sc(8) } else { 0 }
}
/// Screen x and width of the bar: the whole screen, the dock in the middle, or the macOS pill at the golden ratio.
unsafe fn bar_x_w() -> (i32, i32) {
    let cx = GetSystemMetrics(SM_CXSCREEN);
    if dock() {
        let w = (cx * 3 / 5).max(sc(720)).min(cx);
        ((cx - w) / 2, w)
    } else if style().mac_like() && !vert() {
        bar_w(cx)
    } else {
        let a = bar_air();
        (a, cx - 2 * a)
    }
}
/// How much of the screen's width the macOS bar takes: 0.618 — the golden ratio, the proportion the shape reads best in — and
/// where it starts: centred, so the strip floats free of both ends instead of running edge to edge. The 2 px of air on either
/// side stay as a floor for very narrow screens, and the bar never gets so narrow that its own groups collide.
fn mac_w(cx: i32) -> (i32, i32) {
    let w = ((cx as f32) * MAC_W).round() as i32;
    let w = w.min(cx - 2 * sc(2)).max(sc(360));
    ((cx - w) / 2, w)
}
/// The macOS bar's real width: the golden ratio is where it starts, and it grows — evenly, both ends away from the centre — as
/// the row fills up (more pins, more windows, wider menu titles, more tray icons), never past the screen itself. So a machine
/// with three windows open keeps the small pill, and one with twenty gets the long strip instead of buttons squeezed to nothing.
fn bar_w(cx: i32) -> (i32, i32) {
    let (_, floor) = mac_w(cx);
    let cap = (cx - 2 * sc(2)).max(sc(360));
    let w = want_w(sc(36)).clamp(floor, cap);
    ((cx - w) / 2, w)
}
/// What the bar's own row needs to stand in with a button `bw` wide: the right-hand block (clock, power, the system group, the
/// widgets, the tray icons) plus the left one (menu titles, Search, Task View, Start and the buttons), with the air the layout
/// keeps at both ends. Read from the same constants `layout` uses, so the two cannot drift apart.
fn want_w(bw: i32) -> i32 {
    want_w_of(bw, bt_shown())
}
/// The same, for a row that gives `n` cells to the Bluetooth devices: the fold counts as one cell, and asking this with every
/// device counted is how the fold itself is decided (see `bt_folded`).
fn want_w_of(bw: i32, bt: i32) -> i32 {
    let gap = sc(4);
    let n = (if dockbar::wanted() { 1 } else { BTNS.with_borrow(|b| b.len()) as i32 }) + LEAD;
    let menu = if menubar::wanted() && !appmenu::anchored() { menubar::width() } else { 0 };
    let row = end_pad() + menu + n * (bw + gap) - gap;
    let base = right_w_of(bt) + sc(8) + row;
    let head = head_need();
    if head > 0 {
        // A handed-over window puts its title and its own three buttons in the middle of the bar. The bar's buttons keep to
        // the room left of that block (see `layout`), so the strip grows until both stand side by side instead of one on top
        // of the other — which is what keeps the window's buttons and its title from ever being covered. The row is measured
        // with the widest slot a macOS bar gives its buttons, so the room the model leaves is never less than the room the
        // layout then takes.
        let widest = sc(44 + BAR_D[bar_class()]);
        let row = end_pad() + menu + n * (widest + gap) - gap;
        base.max(2 * (row + head + sc(8))).max(row + head + sc(16) + right_w_of(bt))
    } else {
        base
    }
}
/// How far the block of a handed-over window reaches left from the middle of the bar, 0 when no window has handed its title
/// bar over.
fn head_need() -> i32 {
    if menubar::wanted() && !vert() { appmenu::head_need() } else { 0 }
}
/// How many of the bar's buttons it can actually show. At its widest — the screen, less the two pixels of air — the row holds
/// this many buttons of the smallest size it ever uses; everything past them is handed to one "more" chip that lists them.
/// Start always keeps its place, a short row never grows a chip, and at least two buttons have to be hidden for one to pay.
fn shown_n() -> i32 {
    let n = BTNS.with_borrow(|b| b.len()) as i32;
    if dockbar::wanted() || vert() || n <= 1 {
        return n; // the dock carries the apps, and a side bar is as tall as the screen: nothing to fold there
    }
    let cap = (unsafe { GetSystemMetrics(SM_CXSCREEN) } - 2 * sc(2)).max(sc(360));
    let menu = if menubar::wanted() && !appmenu::anchored() { menubar::width() } else { 0 };
    // a handed-over window takes the middle of the bar: the buttons only have the room left of it, whatever the bar's width
    let head = head_need();
    let avail = if head > 0 {
        (cap / 2 - head - appmenu::head_lead() - sc(8) - end_pad() - menu).max(0)
    } else {
        (cap - right_w() - sc(8) - end_pad() - menu).max(0)
    };
    let room = ((avail + sc(4)) / (sc(16) + sc(4)) - LEAD).max(1); // the buttons that fit beside Search and Task View
    if n <= room {
        return n;
    }
    let keep = (room - 1).max(1); // one of those places goes to the chip
    if n - keep >= 2 { keep } else { n }
}
/// Screen x of the "more" chip, when the row has one: the place right after the last button it shows.
fn more_x(l: &Layout) -> Option<i32> {
    let shown = shown_n();
    if dockbar::wanted() || shown >= BTNS.with_borrow(|b| b.len()) as i32 {
        return None;
    }
    Some(l.btn_pos(shown.max(1) - 1) + l.bw + l.gap)
}
/// Screen y of the bar's current top edge, slid away by the show/hide animation.
unsafe fn bar_y() -> i32 {
    if at_top() { -bar_off() } else { bar_top() + bar_off() } // flush with the top edge, no air above it
}
/// Screen y of a popup of height `h` next to the bar: above it, or below it when the bar is at the top.
unsafe fn pop_y(h: i32) -> i32 {
    if vert() { GetSystemMetrics(SM_CYSCREEN) - sc(8) - h } else if at_top() { bar_h() + sc(8) } else { bar_top() - sc(8) - h }
}
const GOOD: u32 = rustshell_common::style::GOOD;
const BAD: u32 = rustshell_common::style::BAD;
const WARN: u32 = rustshell_common::style::WARN;
const CALLBACK: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3; // not exported under the enabled features
const NO_WINDOW: u32 = 0x0800_0000;
const BAR_H: i32 = 40;
/// The macOS bar's share of the screen's width: the golden ratio (see `mac_w`).
const MAC_W: f32 = 0.618;
// hit-test results. Buttons (Start, pins, windows) are >= 0 in left-to-right order; tray apps are TAPP + index.
const NONE: i32 = -1;
const SEARCH: i32 = -10;
const TASKVIEW: i32 = -14; // Task View button (virtual desktops), right of search (#83)
const LEAD: i32 = 2; // slots before Start: search, Task View
const CLOCK: i32 = -4;
const LANG: i32 = -6;
const WIFI_I: i32 = -7;
const VOL_I: i32 = -8;
const BAT_I: i32 = -9;
const TAPP: i32 = -1000;
const SHOWDESK: i32 = -13; // the thin strip right of the clock: show desktop (#87)
const EDGE: i32 = 6; // the bar's margin at its left end, before scaling: where Start (or the group) begins now that the gear is gone
const POW_R: i32 = -15; // Restart button next to the clock (#173)
const POW_S: i32 = -16; // Shut down button
const MORE: i32 = -17; // the chip that holds the buttons the row is too narrow for
const BT_I: i32 = -20; // the first Bluetooth device cell; the n-th device is BT_I - n
/// Whether a hover key is one of the Bluetooth device cells (each device gets its own, so a tooltip can name it).
fn is_bt(h: i32) -> bool {
    (BT_I - 9..=BT_I).contains(&h)
}
/// The glyph of a device: a mouse, a keyboard and a headset look different on the bar, so the cell needs no name to be read.
fn bt_glyph(k: btbat::Kind) -> &'static str {
    match k {
        btbat::Kind::Mouse => "\u{E962}",
        btbat::Kind::Keyboard => "\u{E765}",
        btbat::Kind::Audio => "\u{E7F6}",
        btbat::Kind::Other => "\u{E702}",
    }
}
/// The colour of a level: green while the device is comfortable, amber once it is on its way down, red when it is nearly
/// empty. Each one is pulled a little towards the bar's own background: a signal colour at 9 px glows, and the amber would
/// otherwise read as white in daylight.
fn bt_col(pct: i32) -> u32 {
    match pct {
        p if p < 15 => mix(BAD, pal().bg, 0.10),
        p if p < 30 => mix(WARN, pal().bg, 0.24),
        _ => mix(GOOD, pal().bg, 0.18),
    }
}
/// The bar's own hairline, the one that already stands between the app buttons and the tray: one pixel of `pal().line`,
/// eighteen units long, centred on `mid`. A separator that is used four times should look the same each time, and this is
/// the bar's existing mark for "two groups meet here".
unsafe fn hair_v(dc: HDC, x: i32, mid: i32) {
    fill(dc, RECT { left: x, top: mid - sc(9), right: x + 1, bottom: mid + sc(9) }, pal().line, 0);
}
/// The same mark across, for the side bar.
unsafe fn hair_h(dc: HDC, y: i32, mid: i32) {
    fill(dc, RECT { left: mid - sc(9), top: y, right: mid + sc(9), bottom: y + 1 }, pal().line, 0);
}
// The right group: the language label, then one pill with the wifi, the volume and (on a laptop) the battery with its
// percentage. layout() adds these up and paint() draws them at the same offsets, so the group is as wide as it draws.
const SYS_LANG: i32 = 42; // the language label's slot
const SYS_WIFI: i32 = 32; // the wifi icon's slot
const SYS_VOL: i32 = 22; // the volume glyph
const SYS_BAT_W: i32 = 22; // the battery itself
const SYS_BAT_PCT: i32 = 40; // the percentage next to it
const SYS_BAT: i32 = SYS_BAT_W + 8 + SYS_BAT_PCT; // 70: the battery and the percentage
const SYS_BT_W: i32 = 18; // a Bluetooth device's glyph slot (mouse, keyboard, headset: the glyph says which)
const SYS_BT_PCT: i32 = 30; // the percentage next to it: "100%" has to fit, not "10…"
const SYS_BT: i32 = SYS_BT_W + 4 + SYS_BT_PCT; // 52: one cell per paired device that reports a level
const SYS_BT_SEP: i32 = 9; // the hairline between two device cells, 4 air on each side: without it two devices read as one long run
const SYS_END: i32 = 2; // air after the last icon, inside the pill
const CLOCK_PAD: i32 = 8; // air on each side of the clock block
const CLOCK_GAP: i32 = 7; // air between the time and the date, now that the two stand in one row
const CLOCK_MIN: i32 = 72; // a short date ("1/1/2026") must not make the block hug its edges
const CLOCK_MARK_PX: i32 = 11; // the 上午/下午 marker's own size, one step down from the digits and in the regular weight
const SYS_GRP: i32 = -11; // hover key of the one pill around wifi + volume + battery (they open the same panel)
const WIN_START: u32 = WM_APP + 10; // posted by the keyboard hook: Win key pressed alone
const ALT_TAB: u32 = WM_APP + 11; // posted by the keyboard hook: Alt+Tab (wp 1 = Shift held: backwards)
const ALT_UP: u32 = WM_APP + 12; // posted by the keyboard hook: Alt released while switching (wp 1 = Esc: cancel)
static SWITCHING: AtomicBool = AtomicBool::new(false); // Alt+Tab switcher open (the hook thread reads it)
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static DESK_HIDE: AtomicBool = AtomicBool::new(false); // the desktop in front and the pointer away from the bar for 2 s
static MAX_HIDE: AtomicBool = AtomicBool::new(false); // the macOS look: a maximized window fills the screen, the bar is away over it
static WIN_ALONE: AtomicBool = AtomicBool::new(false);
static BAR: AtomicIsize = AtomicIsize::new(0); // the bar window, for the hook thread
static BAR_WANT: AtomicIsize = AtomicIsize::new(0); // what the row needed at the last place(): another number means another width
const WIN_NUM: u32 = WM_APP + 15; // posted by the keyboard hook: Win+1..9 (wp 0..8) = the n-th button of the bar
const WIN_X: u32 = WM_APP + 17; // posted by the keyboard hook: Win+X = our power-user menu (start_menu)
const NEXT_LANG: u32 = WM_APP + 16; // posted by the keyboard hook: Win+Space with no explorer (wp 1 = Shift held: previous layout)
const TILE_WINDOWS: u32 = WM_APP + 19; // posted by the keyboard hook: Ctrl+Alt+T
const VOLKEY: u32 = WM_APP + 14; // posted by the keyboard hook: a volume key (wp 0 up, 1 down, 2 mute)
const WIN_V: u32 = WM_APP + 18; // posted by the keyboard hook: Win+V with no explorer (our clipboard history, #171)
const SNIP: u32 = WM_APP + 13; // posted by the keyboard hook: PrtSc / Win+Shift+S with no explorer to handle them
static EXPLORER_UP: AtomicBool = AtomicBool::new(true); // explorer's taskbar exists (it handles PrtSc itself then); refreshed by the bar

struct Pin {
    lnk: Vec<u16>,
    target: String, // lower-case exe path, "" if unknown
    args: String,   // what the shortcut passes to it (browser profile), "" if none
    aumid: String,  // lower-case AppUserModelID the shortcut carries (a browser profile's own, #132), "" if none
    icon: HICON,
}
struct Btn {
    pin: Option<usize>,
    wins: Vec<HWND>,
    icon: HICON, // the window's icon for unpinned buttons, looked up on refresh, not every animation frame
}

/// One notification-area icon, as an app registered it through Shell_NotifyIcon (we own the "Shell_TrayWnd" they talk to).
struct TIcon {
    hwnd: HWND, // the app's callback window
    uid: u32,
    guid: [u8; 16], // zero unless the app identifies the icon by GUID
    icon: HICON,    // our own copy
    cb: u32,        // uCallbackMessage
    ver: u32,       // NIM_SETVERSION value; >= 4 means the NOTIFYICON_VERSION_4 message format
    hidden: bool,
    tip: String,
    key: String, // owner exe file name, lower-case: what the "keep on the bar" choice is stored under
}
const WM_COPYDATA: u32 = 0x4A;
#[repr(C)]
struct Cds {
    dw: usize,
    cb: u32,
    p: *const u8,
}
static USAGE: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None); // launches per shortcut name, lower-case

fn appdata_file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(name)
}
fn uses(name: &str) -> u32 {
    USAGE
        .lock()
        .unwrap()
        .get_or_insert_with(|| std::fs::read_to_string(appdata_file("topbar-usage.txt")).unwrap_or_default().lines().filter_map(|l| l.rsplit_once('\t')).filter_map(|(k, n)| Some((k.to_string(), n.parse().ok()?))).collect())
        .get(name)
        .copied()
        .unwrap_or(0)
}
/// Counts one launch of the shortcut at `path` (by file name, so the same app pinned and in Start counts together).
fn bump(path: &str) {
    bump_name(&std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy());
}
/// Counts one launch of the app called `name` (Start search ranks by it).
fn bump_name(name: &str) {
    let name = name.to_lowercase();
    uses(&name); // loads the file first
    let mut g = USAGE.lock().unwrap();
    let m = g.as_mut().unwrap();
    *m.entry(name).or_insert(0) += 1;
    let _ = std::fs::write(appdata_file("topbar-usage.txt"), m.iter().map(|(k, n)| format!("{k}\t{n}\n")).collect::<String>());
}
fn lnk_uses(lnk: &std::path::Path) -> u32 {
    uses(&lnk.file_stem().unwrap_or_default().to_string_lossy().to_lowercase())
}

thread_local! {
    static HOST: Cell<HWND> = const { Cell::new(null_mut()) };
    static SKIP: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) }; // windows their app took off the taskbar (ITaskbarList::DeleteTab)
    static TIPWND: Cell<HWND> = const { Cell::new(null_mut()) };
    static SWWND: Cell<HWND> = const { Cell::new(null_mut()) }; // the Alt+Tab switcher
    static SW: RefCell<(Vec<HWND>, usize)> = const { RefCell::new((Vec::new(), 0)) }; // its windows (z-order) and selection
    static TIP: RefCell<String> = const { RefCell::new(String::new()) };
    static TIP_DUE: Cell<u64> = const { Cell::new(0) }; // when the tip on screen has had its time (ms clock)
    static TIP_DOCK: Cell<bool> = const { Cell::new(false) }; // the tip on screen is a dock label, not a bar tip
    static PINS: RefCell<Vec<Pin>> = const { RefCell::new(Vec::new()) };
    static BTNS: RefCell<Vec<Btn>> = const { RefCell::new(Vec::new()) }; // [0] is always Start (pin None, no wins)
    static BUTTON_ORDER: RefCell<Vec<DragButton>> = const { RefCell::new(Vec::new()) };
    static TAPPS: RefCell<Vec<TIcon>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<Vec<String>>> = const { RefCell::new(None) }; // tray icons kept on the bar (by exe); None = none: every tray icon lives in the chevron flyout
    static TRAYFLY: Cell<HWND> = const { Cell::new(null_mut()) };
    static TF_ANIM: Cell<(u64, i32, i32)> = const { Cell::new((0, 0, 0)) }; // tray flyout: when it opened, its final x, y
    static FHOT: Cell<i32> = const { Cell::new(-1) };
    static HOT: Cell<i32> = const { Cell::new(NONE) };
    static ORDER: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) }; // unpinned windows in the order their buttons were added
    static HV: RefCell<HashMap<i32, (f32, u64)>> = RefCell::new(HashMap::new()); // hover fade per element: (0..1, last update ms)
    static BUSY: Cell<bool> = const { Cell::new(false) }; // a fade is still running: the painter asks for another frame
    static BAR_P: Cell<f32> = const { Cell::new(0.0) }; // bar slide: 0 = off screen, 1 = in place
    static BAR_T: Cell<u64> = const { Cell::new(0) };
    static DESK_T: Cell<u64> = const { Cell::new(0) }; // last moment the bar had a reason to stay on the desktop
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static FS_WND: Cell<isize> = const { Cell::new(0) }; // the window last seen fullscreen (fullscreen_now)
    static FS_OFF: Cell<u64> = const { Cell::new(0) }; // when a fullscreen window was last missing, ms (0 = it is there)
    static OLD_STATE: Cell<usize> = const { Cell::new(ABS_ALWAYSONTOP as usize) };
    static BAT: Cell<(i32, bool)> = const { Cell::new((-1, false)) }; // (percent or -1 = no battery, on AC)
    static VOL: Cell<(i32, bool)> = const { Cell::new((-1, false)) }; // (percent or -1 = unknown, muted)
    static WIFI: Cell<i32> = const { Cell::new(-1) }; // signal quality 0..100, -1 = not on wifi
    static INET: Cell<bool> = const { Cell::new(true) }; // Windows sees a way to the internet (any adapter)
    static TICK: Cell<u32> = const { Cell::new(0) };
    static EP: RefCell<Option<IAudioEndpointVolume>> = const { RefCell::new(None) };
    static TB_MSG: Cell<u32> = const { Cell::new(0) }; // "TaskbarCreated"
    static SH_MSG: Cell<u32> = const { Cell::new(0) }; // "SHELLHOOK": window events for the shell (we are the shell hook window without explorer)
    static EXP_TRAY: Cell<HWND> = const { Cell::new(null_mut()) }; // explorer's taskbar we registered with
    static FLASH: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) }; // windows asking for attention (FlashWindowEx) until activated (#129)
    static TRAY: RefCell<HashMap<String, TrayWatch>> = RefCell::new(HashMap::new()); // what each app's tray icon is doing
    static TAP: Cell<(u32, i32, i32)> = const { Cell::new((0, 0, 0)) }; // last left press on an empty spot of the bar: ms, x, y
    static APP_FG: Cell<HWND> = const { Cell::new(null_mut()) }; // last foreground window that is not ours: the language button acts on it
    static LANG_TRY: Cell<(u32, usize, usize)> = const { Cell::new((0, 0, 0)) }; // (thread, layout before, layout asked for) of the last switch, checked by timer 7
    static BAR_WORK: Cell<(i32, i32, i32, i32)> = const { Cell::new((-1, -1, -1, -1)) }; // last work area reserved by place()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn sc(v: i32) -> i32 {
    (v as f32 * SCALE.get()) as i32
}
/// Taskbar symbols use the chosen size; slots and hit targets stay unchanged.
fn icon_sc(v: i32) -> i32 {
    sc((v as f32 * i18n::style::icon_size() as f32 / 100.0).round() as i32).max(1)
}
/// The chosen thickness class: 0 small, 1 normal, 2 large.
fn bar_class() -> usize {
    i18n::style::bar_size() as usize % 3
}
/// What the class adds to the bar's thickness and to the icons' base size. The steps have to be seen: ±6..8 px of bar
/// with the same icons read as "the setting does nothing".
const BAR_D: [i32; 3] = [-6, 0, 16];
const ICON_D: [i32; 3] = [-4, 0, 6];
fn bar_h() -> i32 {
    let d = BAR_D[bar_class()]; // small / normal / large
    if vert() {
        sc(60 + d)
    } else if style().mac_like() && !dock() {
        // the macOS bar is a thin strip, not a shelf: its clock stands its time and its date in one row, so the band only has
        // to hold one line of text (28 px at 100 %) and the ends keep a third of it as their radius. On the bottom edge the
        // same strip carries the app icons, where it read cramped, so it takes a few pixels more there; the menu strip on top
        // keeps its one row of text.
        sc(BAR_H + d - if at_top() { 12 } else { 6 }).max(sc(24))
    } else {
        sc(BAR_H + d)
    }
}
/// How far the bar's app icons stand above the row's middle. The thin macOS menu strip holds them that 2 px up, which is what
/// keeps the running dot below them inside a 28 px band; a strip tall enough for both — the same style on the bottom edge,
/// where it carries the icons instead of a menu — centres them outright.
fn icon_lift() -> i32 {
    if style().mac_like() && !at_top() && !vert() && !dock() { 0 } else { sc(2) }
}
thread_local! {
    static MAG_BAR: Cell<HWND> = const { Cell::new(null_mut()) }; // the magnified copy of the hovered app icon, above the bar
    static MAG_BAR_CELL: Cell<i32> = const { Cell::new(-1) }; // which button that copy shows; -1 none
}

/// The window the magnified icon is drawn on — the macOS dock's own trick: a layered popup over the bar, because the bar is a
/// shaped window, and an icon drawn past its top edge would drag a rectangle of the bar out with it.
unsafe fn mag_bar_win() -> HWND {
    let m = MAG_BAR.get();
    if !m.is_null() {
        return m;
    }
    let hi = GetModuleHandleW(null());
    let class = wide("topbar_bar_mag");
    RegisterClassW(&WNDCLASSW { style: 0, lpfnWndProc: Some(DefWindowProcW), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() });
    let m = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        class.as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    MAG_BAR.set(m);
    m
}

/// Takes the magnified copy off the screen.
unsafe fn mag_bar_hide() {
    MAG_BAR_CELL.set(-1);
    let m = MAG_BAR.get();
    if !m.is_null() && IsWindowVisible(m) != 0 {
        ShowWindow(m, SW_HIDE);
        // the bar left that slot's own icon out while the copy stood over it: ask for a paint so it comes back
        let h = HOST.get();
        if !h.is_null() {
            InvalidateRect(h, null(), 0);
        }
    }
}

/// The hovered app icon lifted to twice its resting size, as the macOS dock does it: on a layered window of its own, its bottom
/// stayed on the row's baseline, so it grows upward out of the bar while the bar keeps the height it has. `th` is the eased
/// hover value, so the grow glides with the same curve as the rest of the bar. The picture is the largest frame the app has
/// (256 px where it ships one), never the small frame the row paints: an upscaled small frame is mush at twice the size.
unsafe fn mag_bar_show(hwnd: HWND, b: &Btn, hot: i32, th: f32, cx: i32, baseline: i32) {
    if th <= 0.02 {
        mag_bar_hide();
        return;
    }
    let base = icon_px();
    let px = base + (base as f32 * th) as i32; // one size at rest, twice that at full hover
    let ic = match b.pin {
        Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| pin_big_icon(&p.lnk, &p.target))),
        None => big_icon(&exe_of_maybe(b)),
    };
    let m = mag_bar_win();
    if m.is_null() || ic.is_null() {
        mag_bar_hide();
        return;
    }
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let (x, y) = (wr.left + cx - px / 2, wr.top + baseline - px);
    if !layered_icon_marked(m, ic, px, x, y, false) {
        mag_bar_hide();
        return;
    }
    MAG_BAR_CELL.set(hot);
    SetWindowPos(m, HWND_TOPMOST, x, y, px, px, SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

/// The exe an unpinned button stands for: the first of its windows, "" when it has none.
unsafe fn exe_of_maybe(b: &Btn) -> String {
    b.wins.first().map_or(String::new(), |&w| exe_of(w))
}
/// The width of the right group: exactly what paint() draws at those offsets. A wider slot was a hole between the
/// volume icon and the clock (and a click on empty space opened the battery panel).
fn sys_w() -> i32 {
    sys_w_of(bt_shown())
}
/// The same, for a group that draws `n` Bluetooth cells: one cell per device that reports a level, a hairline before each of
/// them and one before the machine's battery (the run is bracketed, not glued to the volume — two numbers side by side read
/// as one otherwise).
fn sys_w_of(n: i32) -> i32 {
    let n = n.max(0);
    let has_bat = BAT.get().0 >= 0;
    let bt = if n > 0 { n * (SYS_BT + SYS_BT_SEP) + if has_bat { SYS_BT_SEP } else { 0 } } else { 0 };
    sc(SYS_LANG + SYS_WIFI + SYS_VOL + bt + SYS_END + if has_bat { SYS_BAT } else { 0 })
}
/// The right-hand block of the bar, from the first tray icon to the last pixel: the tray icons, the mods' widgets, the system
/// group, the power buttons and the clock, with the air between them — the same walk leftwards that `layout` makes from the
/// right edge, so a width measured here is the width the row really takes.
fn right_w() -> i32 {
    right_w_of(bt_shown())
}
fn right_w_of(bt: i32) -> i32 {
    let gap = sc(4);
    let power = sc(32) * power_keys().len() as i32;
    end_pad() + clock_w() + gap + power + gap + sys_w_of(bt) + widgets::width() + sc(24) * tray_count() as i32
}

thread_local! { static BT_FOLD: Cell<bool> = const { Cell::new(false) }; }

/// How many cells the bar gives the Bluetooth devices: one per device that reports a level, or one for all of them once the
/// strip has grown to the whole screen and a cell per device would push the row past it (see `bt_folded`).
fn bt_shown() -> i32 {
    if cfg!(test) {
        return btbat::count().max(0); // a test asks for the width the cells take, whatever the screen it runs on
    }
    if bt_folded() { 1 } else { btbat::count().max(0) }
}
/// Whether the devices are folded into one cell: the bar has grown to the whole screen and the run of a cell per device no
/// longer fits beside the clock. The question is asked with every device counted, so the answer never depends on what the
/// fold itself just took away — otherwise the strip would grow, fold, shrink and unfold again on every frame. Letting go only
/// once the room is back for all of them keeps the two states well apart.
fn bt_folded() -> bool {
    let n = btbat::count().max(0);
    if n < 2 || vert() {
        BT_FOLD.set(false);
        return false;
    }
    let cap = (unsafe { GetSystemMetrics(SM_CXSCREEN) } - 2 * sc(2)).max(sc(360));
    let raw = want_w_of(sc(36), n);
    let gain = sc((SYS_BT + SYS_BT_SEP) * (n - 1));
    let was = BT_FOLD.get();
    let yes = if was { raw > cap - gain } else { raw > cap };
    if yes != was {
        BT_FOLD.set(yes);
    }
    yes
}
/// Width and height of `s` in the font `f` of `dc`.
unsafe fn text_size(dc: HDC, f: HFONT, s: &str) -> (i32, i32) {
    SelectObject(dc, f);
    let w = wide(s);
    let mut sz: SIZE = zeroed();
    GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut sz);
    (sz.cx, sz.cy)
}
/// The clock cell: the time and the date in the bar's own fonts (the ones it paints them with) plus the air between and around
/// them. They stand in one row, so the cell is as wide as both together — that is what lets the bar be a thin strip.
fn clock_w() -> i32 {
    unsafe {
        let [_, f_small, _, f_bold, f_mark] = bar_fonts();
        let dc = CreateCompatibleDC(null_mut());
        let (tm, dt) = clock_texts();
        let tw: i32 = clock_pieces(&tm).iter().map(|(s, mark)| text_size(dc, if *mark { f_mark } else { f_bold }, s).0).sum();
        let w = clock_cell_w(tw, text_size(dc, f_small, &dt).0);
        DeleteDC(dc);
        w
    }
}
/// The time cut into the pieces the bar paints: the digits in the time's own face, and the locale's morning/afternoon marker
/// in a face a size down (`true`), because at the time's size a CJK marker's ink stands taller than the digits beside it and
/// the pair then read as two sizes. A 24-hour locale has one piece and nothing changes for it.
pub(crate) fn clock_pieces(tm: &str) -> Vec<(String, bool)> {
    let markers = unsafe { day_markers_of(0x0400) }; // LOCALE_USER_DEFAULT
    let range = markers.iter().filter(|m| !m.is_empty() && m.chars().any(|c| c as u32 >= 0x2E80)).find_map(|m| {
        if tm.starts_with(m.as_str()) {
            Some((0, m.len())) // `下午11:36`
        } else if tm.ends_with(m.as_str()) {
            Some((tm.len() - m.len(), tm.len())) // `11:36 PM`
        } else {
            None
        }
    });
    match range {
        Some((a, b)) => {
            let mut out = Vec::new();
            if a > 0 {
                out.push((tm[..a].to_string(), false));
            }
            out.push((tm[a..b].to_string(), true));
            if b < tm.len() {
                out.push((tm[b..].to_string(), false));
            }
            out
        }
        None => vec![(tm.to_string(), false)],
    }
}
/// The locale's two day markers (LOCALE_S1159 / LOCALE_S2359: `上午`/`下午`, `AM`/`PM`), the strings its short time is glued
/// from.
unsafe fn day_markers_of(locale: u32) -> [String; 2] {
    let mut out = [String::new(), String::new()];
    for (i, kind) in [0x28u32, 0x29].into_iter().enumerate() {
        let mut buf = [0u16; 16];
        let n = GetLocaleInfoW(locale, kind, buf.as_mut_ptr(), buf.len() as i32);
        if n > 1 {
            out[i] = String::from_utf16_lossy(&buf[..n as usize - 1]);
        }
    }
    out
}
/// The cell of the clock: the time, the air between, the date, and the same air on both outsides.
fn clock_cell_w(tw: i32, dw: i32) -> i32 {
    (tw + sc(CLOCK_GAP) + dw + 2 * sc(CLOCK_PAD)).max(sc(CLOCK_MIN))
}
/// Screen y of the bar's top edge when it is in place (bottom of the primary monitor, or its top in the tiling style).
unsafe fn bar_top() -> i32 {
    if at_top() { 0 } else { GetSystemMetrics(SM_CYSCREEN) - bar_h() - dock_gap() }
}

// ---------- taskbar / appbar ----------

const FCELL: i32 = 38;

/// (columns, window width, window height) for the current number of icons.
fn fly_size() -> (usize, i32, i32) {
    let n = over_idx().len().max(1);
    let cols = n.min(6);
    (cols, sc(FCELL) * cols as i32 + sc(16), sc(FCELL) * n.div_ceil(cols) as i32 + sc(16) + sc(26))
}

unsafe fn fly_toggle() {
    let w = TRAYFLY.get();
    if IsWindowVisible(w) != 0 {
        ShowWindow(w, SW_HIDE);
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0); // the bar's chevron turns with it
        return;
    }
    let (_, fw, fh) = fly_size();
    FHOT.set(-1);
    let scr = GetSystemMetrics(SM_CXSCREEN);
    let (bx, bw) = bar_x_w();
    let cx = bx + layout(if vert() { axis_len() } else { bw }).apps.0 + sc(12); // above the chevron
    SetWindowRgn(w, CreateRoundRectRgn(0, 0, fw + 1, fh + 1, rr(12), rr(12)), 1);
    let (x, y) = if vert() { (side_x(fw), (cx - fh / 2).min(GetSystemMetrics(SM_CYSCREEN) - fh - sc(8)).max(sc(8))) } else { ((cx - fw / 2).min(scr - fw - sc(8)).max(sc(8)), pop_y(fh)) };
    TF_ANIM.set((now_ms(), x, y));
    SetLayeredWindowAttributes(w, 0, 0, LWA_ALPHA); // tf_step fades it in
    SetWindowPos(w, HWND_TOPMOST, x, y + tf_slide(0.0), fw, fh, SWP_SHOWWINDOW);
    InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0); // the bar's chevron turns with it
    SetTimer(w, 1, 15, None);
    SetForegroundWindow(w); // so that WM_ACTIVATE tells us when the user clicks elsewhere
}

/// How far the tray flyout still is from its place at opening progress `e` (0..1): it rises toward the bar's far side.
unsafe fn tf_slide(e: f32) -> i32 {
    let d = ((1.0 - e) * sc(14) as f32) as i32;
    if at_top() { -d } else { d }
}

/// Opening progress 0..1 of the tray flyout, eased, and of its icon `n` (each one starts 25 ms after the previous).
unsafe fn tf_progress(n: i32) -> f32 {
    let age = now_ms().saturating_sub(TF_ANIM.get().0) as f32;
    ease(((age - 25.0 * n as f32) / 200.0).clamp(0.0, 1.0))
}

unsafe extern "system" fn fly_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cell_at = |lp: LPARAM| -> i32 {
        let (x, y) = ((lp & 0xffff) as i16 as i32 - sc(8), ((lp >> 16) & 0xffff) as i16 as i32 - sc(8));
        let (cols, _, _) = fly_size();
        let n = over_idx().len() as i32;
        if x < 0 || y < 0 || x >= sc(FCELL) * cols as i32 {
            return -1;
        }
        let i = (y / sc(FCELL)) * cols as i32 + x / sc(FCELL);
        if i < n { i } else { -1 }
    };
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let wdc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = zeroed();
            GetClientRect(hwnd, &mut r);
            // drawn off screen first: painting every animation frame straight to the window flickered (#199)
            let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, r.right, r.bottom));
            let screen_bmp = SelectObject(dc, bmp);
            fill(dc, r, pal().line, sc(12));
            fill(dc, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 }, pal().bg, sc(12));
            let (cols, _, _) = fly_size();
            let f = tip_font();
            let of = SelectObject(dc, f);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, pal().dim);
            let mut tip = String::new();
            let over = over_idx();
            TAPPS.with_borrow(|t| {
                for (n, ti) in over.iter().map(|&i| &t[i]).enumerate() {
                    let (x, y) = (sc(8) + (n % cols) as i32 * sc(FCELL), sc(8) + (n / cols) as i32 * sc(FCELL));
                    if FHOT.get() == n as i32 {
                        fill(dc, RECT { left: x, top: y, right: x + sc(FCELL), bottom: y + sc(FCELL) }, pal().hover, sc(6));
                        tip = ti.tip.clone();
                    }
                    if !ti.icon.is_null() {
                        // 16 logical px, the small-icon size apps make theirs for: any other size gets resampled and blurs
                        DrawIconEx(dc, x + sc(19) - sc(16) / 2, y + sc(18) - sc(16) / 2, ti.icon, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
                    }
                }
            });
            if tip.is_empty() {
                tip = if over.is_empty() { t!("Больше значков нет", "No more icons", ja: "これ以上アイコンはありません", pt: "Não há mais ícones", zh: "没有更多图标").into() } else { t!("Средняя кнопка: перенести на панель", "Middle click: move to the bar", ja: "中クリック: バーに移動", pt: "Clique do meio: mover para a barra", zh: "中键单击：移到任务栏").into() };
            }
            let mut tr = RECT { left: sc(10), top: r.bottom - sc(26), right: r.right - sc(10), bottom: r.bottom - sc(4) };
            DrawTextW(dc, wide(&tip).as_ptr(), -1, &mut tr, DT_LEFT | DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER);
            SelectObject(dc, of);
            DeleteObject(f);
            BitBlt(wdc, 0, 0, r.right, r.bottom, dc, 0, 0, SRCCOPY);
            SelectObject(dc, screen_bmp);
            DeleteObject(bmp);
            DeleteDC(dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if FHOT.replace(cell_at(lp)) != cell_at(lp) {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            FHOT.set(-1);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let i = cell_at(lp);
            let ti = over_idx().get(i.max(0) as usize).and_then(|&k| TAPPS.with_borrow(|t| t.get(k).map(|x| (x.hwnd, x.uid, x.cb, x.ver, x.key.clone()))));
            if let (true, Some((hw, uid, cb, ver, key))) = (i >= 0, ti) {
                if key == hotplug::KEY {
                    // the bar's own hot-plug icon: the list opens beside the flyout, which steps aside first
                    let mut r: RECT = zeroed();
                    GetWindowRect(hwnd, &mut r);
                    ShowWindow(hwnd, SW_HIDE);
                    InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
                    hotplug::menu((r.left + r.right) / 2);
                } else if msg == WM_MBUTTONDOWN {
                    toggle_shown(&key);
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    ShowWindow(hwnd, SW_HIDE);
                    InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0); // the bar's chevron turns with it
                    tray_click((hw, uid, cb, ver), msg == WM_LBUTTONDOWN);
                }
            }
            0
        }
        WM_ACTIVATE if wp & 0xffff == 0 => {
            ShowWindow(hwnd, SW_HIDE);
            InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0); // the bar's chevron turns with it
            0
        }
        WM_TIMER => {
            let (_, x, y) = TF_ANIM.get();
            let e = tf_progress(0);
            SetLayeredWindowAttributes(hwnd, 0, (255.0 * e) as u8, LWA_ALPHA);
            SetWindowPos(hwnd, null_mut(), x, y + tf_slide(e), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(hwnd, null(), 0);
            if e >= 1.0 {
                KillTimer(hwnd, 1);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------- tray tooltip: a small popup under the icon after the mouse rests on it ----------

unsafe fn tip_font() -> HFONT {
    CreateFontW(-sc(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
}

unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_PAINT {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    fill(dc, r, pal().line, sc(8));
    fill(dc, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 }, pal().bg, sc(8));
    let f = tip_font();
    let of = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, pal().text);
    let mut tr = RECT { left: sc(8), top: sc(5), right: r.right - sc(8), bottom: r.bottom - sc(5) };
    TIP.with_borrow(|s| DrawTextW(dc, wide(s).as_ptr(), -1, &mut tr, DT_LEFT | DT_NOPREFIX | DT_WORDBREAK));
    SelectObject(dc, of);
    DeleteObject(f);
    EndPaint(hwnd, &ps);
    0
}

/// Tooltip text of a bar element ("" = none).
unsafe fn tip_text(h: i32) -> String {
    match h {
        SEARCH => "Search".into(),
        TASKVIEW => t!("Представление задач", "Task View", ja: "タスク ビュー", pt: "Visão de Tarefas").into(),
        POW_R => t!("Перезагрузка", "Restart", ja: "再起動", pt: "Reiniciar", zh: "重启").into(),
        POW_S => t!("Завершение работы", "Shut down", ja: "シャットダウン", pt: "Desligar", zh: "关机").into(),
        0 => "Start".into(),
        MORE => t!("Ещё окна", "More windows", ja: "その他のウィンドウ", pt: "Mais janelas", zh: "更多窗口").into(),
        TAPP => "Hidden icons".into(),
        appmenu::CLOSE => t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭").into(),
        appmenu::MINI => t!("Свернуть", "Minimize", ja: "しまう", pt: "Minimizar", zh: "最小化").into(),
        appmenu::ZOOM => t!("Развернуть", "Zoom", ja: "拡大/縮小", pt: "Ampliar", zh: "缩放").into(),
        SHOWDESK => t!("Показать рабочий стол", "Show desktop", ja: "デスクトップを表示", pt: "Mostrar a área de trabalho", zh: "显示桌面").into(),
        CLOCK => {
            let mut t: SYSTEMTIME = zeroed();
            GetLocalTime(&mut t);
            let mut b = [0u16; 80];
            let n = GetDateFormatW(0x0400, 2, &t, null(), b.as_mut_ptr(), 80).max(1) as usize - 1; // DATE_LONGDATE
            String::from_utf16_lossy(&b[..n])
        }
        LANG => tf!("Язык ввода: {}", "Input language: {}", ja: "入力言語: {}", pt: "Idioma de entrada: {}", zh: "输入语言：{}", layout_names(layouts().1).0),
        WIFI_I => match net() {
            Link::Wifi(q) => tf!("Wi‑Fi · сигнал {q}%", "Wi‑Fi · signal {q}%", ja: "Wi‑Fi · 信号 {q}%", pt: "Wi‑Fi · sinal {q}%", zh: "Wi‑Fi · 信号 {q}%"),
            Link::NoInternet(_) => t!("Wi‑Fi подключён, но интернета нет", "Wi‑Fi connected, no internet", ja: "Wi‑Fi 接続済み、インターネットなし", pt: "Wi‑Fi conectado, sem internet", zh: "Wi‑Fi 已连接，无 Internet").into(),
            Link::Cable => t!("Интернет по кабелю", "Internet over a cable", ja: "有線のインターネット", pt: "Internet por cabo", zh: "有线网络").into(),
            Link::Offline => t!("Нет подключения к сети", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接").into(),
        },
        VOL_I => vol_tip(),
        // one cell per device: the tooltip names the device under the pointer, its level and what it is. When the bar has no
        // room for a cell per device the one cell speaks for all of them, and says how many more it stands for
        i if is_bt(i) => {
            let t = btbat::tip_of((BT_I - i) as usize);
            let more = btbat::count().max(0) - bt_shown();
            let t = if more > 0 { format!("{t} · +{more}") } else { t };
            tf!("Заряд Bluetooth: {}", "Bluetooth battery: {}", ja: "Bluetooth バッテリー：{}", pt: "Bateria Bluetooth: {}", zh: "蓝牙电量：{}", t)
        }
        BAT_I => match BAT.get() {
            (p, ac) if p >= 0 => format!("Battery {p}%{}", if ac { " · plugged in" } else { "" }),
            _ => String::new(),
        },
        t if t > TAPP && t < TAPP + 100 => bar_idx().get((t - TAPP - 1) as usize).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|i| i.tip.clone()))).unwrap_or_default(),
        i if i >= 1 => {
            let (wins, lnk) = BTNS.with_borrow(|b| b.get(i as usize).map(|b| (b.wins.clone(), b.pin.and_then(|p| PINS.with_borrow(|p2| p2.get(p).map(|x| wstr_of(&x.lnk))))))).unwrap_or_default();
            let title = |w: HWND| {
                let mut b = [0u16; 256];
                let n = GetWindowTextW(w, b.as_mut_ptr(), 256).max(0) as usize;
                String::from_utf16_lossy(&b[..n])
            };
            match (wins.first(), lnk) {
                (Some(&w), _) if wins.len() > 1 => format!("{}  (+{})", title(w), wins.len() - 1),
                (Some(&w), _) => title(w),
                (None, Some(l)) => std::path::Path::new(&l).file_stem().unwrap_or_default().to_string_lossy().into(),
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn vol_tip() -> String {
    match VOL.get() {
        (v, false) if v >= 0 => format!("Volume {v}%"),
        (_, true) => "Muted".into(),
        _ => "Volume".into(),
    }
}

/// The size of the small popup that holds `s`: the text measured in the tip font, plus its padding.
unsafe fn tip_size(s: &str) -> (i32, i32) {
    let tw = TIPWND.get();
    let (dc, f) = (GetDC(tw), tip_font());
    let of = SelectObject(dc, f);
    let mut r = RECT { left: 0, top: 0, right: sc(280), bottom: 0 };
    DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK);
    SelectObject(dc, of);
    DeleteObject(f);
    ReleaseDC(tw, dc);
    (r.right + sc(16), r.bottom + sc(10))
}

/// Shows `s` in a small rounded popup above the bar, centered on screen x `cx`, and takes it down again after `ms`. The
/// deadline instead of a bare `SetTimer` because a timer left over from the previous tip is pumped as soon as this one
/// goes up, and that empty tick used to hide the new tip before it was ever painted.
pub(crate) unsafe fn show_tip_ms(s: String, cx: i32, ms: u32) {
    show_tip(s, cx);
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    TIP_DUE.set(now_ms() + ms as u64);
    SetTimer(bar, 6, ms, None);
}

/// Shows `s` in a small rounded popup above the bar, centered on screen x `cx`.
unsafe fn show_tip(s: String, cx: i32) {
    let tw = TIPWND.get();
    if s.is_empty() || tw.is_null() {
        return;
    }
    let (w, h) = tip_size(&s);
    TIP.set(s);
    TIP_DOCK.set(false);
    SetWindowRgn(tw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(8), rr(8)), 1);
    if vert() {
        let y = (cx - h / 2).min(GetSystemMetrics(SM_CYSCREEN) - h - sc(4)).max(sc(4));
        SetWindowPos(tw, HWND_TOPMOST, side_x(w), y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(tw, null(), 1);
        return;
    }
    let x = (cx - w / 2).min(GetSystemMetrics(SM_CXSCREEN) - w - sc(4)).max(sc(4));
    // a hovered app button lifts its icon to twice its size on a pop-up window of its own (see `mag_bar_show`). The tip is
    // naming that icon, so it clears the copy and stands above it — sat on the bar's edge it would run across the picture.
    let hov = HOT.get();
    let lift = if !at_top() && !vert() && hov >= 0 && hov < shown_n() { icon_px() } else { 0 };
    SetWindowPos(tw, HWND_TOPMOST, x, if at_top() { bar_h() - bar_off() + sc(6) } else { bar_top() + bar_off() - h - sc(6) - lift }, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(tw, null(), 1);
}

/// The bar's popup, placed over the dock instead: `s` centered on screen x `cx`, its bottom edge on screen y `bottom`.
/// A Mac dock names what the pointer rests on, so the hovered icon carries the app's name above it.
pub(crate) unsafe fn dock_tip(s: String, cx: i32, bottom: i32) {
    let tw = TIPWND.get();
    if s.is_empty() || tw.is_null() {
        return;
    }
    let (w, h) = tip_size(&s);
    TIP.set(s);
    TIP_DOCK.set(true);
    SetWindowRgn(tw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(8), rr(8)), 1);
    let x = (cx - w / 2).clamp(sc(4), (GetSystemMetrics(SM_CXSCREEN) - w - sc(4)).max(sc(4)));
    let y = (bottom - h).max(sc(4));
    SetWindowPos(tw, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(tw, null(), 1);
}

/// Takes the dock's label off the screen. The popup is the bar's own, so this only ever acts on a label the dock put up:
/// a bar tip (the screenshot notice, the volume read-out) must survive the dock's hover timer.
pub(crate) unsafe fn hide_dock_tip() {
    if !TIP_DOCK.get() {
        return;
    }
    let tw = TIPWND.get();
    if !tw.is_null() && IsWindowVisible(tw) != 0 {
        ShowWindow(tw, SW_HIDE);
    }
    TIP_DOCK.set(false);
}

// ---------- Alt+Tab switcher: a grid of the open windows with live previews, most recently used first (#92) ----------

const SW_CLIP_TIMER: usize = 9;
/// Watches for a click while the switcher is open: a press anywhere outside it closes it (see sw_proc).
const SW_CLICK_TIMER: usize = 10;

thread_local! {
    static SW_MON: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) }; // the monitor it is shown on
    static SW_CARDS: RefCell<(Vec<RECT>, Vec<isize>)> = const { RefCell::new((Vec::new(), Vec::new())) }; // card rects, DWM previews
    // where the pointer was when the switcher opened: a window appearing under a still pointer gets a WM_MOUSEMOVE,
    // which must not pick the card under it (#183, #116); None once the pointer really moved
    static SW_PT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    // a game's cursor clip when the switcher opened, and its window: put back on close when we return to it
    static SW_CLIP: Cell<Option<(RECT, HWND)>> = const { Cell::new(None) };
}

unsafe fn cursor() -> (i32, i32) {
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    (p.x, p.y)
}

/// A clip smaller than the whole virtual desktop: a game (or another app) has confined the pointer.
unsafe fn clipped(c: &RECT) -> bool {
    c.left > GetSystemMetrics(SM_XVIRTUALSCREEN)
        || c.top > GetSystemMetrics(SM_YVIRTUALSCREEN)
        || c.right < GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN)
        || c.bottom < GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)
}

unsafe fn alt_tab(back: bool) {
    let sw = SWWND.get();
    if IsWindowVisible(sw) == 0 {
        let mut v: Vec<HWND> = Vec::new();
        EnumWindows(Some(collect), &mut v as *mut _ as LPARAM); // z-order: the active window first, then the one before it
        // per monitor: only the windows on the active window's monitor (when there is another one to switch to), shown on that monitor
        let mut mon = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        if i18n::style::alttab_per_monitor() && !v.is_empty() {
            let of = |w: HWND| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
            let m0 = of(v[0]);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m0, &mut mi) != 0 {
                let same: Vec<HWND> = v.iter().copied().filter(|&w| of(w) == m0).collect();
                if same.len() > 1 {
                    v = same;
                    mon = mi.rcMonitor;
                }
            }
        }
        let n = v.len();
        if n == 0 {
            return SWITCHING.store(false, Relaxed);
        }
        SW.set((v, if n == 1 { 0 } else if back { n - 1 } else { 1 }));
        SW_MON.set(mon);
        SW_PT.set(Some(cursor()));
        // a game in mouse-look clips the pointer to a pixel at its center and re-clips it while it keeps the focus, so the
        // pointer snaps back the moment it leaves the cards. Take the focus (as the system switcher does) so the game lets
        // the pointer go anywhere, and release the clip too in case it keeps it without the focus.
        let mut c: RECT = zeroed();
        let fg = GetForegroundWindow();
        SW_CLIP.set(None);
        if GetClipCursor(&mut c) != 0 && clipped(&c) {
            SW_CLIP.set(Some((c, fg)));
            ClipCursor(null());
            SetTimer(sw, SW_CLIP_TIMER, 10, None);
        }
        sw_layout(sw);
        SetTimer(sw, SW_CLICK_TIMER, 20, None); // a click outside it closes it
        if SW_CLIP.get().is_some() {
            let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
            SetWindowLongW(sw, GWL_EXSTYLE, (ex & !WS_EX_NOACTIVATE) as i32);
            force_fg(sw);
        }
    } else {
        SW.with_borrow_mut(|(v, i)| *i = if back { (*i + v.len() - 1) % v.len() } else { (*i + 1) % v.len() });
    }
    InvalidateRect(sw, null(), 0);
}

/// Sizes the switcher for its windows (centered on its monitor) and puts the live previews on the cards.
unsafe fn sw_layout(sw: HWND) {
    let mon = SW_MON.get();
    let (scr, sch) = (mon.right - mon.left, mon.bottom - mon.top);
    let pad = sc(thumbs::GAP) + sc(4);
    let wins = SW.with_borrow(|(v, _)| v.clone());
    let (mut rects, tw, th) = thumbs::grid(wins.len(), scr * 9 / 10 - 2 * pad, sch * 8 / 10 - 2 * pad, sc(thumbs::CARD_W * 3 / 2), sc(thumbs::CARD_H * 3 / 2), sc(thumbs::GAP)); // bigger than hover previews (#190)
    rects.iter_mut().for_each(|r| *r = RECT { left: r.left + pad, top: r.top + pad, right: r.right + pad, bottom: r.bottom + pad });
    let (w, h) = (tw + 2 * pad, th + 2 * pad);
    SW_CARDS.with_borrow_mut(|(_, ids)| thumbs::unregister(sw, ids));
    SetWindowRgn(sw, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(18), rr(18)), 1);
    SetWindowPos(sw, HWND_TOPMOST, mon.left + (scr - w) / 2, mon.top + (sch - h) / 2, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let ids = thumbs::register(sw, &wins, &rects);
    SW_CARDS.set((rects, ids));
}

/// Delete (or a click on ×) in the switcher: closes the selected window and takes it off the list.
unsafe fn alt_close() {
    let w = SW.with_borrow_mut(|(v, i)| {
        let w = v.get(*i).copied();
        if w.is_some() {
            v.remove(*i);
            *i = (*i).min(v.len().saturating_sub(1));
        }
        w
    });
    if let Some(w) = w {
        PostMessageW(w, WM_CLOSE, 0, 0);
    }
    if SW.with_borrow(|(v, _)| v.is_empty()) {
        alt_done(true);
        SWITCHING.store(false, Relaxed);
    } else {
        sw_layout(SWWND.get());
        InvalidateRect(SWWND.get(), null(), 0);
    }
}

/// Alt released: switch to the selected window (restored if minimized). Esc: just close.
unsafe fn alt_done(cancel: bool) {
    ShowWindow(SWWND.get(), SW_HIDE);
    KillTimer(SWWND.get(), SW_CLIP_TIMER);
    KillTimer(SWWND.get(), SW_CLICK_TIMER);
    SW_CARDS.with_borrow_mut(|(r, ids)| {
        thumbs::unregister(SWWND.get(), ids);
        r.clear();
    });
    let (v, i) = SW.take();
    let target = v.get(i).copied().filter(|_| !cancel);
    if let Some(w) = target {
        bring(w);
    }
    // we took the focus and made the switcher activatable because a game was clipping the pointer: put the style back,
    // return the focus to that game on Esc, and give it its mouse-look clip back when we stay on / return to it
    if let Some((c, fg)) = SW_CLIP.take() {
        let sw = SWWND.get();
        let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
        SetWindowLongW(sw, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE) as i32);
        if cancel {
            force_fg(fg);
        }
        if cancel || target == Some(fg) {
            ClipCursor(&c);
        }
    }
}

unsafe extern "system" fn sw_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    let at = || SW_CARDS.with_borrow(|(r, _)| thumbs::card_at(r, x, y));
    match msg {
        WM_PAINT => SW.with_borrow(|(v, sel)| SW_CARDS.with_borrow(|(r, ids)| thumbs::paint(hwnd, v, r, ids, Some(*sel)))),
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        // the pointer picks a card, a click switches to it, a middle click or × closes it, the wheel steps through
        WM_MOUSEMOVE => {
            if SW_PT.get().is_some_and(|p| p == cursor()) {
                return 0;
            }
            SW_PT.set(None);
            if let Some(k) = at() {
                if SW.with_borrow_mut(|(_, i)| std::mem::replace(i, k)) != k {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let Some(k) = at() else {
                // inside the panel but off the cards (the padding ring): a click there means "leave it alone"
                SWITCHING.store(false, Relaxed);
                alt_done(true);
                return 0;
            };
            SW.with_borrow_mut(|(_, i)| *i = k);
            let c = SW_CARDS.with_borrow(|(r, _)| thumbs::close_rect(&r[k]));
            if msg == WM_MBUTTONUP || (x >= c.left && x < c.right && y >= c.top && y < c.bottom) {
                alt_close();
            } else {
                SWITCHING.store(false, Relaxed);
                if GetAsyncKeyState(VK_MENU as i32) < 0 {
                    keys(&[0xE8]); // Alt is still down: its release must not open the menu bar of the app we switch to
                }
                alt_done(false);
            }
        }
        WM_MOUSEWHEEL => alt_tab((wp >> 16) as i16 > 0),
        WM_TIMER if wp == SW_CLIP_TIMER => { ClipCursor(null()); }
        // A press outside the panel closes it. The panel never takes the focus (it must not, the app behind keeps it), so
        // the press goes to whatever is under the pointer and never arrives here: the button state is watched instead.
        WM_TIMER if wp == SW_CLICK_TIMER => {
            if GetAsyncKeyState(VK_LBUTTON as i32) < 0 || GetAsyncKeyState(VK_RBUTTON as i32) < 0 || GetAsyncKeyState(VK_MBUTTON as i32) < 0 {
                let (cx, cy) = cursor();
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                if cx < r.left || cx >= r.right || cy < r.top || cy >= r.bottom {
                    SWITCHING.store(false, Relaxed);
                    alt_done(true);
                }
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

unsafe fn hide_tip(bar: HWND) {
    KillTimer(bar, 2);
    KillTimer(bar, 6);
    TIP_DUE.set(0);
    TIP_DOCK.set(false);
    ShowWindow(TIPWND.get(), SW_HIDE);
}

unsafe fn set_state(hwnd: HWND, state: usize) {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    ab.lParam = state as isize;
    SHAppBarMessage(ABM_SETSTATE, &mut ab);
}

/// Hides the real taskbar and sets it to auto-hide so Windows gives its work-area strip back.
unsafe fn hide_taskbar() {
    set_state(tray()[0], ABS_AUTOHIDE as usize);
    for t in ours_to_hide() {
        ShowWindow(t, SW_HIDE);
    }
}

/// Explorer's taskbars the bar replaces: the other monitors' ones only while it has a bar of its own there.
unsafe fn ours_to_hide() -> Vec<HWND> {
    let mut t = tray();
    t.truncate(if second::enabled() { usize::MAX } else { 1 });
    t.retain(|t| !t.is_null());
    t
}

fn taskbar_state_file() -> PathBuf {
    appdata_file("topbar-taskbar-state.txt")
}

/// The taskbar mode (always on top / auto-hide bits) the user had before the bar hid it. It lives in a file so that
/// `--restore` (reshell's watchdog after a crash) puts back the user's own mode, not the Windows default.
fn saved_taskbar_state() -> Option<usize> {
    std::fs::read_to_string(taskbar_state_file()).ok()?.trim().parse().ok()
}

fn forget_taskbar_state() {
    let _ = std::fs::remove_file(taskbar_state_file());
}

/// At start: the mode to give back later. A file left by a crashed run wins (explorer's current mode is then our own
/// auto-hide); otherwise the current mode is the user's and is written down. Without explorer's taskbar: the default.
unsafe fn remember_taskbar_state() -> usize {
    if let Some(s) = saved_taskbar_state() {
        return s;
    }
    let tb = tray()[0];
    if tb.is_null() {
        return ABS_ALWAYSONTOP as usize;
    }
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = tb;
    let s = SHAppBarMessage(ABM_GETSTATE, &mut ab);
    let _ = std::fs::write(taskbar_state_file(), s.to_string());
    s
}

unsafe fn show_taskbar(state: usize) {
    set_state(tray()[0], state);
    for t in tray().into_iter().filter(|t| !t.is_null()) {
        ShowWindow(t, SW_SHOWNA);
    }
}

// explorer re-shows its taskbar on hover / restart; hide it again
unsafe fn hide_taskbar_if_shown() {
    if ours_to_hide().into_iter().any(|t| IsWindowVisible(t) != 0) {
        hide_taskbar();
    }
}

/// The strip the work area keeps for the bar above it, 0 when nothing stands in the way of a maximized window: the dock and
/// a bar that hides itself both leave the whole screen to the window.
fn strip_of() -> i32 {
    // the macOS look: the bar is a floating pill and reserves nothing, so a maximized window reaches the screen's top edge
    // and the bar slides away over it (the "hide on maximize" the macOS look wants, without turning on auto-hide)
    if dock() || i18n::style::autohide() || (style().mac_like() && !vert()) {
        0
    } else {
        bar_h()
    }
}

thread_local! { static STRIP: Cell<i32> = const { Cell::new(-1) }; } // the strip the work area was last cut with

/// Reserves a strip on the bar's screen edge so maximized windows stay clear of it.
unsafe fn place(hwnd: HWND) {
    apply_opacity(hwnd);
    let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    // the reserved strip: the bar itself plus the dock's gap under it
    // the dock reserves nothing: maximized windows take the whole screen and the dock slides away over them; so does a bar
    // that hides itself — with "auto-hide" on, a maximized window reaches the screen's top edge and the bar slides away over it
    let strip = strip_of();
    if vert() {
        let left = i18n::style::side() == i18n::style::Side::Left;
        ab.uEdge = if left { ABE_LEFT } else { ABE_RIGHT };
        ab.rc = if left { RECT { left: 0, top: 0, right: strip, bottom: cy } } else { RECT { left: cx - strip, top: 0, right: cx, bottom: cy } };
        SHAppBarMessage(ABM_QUERYPOS, &mut ab);
        if left { ab.rc.left = sane_edge(ab.rc.left, cx) } else { ab.rc.right = cx - sane_edge(cx - ab.rc.right, cx) }
        if left { ab.rc.right = ab.rc.left + strip } else { ab.rc.left = ab.rc.right - strip }
    } else if at_top() {
        ab.uEdge = ABE_TOP;
        ab.rc = RECT { left: 0, top: 0, right: cx, bottom: strip };
        SHAppBarMessage(ABM_QUERYPOS, &mut ab);
        ab.rc.top = sane_edge(ab.rc.top, cy);
        ab.rc.bottom = ab.rc.top + strip;
    } else {
        ab.uEdge = ABE_BOTTOM;
        ab.rc = RECT { left: 0, top: cy - strip, right: cx, bottom: cy };
        SHAppBarMessage(ABM_QUERYPOS, &mut ab);
        ab.rc.bottom = cy - sane_edge(cy - ab.rc.bottom, cy);
        ab.rc.top = ab.rc.bottom - strip;
    }
    SHAppBarMessage(ABM_SETPOS, &mut ab);
    // No explorer (rs-shell / rust-explorer): nobody handles appbars, so set the work area ourselves. Without it maximized
    // windows slide under the bar and, covering the whole monitor, count as "fullscreen" and hide the bar.
    // Also with Explorer: it does not always honour the appbar when its own taskbar is hidden (#89).
    let work = if vert() { if ab.uEdge == ABE_LEFT { RECT { left: ab.rc.right, top: 0, right: cx, bottom: cy } } else { RECT { left: 0, top: 0, right: ab.rc.left, bottom: cy } } } else if at_top() { RECT { left: 0, top: ab.rc.bottom, right: cx, bottom: cy } } else { RECT { left: 0, top: 0, right: cx, bottom: ab.rc.top } };
    BAR_WORK.set((work.left, work.top, work.right, work.bottom));
    set_work_area(work);
    let (x, w) = bar_x_w();
    BAR_WANT.store(if style().mac_like() && !vert() && !dock() { want_w(sc(36)) as isize } else { 0 }, Relaxed);
    STRIP.set(strip);
    let bh = bar_h(); // the window's own height: it fills its strip, its top flush with the screen's own top edge
    // the dock is a pill; so are the macOS bar's two ends, but only while the glass is off — with the glass on, the bar's alpha
    // channel shapes them (see `glass::submit`), which keeps the curve antialiased; the other styles are a plain strip
    let round = dock() || (style().mac_like() && !vert() && !i18n::style::glass());
    SetWindowRgn(hwnd, if round { CreateRoundRectRgn(0, 0, w + 1, bh + 1, bh, bh) } else { null_mut() }, 1);
    if vert() {
        SetWindowPos(hwnd, HWND_TOPMOST, bar_x(), 0, bar_h(), cy, SWP_NOACTIVATE | SWP_NOZORDER);
    } else {
        // SWP_NOZORDER: the bar is topmost from its creation on. Raising it again here (this runs on every display change, which
        // a game switching into fullscreen causes) put it over the game and knocked that out of fullscreen, in a loop.
        SetWindowPos(hwnd, HWND_TOPMOST, x, bar_y(), w, bh, SWP_NOACTIVATE | SWP_NOZORDER);
    }
    InvalidateRect(hwnd, null(), 0);
    second::sync();
}

/// How far from its screen edge the bar may sit after ABM_QUERYPOS (room left for other appbars). Explorer sometimes answers
/// with a far-off edge (a stale or huge appbar entry), and the work area then shrank to half the screen (#106): past a
/// quarter of the screen, or off it, the bar goes back to the edge.
fn sane_edge(offset: i32, size: i32) -> i32 {
    if (0..=size / 4).contains(&offset) { offset } else { 0 }
}

unsafe fn set_work_area(mut want: RECT) {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromRect(&want, MONITOR_DEFAULTTONEAREST), &mut mi);
    let cur = mi.rcWork;
    if (cur.left, cur.top, cur.right, cur.bottom) != (want.left, want.top, want.right, want.bottom) {
        // SPIF_SENDCHANGE waits for every top-level window (took ~3 s, #94): set quietly and post the notice instead
        SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut want as *mut _ as *mut _, 0);
        PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA as usize, 0);
        EnumWindows(Some(fit_maximized), &want as *const RECT as isize);
    }
}

/// Explorer and display changes can reset the work area after the bar has already claimed its edge.
unsafe fn work_area_drifted() -> bool {
    let want = BAR_WORK.get();
    if want.0 < 0 { return false; }
    let mut current: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut current as *mut _ as *mut _, 0) != 0
        && (current.left, current.top, current.right, current.bottom) != want
}

/// A window that was already maximized keeps its old height when the work area shrinks: trim it (size only, no restore).
unsafe extern "system" fn fit_maximized(h: HWND, lp: isize) -> i32 {
    let want = &*(lp as *const RECT);
    // the work area belongs to one monitor: a window maximized on another one would be cut to a sliver
    if IsWindowVisible(h) == 0 || IsZoomed(h) == 0 || MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != MonitorFromRect(want, MONITOR_DEFAULTTONEAREST) {
        return 1;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(h, &mut r);
    let f =GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER); // a maximized window overhangs by its border
    let n = RECT { left: r.left.max(want.left - f), top: r.top.max(want.top - f), right: r.right.min(want.right + f), bottom: r.bottom.min(want.bottom + f) };
    if (n.left, n.top, n.right, n.bottom) != (r.left, r.top, r.right, r.bottom) && n.right > n.left && n.bottom > n.top {
        SetWindowPos(h, null_mut(), n.left, n.top, n.right - n.left, n.bottom - n.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    fit_normal(h);
    1
}

/// Shrink `n` (a restore rectangle) into `work`, keeping it as large as still fits. Returns true if it changed.
fn clamp_rect(n: &mut RECT, work: RECT) -> bool {
    let maxw = work.right - work.left;
    let maxh = work.bottom - work.top;
    let nw = (n.right - n.left).min(maxw);
    let nh = (n.bottom - n.top).min(maxh);
    let x = n.left.max(work.left).min(work.right - nw);
    let y = n.top.max(work.top).min(work.bottom - nh);
    if (n.left, n.top, n.right, n.bottom) == (x, y, x + nw, y + nh) {
        return false;
    }
    *n = RECT { left: x, top: y, right: x + nw, bottom: y + nh };
    true
}

/// `rcNormalPosition` is in workspace coordinates: shifted by what bars take on the top and left.
fn workspace(work: RECT, monitor: RECT) -> RECT {
    let (dx, dy) = (work.left - monitor.left, work.top - monitor.top);
    RECT { left: work.left - dx, top: work.top - dy, right: work.right - dx, bottom: work.bottom - dy }
}

/// A window maximized while the work area was the whole monitor keeps that size as its restore rectangle, so
/// restoring it later leaves it past the screen edge and under the bar (#268). Clamp a maximized window's normal
/// placement into its monitor's work area; the next restore then lands inside it. Only maximized windows: a
/// borderless fullscreen game or a window spanning monitors is not zoomed and is left alone.
unsafe fn fit_normal(w: HWND) {
    if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) == 0 || IsHungAppWindow(w) != 0 {
        return;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(w, &mut wp) == 0 {
        return;
    }
    if clamp_rect(&mut wp.rcNormalPosition, workspace(mi.rcWork, mi.rcMonitor)) {
        wp.showCmd = 8; // SW_SHOWNA: SW_SHOWMAXIMIZED would steal the focus
        wp.flags |= 4; // WPF_ASYNCWINDOWPLACEMENT: a busy app must not stall the bar
        let _ = SetWindowPlacement(w, &wp);
    }
}

/// A window restored from maximized keeps the maximized frame (the monitor plus its invisible resize border), which
/// leaves it past the screen edge and under the bar (#268); being restored, fit_normal no longer sees it. Shrink exactly
/// that shape to the work area: larger than the monitor on both axes but by no more than the border. A window spanning
/// monitors or one genuinely larger is much bigger and left alone.
unsafe fn fit_restored(w: HWND) {
    let framed = GetWindowLongW(w, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) == WS_CAPTION | WS_THICKFRAME;
    if !framed || IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) != 0 || IsHungAppWindow(w) != 0 || appmenu::holds(w) {
        // a window that handed its bar over wears exactly this shape on purpose: the app menu put it there
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(w, &mut r) == 0 {
        return;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let (mw, mh) = (mi.rcMonitor.right - mi.rcMonitor.left, mi.rcMonitor.bottom - mi.rcMonitor.top);
    if ww < mw + 8 || wh < mh + 8 || ww > mw + 32 || wh > mh + 32 {
        return;
    }
    let work = mi.rcWork;
    SetWindowPos(w, null_mut(), work.left, work.top, work.right - work.left, work.bottom - work.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
}

/// A window that gives itself nearly the size of the screen without asking Windows to maximize it - its own "maximize", a
/// saved layout, a window restored from maximized by its app - sits with its caption under the bar: only a window Windows
/// itself maximizes is moved by the work area. Bring such a window in under the bar instead, keeping the height it had up to
/// what is left. A framed window near the screen's size on both axes is one laid out against the screen, so one someone
/// dragged up there (smaller) is left alone, and so is a borderless fullscreen game (no caption to uncover).
unsafe fn fit_screen_sized(w: HWND) {
    if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) != 0 || IsHungAppWindow(w) != 0 || appmenu::holds(w) {
        return;
    }
    if GetWindowLongW(w, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) != WS_CAPTION | WS_THICKFRAME {
        return;
    }
    let mut r: RECT = zeroed();
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetWindowRect(w, &mut r) == 0 || GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let mon = mi.rcMonitor;
    let work = mi.rcWork;
    if (work.left, work.top, work.right, work.bottom) == (mon.left, mon.top, mon.right, mon.bottom) {
        return; // nothing claims an edge on this monitor: no bar to come out from under
    }
    if appmenu::covers_work_area(w, &r, &mi) {
        return; // laid out onto the screen itself: the bar takes that one over as a maximized window instead
    }
    let (mw, mh) = (mon.right - mon.left, mon.bottom - mon.top);
    if (r.right - r.left) * 10 < mw * 8 || (r.bottom - r.top) * 10 < mh * 8 {
        return;
    }
    let hit = |v: i32, lo: i32, hi: i32| v.max(lo).min(hi);
    let n = RECT {
        left: if work.left > mon.left { hit(r.left, work.left, mon.right) } else { r.left },
        top: if work.top > mon.top { hit(r.top, work.top, mon.bottom) } else { r.top },
        right: if work.right < mon.right { hit(r.right, mon.left, work.right) } else { r.right },
        bottom: if work.bottom < mon.bottom { hit(r.bottom, mon.top, work.bottom) } else { r.bottom },
    };
    if (n.left, n.top, n.right, n.bottom) == (r.left, r.top, r.right, r.bottom) || n.right - n.left < mw / 2 || n.bottom - n.top < mh / 2 {
        return;
    }
    SetWindowPos(w, null_mut(), n.left, n.top, n.right - n.left, n.bottom - n.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
}

// ---------- data: windows, pins, tray apps, volume, wifi, battery ----------
thread_local! {
    static EXE_CACHE: RefCell<HashMap<usize, (u32, String)>> = RefCell::new(HashMap::new()); // hwnd -> (pid, exe): refresh runs twice a second
}

unsafe fn exe_of(h: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if let Some(e) = EXE_CACHE.with_borrow(|c| c.get(&(h as usize)).filter(|(p, e)| *p == pid && !e.is_empty()).map(|(_, e)| e.clone())) {
        return e;
    }
    let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if p.is_null() {
        return String::new();
    }
    let (mut b, mut n) = ([0u16; 520], 520u32);
    let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
    CloseHandle(p);
    let exe = if ok == 0 { String::new() } else { String::from_utf16_lossy(&b[..n as usize]).to_lowercase() };
    EXE_CACHE.with_borrow_mut(|c| {
        if c.len() > 512 {
            c.clear(); // closed windows never leave on their own
        }
        c.insert(h as usize, (pid, exe.clone()));
    });
    exe
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> i32 {
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let mut cloaked = 0u32; // UWP windows that are suspended / on another desktop are visible but cloaked
    DwmGetWindowAttribute(h, 14, &mut cloaked as *mut _ as *mut _, 4);
    let mut cls = [0u16; 32];
    let n = GetClassNameW(h, cls.as_mut_ptr(), 32) as usize;
    let ours = String::from_utf16_lossy(&cls[..n]) == "topbar";
    let skipped = SKIP.with_borrow(|s| s.contains(&h));
    if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && cloaked == 0 && !ours && GetWindowTextLengthW(h) > 0 && (ex & WS_EX_TOOLWINDOW == 0 || ex & WS_EX_APPWINDOW != 0) && !skipped {
        (*(lp as *mut Vec<HWND>)).push(h);
    }
    1
}

/// "%windir%\explorer.exe" -> "C:\Windows\explorer.exe" (unknown variables stay as they are).
/// A Run-box command ("cmd", "%appdata%", "control") as a real path the shell can draw an icon for: environment
/// variables expanded, a bare name looked up on PATH like Win+R does. Anything else comes back as it was.
unsafe fn resolve_cmd(s: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let e = expand_env(s);
    if e.contains(['\\', '/', ':']) {
        return e;
    }
    let mut b = [0u16; 520];
    let n = SearchPathW(null(), wide(&e).as_ptr(), wide(".exe").as_ptr(), b.len() as u32, b.as_mut_ptr(), null_mut()) as usize;
    if n > 0 && n < b.len() { String::from_utf16_lossy(&b[..n]) } else { e }
}

fn expand_env(s: &str) -> String {
    let parts: Vec<&str> = s.split('%').collect();
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        match std::env::var(p) {
            // odd pieces sit between two '%': a variable name
            Ok(v) if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&v),
            _ if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&format!("%{p}%")),
            _ if i % 2 == 1 => out.push_str(&format!("%{p}")), // a lone '%' with nothing to close it
            _ => out.push_str(p),
        }
    }
    out
}

/// Target exe of a shortcut (lower-case), "" if it has none (e.g. Store apps).
unsafe fn lnk_target(lnk: &[u16]) -> String {
    (|| -> Option<String> {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
        let mut b = [0u16; 520];
        sl.GetPath(&mut b, null_mut(), 0).ok()?;
        let path = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
        if !path.is_empty() {
            return Some(path.to_lowercase());
        }
        // shell links without a file target (the File Explorer pin) usually take their icon from the app's exe:
        // "%windir%\explorer.exe,0" -> match the app's windows by that exe
        let mut idx = 0;
        sl.GetIconLocation(&mut b, &mut idx).ok()?;
        let icon = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
        let icon = expand_env(&icon).to_lowercase();
        icon.ends_with(".exe").then_some(icon)
    })()
    .unwrap_or_default()
}

/// The target's own icon: SHGetFileInfo on the .lnk adds the shortcut arrow, so that is only the fallback.
unsafe fn lnk_icon(lnk: &[u16], target: &str) -> HICON {
    let ic = item_icon(&resolve_cmd(&wstr_of(lnk)), icon_px());
    if !ic.is_null() {
        return ic;
    }
    let mut icon: HICON = null_mut();
    if !target.is_empty() {
        ExtractIconExW(wide(target).as_ptr(), 0, null_mut(), &mut icon, 1);
    }
    if icon.is_null() {
        let mut sfi: SHFILEINFOW = zeroed();
        SHGetFileInfoW(lnk.as_ptr(), 0, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON);
        icon = sfi.hIcon;
    }
    icon
}

/// Size app icons are drawn at. Icons are loaded at exactly this size:
/// a 32 px icon stretched by DrawIconEx comes out jagged.
fn icon_px() -> i32 {
    icon_sc(24 + ICON_D[bar_class()])
}

/// Icon of a file, shortcut (its target's icon, no arrow) or shell item ("shell:AppsFolder\<app id>") rendered by the
/// shell at exactly `px` pixels, the way Explorer gets its icons. Null if the shell has none.
///
/// Asked for exactly the size that will be painted, without `SIIGBF_BIGGERSIZEOK`: an icon file carries a hand-tuned frame
/// for each size it supports (16, 32, 48, 256), and taking the 256 px artwork and shrinking it here throws the pixel grid
/// of the small frame away — which is what made the dock's icons look softer than the desktop's.
unsafe fn item_icon(path: &str, px: i32) -> HICON {
    item_icon_at(path, px, false)
}

/// An icon built from the shell's bitmap. The mask takes the bitmap's own size, not the size asked for: `grow` lets the shell
/// answer a 256 px request with a 48 px frame, and a mask of 256 over a 48 px colour bitmap reads as an opaque black square
/// around the icon.
unsafe fn item_icon_at(path: &str, px: i32, grow: bool) -> HICON {
    let color = item_bitmap(path, px, grow);
    if color.is_null() {
        return null_mut();
    }
    let mut bm: BITMAP = zeroed();
    let (w, h) = if GetObjectW(color as HGDIOBJ, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut std::ffi::c_void) != 0 && bm.bmWidth > 0 {
        (bm.bmWidth, bm.bmHeight)
    } else {
        (px, px)
    };
    let mask = CreateBitmap(w, h, 1, 1, null()); // ignored: the 32-bit colour bitmap carries the alpha
    let mut ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let ic = CreateIconIndirect(&mut ii);
    DeleteObject(mask);
    DeleteObject(color);
    ic
}

/// The frame the shell hands back for `path`, as a bitmap. `grow` allows a bigger frame than asked for
/// (`SIIGBF_BIGGERSIZEOK`): the magnified dock icon wants the app's own 256 px artwork, and never a scaled-up 32.
unsafe fn item_bitmap(path: &str, px: i32, grow: bool) -> HBITMAP {
    use windows::Win32::{
        Foundation::SIZE,
        UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY},
    };
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(path).as_ptr()), None) else { return null_mut() };
    let Ok(f) = item.cast::<IShellItemImageFactory>() else { return null_mut() };
    let flags = SIIGBF_ICONONLY | if grow { SIIGBF_BIGGERSIZEOK } else { SIIGBF(0) };
    let Ok(bmp) = f.GetImage(SIZE { cx: px, cy: px }, flags) else { return null_mut() };
    bmp.0 as HBITMAP // the caller owns it: a 32-bit bitmap that carries its own alpha
}

/// `ic` drawn at exactly px x px into a layered window at (x, y) on screen, with its own alpha kept: what lets a magnified
/// dock icon stand above the pill without a square of background around it. False if anything failed, and the window is then
/// left as it was.
pub(crate) unsafe fn layered_icon(hwnd: HWND, ic: HICON, px: i32, x: i32, y: i32) -> bool {
    layered_icon_marked(hwnd, ic, px, x, y, false)
}

/// The same, with the dock's attention badge drawn into the picture: the magnified copy of an icon carries what the row
/// draws, so hovering a cell does not take the badge away. See `dockbar::disc` for why the pixels are written by hand.
pub(crate) unsafe fn layered_icon_marked(hwnd: HWND, ic: HICON, px: i32, x: i32, y: i32, badge: bool) -> bool {
    if ic.is_null() || px < 1 {
        return false;
    }
    // the bitmap the window is fed from: a DIB section, so GDI can draw into memory the window manager will read
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = px;
    bi.bmiHeader.biHeight = -px; // top-down, the order GDI+ expects its scan lines in
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut std::ffi::c_void = null_mut();
    let hbm = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if hbm.is_null() || bits.is_null() {
        return false;
    }
    // GDI writes the icon premultiplied into a cleared 32-bit DIB, which is exactly what UpdateLayeredWindow reads; GDI+
    // painted the icon's surroundings as an opaque block here, so the icon is stretched by DrawIconEx instead.
    let screen = GetDC(null_mut());
    let mem = CreateCompatibleDC(screen);
    let old = SelectObject(mem, hbm as HGDIOBJ);
    SetStretchBltMode(mem, HALFTONE); // the frame the app ships is not always this size: smooth the step to it
    SetBrushOrgEx(mem, 0, 0, null_mut());
    let drawn = DrawIconEx(mem, 0, 0, ic, px, px, 0, null_mut(), DI_NORMAL) != 0;
    if drawn && badge {
        let (cx, cy, r) = dockbar::badge_at(px);
        dockbar::disc(bits as *mut u32, px, px, cx, cy, r, dockbar::ATTENTION);
    }
    let mut ok = false;
    if drawn {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        ok = UpdateLayeredWindow(hwnd, screen, &POINT { x, y }, &SIZE { cx: px, cy: px }, mem, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) != 0;
    }
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(null_mut(), screen);
    DeleteObject(hbm as HGDIOBJ);
    ok
}

/// The exe a button stands for: the pinned shortcut's target, or the running window's own process. Lower case, as
/// `exe_of` gives it, so the two compare equal.
unsafe fn btn_exe(b: &Btn) -> String {
    b.pin.map_or_else(|| b.wins.first().map_or(String::new(), |&w| exe_of(w)), |p| PINS.with_borrow(|pins| pins.get(p).map_or(String::new(), |p| p.target.clone())))
}

/// Whether an app's button is lit right now: its window is asking for attention (the very thing Windows shows as a
/// blinking taskbar button), or — for an app closed to the tray, where no taskbar button exists to blink — its tray icon
/// wears a badge. The app being in front answers nothing.
pub(crate) unsafe fn attention_of(b: &Btn, fg: HWND) -> bool {
    if b.wins.contains(&fg) {
        return false;
    }
    FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))) || tray_attention(b)
}

/// Whether the app's tray icon says something is waiting. Works with no window of the app open at all, which is the case
/// `HSHELL_FLASH` cannot speak for.
pub(crate) unsafe fn tray_attention(b: &Btn) -> bool {
    let exe = btn_exe(b);
    if exe.is_empty() {
        return false;
    }
    TRAY.with_borrow(|m| m.get(&exe).is_some_and(|w| w.unread)) || (is_wechat(&exe) && WECHAT_DB.load(Relaxed))
}

/// An app's tray icon, watched: the picture it shows now, the one it showed when the app was last brought to the front,
/// and whether the difference is a message waiting.
struct TrayWatch {
    now: u64,
    read: u64,
    unread: bool,
}

/// Tells the bar that an app's tray icon has been registered again. `badge`: its picture carries a red dot; `hash`: the
/// picture itself. A dot alone says nothing — apps whose artwork is red wear one all day (Doubao, DingTalk) — so it only
/// counts as a message when the picture is also one the app did not show the last time it was opened.
///
/// This is the only sign an app closed to the tray can give: it has no taskbar button to flash, and WeChat 4 is a Qt app
/// whose accessibility tree is empty.
unsafe fn tray_icon(exe: String, hash: u64, badge: bool) {
    if exe.is_empty() {
        return;
    }
    let (was, now, fresh) = TRAY.with_borrow_mut(|m| {
        let w = m.entry(exe.clone()).or_insert(TrayWatch { now: hash, read: hash, unread: false });
        let (was, fresh) = (w.unread, w.now != hash);
        w.now = hash;
        w.unread = badge && hash != w.read;
        (was, w.unread, fresh)
    });
    if was != now {
        tray_changed(&exe, now);
    } else if fresh && BTNS.with_borrow(|bs| bs.iter().any(|b| btn_exe(b) == *exe)) {
        // a picture the dock draws changed without meaning "unread": worth a line, so a dot that never comes up can be
        // told apart from an icon that never changes at all
        dockbar::note(&format!("tray {exe}: icon changed, badge={badge}, unread={now}"));
    }
}

/// The app's window came to the front (or went away): whatever its tray icon shows from here on is the read state.
unsafe fn tray_read(exe: String) {
    if exe.is_empty() {
        return;
    }
    let was = TRAY.with_borrow_mut(|m| {
        m.get_mut(&exe).map_or(false, |w| {
            let was = w.unread;
            w.read = w.now;
            w.unread = false;
            was
        })
    });
    if was {
        tray_changed(&exe, false);
    }
}

static WECHAT_DB: AtomicBool = AtomicBool::new(false); // WeChat wrote a message into its database: something waits
static WECHAT_FG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // tick WeChat last stood in front

/// WeChat 4 closed to the tray is invisible to the shell: no taskbar button to flash, a tray icon it never repaints, no
/// notification window of its own, and a Qt accessibility tree with nothing in it. What it does do on every message it
/// receives is write its database — that write is the only sign left outside the app itself.
fn is_wechat(exe: &str) -> bool {
    exe.rsplit('\\').next().is_some_and(|n| matches!(n, "weixin.exe" | "wechat.exe"))
}

/// When a file was last written, in nanoseconds since the epoch (0 when it is not there).
fn touched(p: &std::path::Path) -> u128 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// Where WeChat keeps its databases: `<somewhere>\xwechat_files\<wxid>\db_storage`. WeChat 4 puts that folder wherever
/// the user pointed it (this machine: G:), so it is looked for under Documents and on every drive root. Several accounts
/// can exist side by side; the one written to last is the live one.
fn wechat_db_storage() -> Option<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        roots.push(std::path::PathBuf::from(home).join("Documents").join("xwechat_files"));
    }
    for d in b'C'..=b'Z' {
        roots.push(std::path::PathBuf::from(format!("{}:\\xwechat_files", d as char)));
    }
    let mut best: Option<(u128, std::path::PathBuf)> = None;
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let st = e.path().join("db_storage");
            if !st.is_dir() {
                continue;
            }
            let stamp = touched(&st.join("session").join("session.db"));
            if best.as_ref().is_none_or(|(t, _)| stamp > *t) {
                best = Some((stamp, st));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The newest write among WeChat's message databases. The index (`fts`), media and recall databases are left out: they
/// move when pictures and links get loaded, which says nothing about a message waiting.
fn wechat_msg_stamp(storage: &std::path::Path) -> u128 {
    let mut newest = 0u128;
    let Ok(rd) = std::fs::read_dir(storage.join("message")) else { return 0 };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("message_") || name.contains("fts") || name.contains("resource") || name.contains("revoke") {
            continue;
        }
        if name.ends_with(".db") || name.ends_with(".db-wal") {
            newest = newest.max(touched(&e.path()));
        }
    }
    newest
}

/// WeChat has something waiting, or it has just been read: one place, so the log says why the dot is on.
fn wechat_unread(on: bool) {
    if WECHAT_DB.swap(on, Relaxed) == on {
        return;
    }
    dockbar::note(&format!("wechat db: unread={on}"));
    unsafe {
        let bar = BAR.load(Relaxed) as HWND;
        if !bar.is_null() {
            InvalidateRect(bar, null(), 0);
        }
        second::invalidate();
    }
}

/// Whether WeChat's own window is on screen right now. Opening it, hiding it back to the tray and minimising it all make
/// WeChat write the same database a message does, so the watcher needs to know which of the two just happened.
unsafe fn wechat_visible() -> bool {
    struct Probe {
        visible: bool,
    }
    unsafe extern "system" fn probe(h: HWND, lp: LPARAM) -> i32 {
        let st = &mut *(lp as *mut Probe);
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), 64);
        // the Qt main window carries exactly the product name; anything else of WeChat's is a helper window
        if n > 1 && String::from_utf16_lossy(&buf[..n as usize]) == "微信" && is_wechat(&exe_of(h)) && IsWindowVisible(h) != 0 {
            st.visible = true;
        }
        1
    }
    let mut st = Probe { visible: false };
    EnumWindows(Some(probe), &mut st as *mut _ as LPARAM);
    st.visible
}

/// Follows WeChat's message database on its own thread: a few directory reads a second, nothing that wakes the bar. A
/// write means a message came in — unless WeChat is in front (you are reading or typing there), was in front a moment ago
/// (opening the app writes the same files), or its window just changed state (hiding it to the tray and minimising it write
/// them as well). Those are the writes that must not raise the dot; what is left is a message arriving.
fn wechat_watch() {
    let mut storage = wechat_db_storage();
    let mut last = storage.as_ref().map_or(0, |s| wechat_msg_stamp(s));
    let mut was_visible = unsafe { wechat_visible() };
    let mut quiet = 0u64; // no dot until this tick: WeChat is writing because its window moved, not because of a message
    loop {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if storage.is_none() {
            storage = wechat_db_storage(); // WeChat may start, or move its data, long after the bar did
            if storage.is_some() {
                last = 0;
            }
        }
        let visible = unsafe { wechat_visible() };
        if visible != was_visible {
            was_visible = visible;
            quiet = unsafe { GetTickCount64() } + 8000;
        }
        let Some(st) = storage.as_ref() else { continue };
        let now = wechat_msg_stamp(st);
        if now <= last {
            continue;
        }
        last = now;
        unsafe {
            if GetTickCount64() < quiet
                || is_wechat(&exe_of(GetForegroundWindow()))
                || GetTickCount64().saturating_sub(WECHAT_FG.load(Relaxed)) < 10_000
            {
                continue;
            }
        }
        wechat_unread(true);
    }
}

/// One change of what a dock button should show: written down (the log is small and answers "why is the dot there"), and
/// the bar repainted.
fn tray_changed(exe: &str, unread: bool) {
    dockbar::note(&format!("tray {exe}: unread={unread}"));
    unsafe {
        let bar = BAR.load(Relaxed) as HWND;
        if !bar.is_null() {
            InvalidateRect(bar, null(), 0);
        }
        second::invalidate();
    }
}

/// A cheap identity for a tray icon's picture, so "the same icon" can be told from "a new one".
fn icon_hash(px: &[u32]) -> u64 {
    px.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &p| (h ^ u64::from(p)).wrapping_mul(0x100_0000_01b3))
}

/// The pixels of a tray icon at the size it carries, top-down BGRA. A monochrome icon has no colour bitmap to read and
/// gets `None`.
unsafe fn icon_pixels(ic: HICON) -> Option<(Vec<u32>, i32, i32)> {
    let mut ii: ICONINFO = zeroed();
    if ic.is_null() || GetIconInfo(ic, &mut ii) == 0 {
        return None;
    }
    let mut bm: BITMAP = zeroed();
    let got = !ii.hbmColor.is_null() && GetObjectW(ii.hbmColor, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) != 0;
    if !ii.hbmColor.is_null() {
        DeleteObject(ii.hbmColor as HGDIOBJ);
    }
    if !ii.hbmMask.is_null() {
        DeleteObject(ii.hbmMask as HGDIOBJ);
    }
    let (w, h) = if got { (bm.bmWidth, bm.bmHeight.abs()) } else { (0, 0) };
    if w < 1 || h < 1 || w > 256 || h > 256 {
        return None;
    }
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down, as every other DIB here
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut std::ffi::c_void = null_mut();
    let hbm = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if hbm.is_null() || bits.is_null() {
        return None;
    }
    let screen = GetDC(null_mut());
    let mem = CreateCompatibleDC(screen);
    let old = SelectObject(mem, hbm as HGDIOBJ);
    let drawn = DrawIconEx(mem, 0, 0, ic, w, h, 0, null_mut(), DI_NORMAL) != 0;
    let px = if drawn { std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec() } else { Vec::new() };
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(null_mut(), screen);
    DeleteObject(hbm as HGDIOBJ);
    (!px.is_empty()).then_some((px, w, h))
}

/// Whether a tray icon picture wears a red badge: enough strongly red pixels, and every one of them inside a small part
/// of the picture — a dot on a corner, not an icon whose whole design is red.
fn red_badge(px: &[u32], w: i32, h: i32) -> bool {
    let (mut n, mut on) = (0i32, 0i32);
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            let p = px[(y * w + x) as usize];
            if p >> 24 < 96 {
                continue; // GDI hands the icon over premultiplied; nothing is drawn out here
            }
            on += 1;
            let (r, g, b) = (((p >> 16) & 0xff) as i32, ((p >> 8) & 0xff) as i32, (p & 0xff) as i32);
            if r >= 150 && r - g >= 60 && r - b >= 60 {
                n += 1;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    n >= 4 && on > 0 && n * 100 <= on * 70 && (x1 - x0) * (y1 - y0) * 100 <= w * h * 45
}

thread_local! {
    static SIZED_ICONS: RefCell<HashMap<(String, i32), HICON>> = RefCell::new(HashMap::new()); // app icons per path and pixel size
    static BIG_ICONS: RefCell<HashMap<String, HICON>> = RefCell::new(HashMap::new()); // the largest frame each app has, for the magnified icon
}

/// App icon at exactly `px` pixels, cached by path and size: the frame the icon file carries for that size.
pub(crate) unsafe fn icon_at_path(path: &str, px: i32) -> HICON {
    if path.is_empty() {
        return null_mut();
    }
    SIZED_ICONS.with_borrow_mut(|m| *m.entry((path.to_string(), px)).or_insert_with(|| item_icon(path, px)))
}
/// The largest frame the shell holds for `path` (256 px where the app ships one), kept as the bitmap it comes in: the
/// magnified dock icon is scaled from this, since the 32 px frame the row rests on would only blow up into mush.
pub(crate) unsafe fn big_icon(path: &str) -> HICON {
    if path.is_empty() {
        return null_mut();
    }
    BIG_ICONS.with_borrow_mut(|m| *m.entry(path.to_string()).or_insert_with(|| item_icon_at(path, 256, true)))
}

/// Pinned app's icon at the dock's size, taken from the shortcut (its target's own icon, no shortcut arrow).
pub(crate) unsafe fn pin_icon_at(lnk: &[u16], target: &str, px: i32) -> HICON {
    let ic = icon_at_path(&resolve_cmd(&wstr_of(lnk)), px);
    if !ic.is_null() || target.is_empty() {
        return ic;
    }
    icon_at_path(target, px)
}

/// The same for the magnified copy: the largest frame, not the resting size.
pub(crate) unsafe fn pin_big_icon(lnk: &[u16], target: &str) -> HICON {
    let bm = big_icon(&resolve_cmd(&wstr_of(lnk)));
    if !bm.is_null() || target.is_empty() {
        return bm;
    }
    big_icon(target)
}

fn forget_sized_icons() {
    SIZED_ICONS.with_borrow_mut(|m| {
        for ic in m.values() {
            if !ic.is_null() {
                unsafe { DestroyIcon(*ic) };
            }
        }
        m.clear();
    });
    BIG_ICONS.with_borrow_mut(|m| {
        for ic in m.values() {
            if !ic.is_null() {
                unsafe { DestroyIcon(*ic) };
            }
        }
        m.clear();
    });
}

thread_local! {
    static EXE_ICONS: RefCell<HashMap<String, HICON>> = RefCell::new(HashMap::new()); // crisp icons of running apps, by exe
}

/// Recreate cached app icons after the size changes so they remain crisp.
unsafe fn reload_icons() {
    forget_sized_icons();
    // The buttons and the per-window cache still hold the old handles: dropped here before the icons they point at are
    // destroyed, or a stale handle paints nothing at all (a bar of blank buttons after a size change).
    META.with_borrow_mut(|m| m.clear());
    PINS.with_borrow_mut(|pins| {
        for pin in pins.iter_mut() {
            let icon = lnk_icon(&pin.lnk, &pin.target);
            if !pin.icon.is_null() { DestroyIcon(pin.icon); }
            pin.icon = icon;
        }
    });
    EXE_ICONS.with_borrow_mut(|icons| {
        for icon in icons.values() {
            if !icon.is_null() { DestroyIcon(*icon); }
        }
        icons.clear();
    });
    refresh_buttons();
}

/// Icon of a running window for its bar button: its exe's icon at the exact size (cached), else what the window reports.
/// Apps run by a generic host (Store apps in ApplicationFrameHost, Java games in javaw, scripts in python...) would all
/// get the host's icon: those keep the window's own icon.
unsafe fn win_icon(w: HWND) -> HICON {
    let exe = exe_of(w);
    let own = |w| {
        let i = icon_of(w);
        if i.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { i } // never a blank button (#91)
    };
    if exe.is_empty() || is_host(&exe) {
        // a Store app lives in ApplicationFrameHost: the shell draws the icon of the app id of the frame's CoreWindow
        if exe.ends_with("applicationframehost.exe") {
            let ic = store_icon(w);
            if !ic.is_null() {
                return ic;
            }
        }
        return own(w);
    }
    let ic = EXE_ICONS.with_borrow_mut(|m| *m.entry(exe.clone()).or_insert_with(|| item_icon(&exe, icon_px())));
    if ic.is_null() { own(w) } else { ic }
}

fn is_host(exe: &str) -> bool {
    const HOSTS: [&str; 8] = ["applicationframehost.exe", "javaw.exe", "java.exe", "pythonw.exe", "python.exe", "mmc.exe", "rundll32.exe", "dllhost.exe"];
    HOSTS.iter().any(|h| exe.rsplit('\\').next() == Some(*h))
}

/// Icon of the Store app behind an ApplicationFrameHost window (cached by app id), null if it cannot be found.
unsafe fn store_icon(frame: HWND) -> HICON {
    use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    let core = FindWindowExW(frame, null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), null());
    if core.is_null() {
        return null_mut();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(core, &mut pid);
    let p = OpenProcess(windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if p.is_null() {
        return null_mut();
    }
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = GetApplicationUserModelId(p, &mut len, buf.as_mut_ptr()) == 0;
    CloseHandle(p);
    if !ok {
        return null_mut();
    }
    let id = format!(r"shell:AppsFolder\{}", wstr_of(&buf));
    EXE_ICONS.with_borrow_mut(|m| *m.entry(id.clone()).or_insert_with(|| item_icon(&id, icon_px())))
}

/// "c:\program files\windowsapps\claude_5.1.0.0_x64__pzs8\app\claude.exe" -> ("claude_pzs8", "app\claude.exe"):
/// the package family (name + publisher id, the same across versions) and the path inside the package folder.
fn msix_family(target: &str) -> Option<(String, String)> {
    let l = target.to_lowercase();
    let (_, tail) = l.split_once(r"\windowsapps\")?;
    let (folder, rest) = tail.split_once('\\')?;
    let parts: Vec<&str> = folder.split('_').collect(); // name_version_arch_resourceid_publisherid
    (parts.len() == 5).then(|| (format!("{}_{}", parts[0], parts[4]), rest.to_string()))
}

/// A pin of a Store (MSIX) app points into its versioned package folder, which is gone after every app update
/// ("Windows cannot find ...\Claude_5.11492.5.0_x64__...\claude.exe"). Re-points the .lnk to the installed version.
/// Returns the new target (lower-case), None if the target exists or is not in a package.
unsafe fn fix_msix_pin(lnk: &[u16], target: &str) -> Option<String> {
    use windows_sys::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
    if target.is_empty() || std::path::Path::new(target).exists() {
        return None;
    }
    let (family, rest) = msix_family(target)?;
    let fam = wide(&family);
    let (mut count, mut len) = (0u32, 0u32);
    GetPackagesByPackageFamily(fam.as_ptr(), &mut count, null_mut(), &mut len, null_mut()); // sizes only
    if count == 0 {
        return None; // the app was uninstalled
    }
    let (mut names, mut buf) = (vec![null_mut::<u16>(); count as usize], vec![0u16; len as usize]);
    if GetPackagesByPackageFamily(fam.as_ptr(), &mut count, names.as_mut_ptr(), &mut len, buf.as_mut_ptr()) != 0 {
        return None;
    }
    let mut path = [0u16; 520];
    let mut plen = path.len() as u32;
    if GetPackagePathByFullName(names[0], &mut plen, path.as_mut_ptr()) != 0 {
        return None;
    }
    let new = std::path::Path::new(&wstr_of(&path)).join(&rest);
    if !new.exists() {
        return None;
    }
    let new = new.to_string_lossy().to_lowercase();
    let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    let pf = sl.cast::<IPersistFile>().ok()?;
    pf.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
    sl.SetPath(PCWSTR(wide(&new).as_ptr())).ok()?;
    pf.Save(PCWSTR(lnk.as_ptr()), true).ok()?;
    Some(new)
}

fn pin_order_file() -> PathBuf {
    appdata_file("topbar-pin-order.txt")
}

/// The pins' current order, as the .lnk file names, one per line.
unsafe fn save_pin_order() {
    let text: String = PINS.with_borrow(|p| p.iter().map(|x| format!("{}
", std::path::Path::new(&wstr_of(&x.lnk)).file_name().unwrap_or_default().to_string_lossy())).collect());
    let _ = std::fs::write(pin_order_file(), text);
}

/// What makes two pins the same app: the target exe and its arguments, or the app id of a Store app (no file target).
/// ("", "") when neither is known.
unsafe fn pin_key(lnk: &[u16]) -> (String, String) {
    let target = lnk_target(lnk);
    if !target.is_empty() {
        return (target, lnk_args(lnk).to_lowercase());
    }
    let id = lnk_aumid(lnk).to_lowercase();
    (if id.is_empty() { id } else { format!("aumid:{id}") }, String::new())
}

/// The AppUserModelID a shortcut carries (Store and web app pins), "" if none.
unsafe fn lnk_aumid(lnk: &[u16]) -> String {
    use windows::{core::GUID, Win32::{Foundation::PROPERTYKEY, System::Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc}, UI::Shell::PropertiesSystem::IPropertyStore}};
    (|| -> Option<String> {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
        let ps: IPropertyStore = sl.cast().ok()?;
        let key = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 }; // PKEY_AppUserModel_ID
        let v = ps.GetValue(&key).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    })()
    .unwrap_or_default()
}

/// The AppUserModelID a window carries (Store apps, installed web apps), "" if none.
unsafe fn win_aumid(h: HWND) -> String {
    use windows::{core::GUID, Win32::{Foundation::{HWND as WHWND, PROPERTYKEY}, System::Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc}, UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}}};
    (|| -> Option<String> {
        let ps: IPropertyStore = SHGetPropertyStoreForWindow(WHWND(h)).ok()?;
        let key = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 }; // PKEY_AppUserModel_ID
        let p = PropVariantToStringAlloc(&ps.GetValue(&key).ok()?).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    })()
    .unwrap_or_default()
    .to_lowercase()
}

/// Taskbar pins the user removed from our bar: Windows still lists them in `FavoritesResolve`, they must not come back.
fn unpinned_file() -> PathBuf {
    appdata_file(r"topbar-taskband\unpinned.txt")
}

fn key_line(k: &(String, String)) -> String {
    format!("{}|{}", k.0, k.1)
}

/// Windows keeps every taskbar pin, in order, as serialized shortcuts in `Taskband\FavoritesResolve` (also those with no
/// .lnk in the TaskBar folder: Steam, Chrome app shortcuts, #93). Each one is written out as a .lnk of our own, named by
/// target and arguments so the name stays the same between runs. Returns (key = target + args, file) in the taskbar's order.
unsafe fn taskband_links() -> Vec<((String, String), PathBuf)> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
    let mut n = 0u32;
    let (key, val) = (wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband"), wide("FavoritesResolve"));
    if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_BINARY, null_mut(), null_mut(), &mut n) != 0 || n == 0 {
        return vec![];
    }
    let mut blob = vec![0u8; n as usize];
    if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_BINARY, null_mut(), blob.as_mut_ptr().cast(), &mut n) != 0 {
        return vec![];
    }
    // every entry starts with the ShellLink header (size 0x4C + the shell link CLSID)
    const HEAD: [u8; 20] = [0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    let starts: Vec<usize> = (0..blob.len().saturating_sub(HEAD.len())).filter(|&i| blob[i..i + HEAD.len()] == HEAD).collect();
    let dir = appdata_file("topbar-taskband");
    let _ = std::fs::create_dir_all(&dir);
    // copies from an earlier run: a pin removed in Windows since must not linger
    std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))).for_each(|e| {
        let _ = std::fs::remove_file(e.path());
    });
    let tmp = dir.join("tmp.lnk");
    let gone: Vec<String> = std::fs::read_to_string(unpinned_file()).unwrap_or_default().lines().map(str::to_string).collect();
    let mut out = vec![];
    for (k, &a) in starts.iter().enumerate() {
        let b = starts.get(k + 1).copied().unwrap_or(blob.len());
        if std::fs::write(&tmp, &blob[a..b]).is_err() {
            continue;
        }
        let key = pin_key(&wide(&tmp.to_string_lossy()));
        if key.0.is_empty() || gone.contains(&key_line(&key)) {
            continue;
        }
        // most entries point at a .lnk (the pin's own in the TaskBar folder, or one in ImplicitAppShortcuts for a browser
        // profile): that file is the pin; one whose file is gone (File Explorer replaced by rust-explorer) is no pin at all.
        // The unpinned list holds the resolved key (unpin() reads it from that same file), so it is checked after resolving.
        if key.0.ends_with(".lnk") {
            let real = PathBuf::from(&key.0);
            let rk = pin_key(&wide(&real.to_string_lossy()));
            if real.is_file() && !rk.0.is_empty() && !gone.contains(&key_line(&rk)) {
                out.push((rk, real));
            }
            continue;
        }
        // a readable, stable file name: the exe's name (or the app id's) plus a hash of the whole key
        let base = key.0.strip_prefix("aumid:").unwrap_or_else(|| std::path::Path::new(&key.0).file_stem().and_then(|s| s.to_str()).unwrap_or(""));
        let stem: String = base.chars().map(|c| if c.is_alphanumeric() || "._-".contains(c) { c } else { '_' }).take(40).collect();
        let h = key_line(&key).bytes().fold(5381u32, |h, c| h.wrapping_mul(33) ^ c as u32);
        let file = dir.join(format!("{stem}-{h:08x}.lnk"));
        if std::fs::copy(&tmp, &file).is_ok() {
            out.push((key, file));
        }
    }
    let _ = std::fs::remove_file(tmp);
    out
}

/// Pinned apps (the .lnk files Windows keeps for the taskbar) with their icons and target exe.
unsafe fn load_pins() {
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))).collect();
    files.sort();
    files.sort_by_key(|f| std::cmp::Reverse(lnk_uses(f))); // most used first (stable: ties stay alphabetical)
    // the Windows taskbar's own order (#90) and the pins that have no file in the folder (#93)
    let fav = taskband_links();
    let key_of = |f: &PathBuf| pin_key(&wide(&f.to_string_lossy()));
    let mut keys: Vec<_> = files.iter().map(key_of).collect();
    for (k, f) in &fav {
        if !keys.contains(k) {
            keys.push(k.clone());
            files.push(f.clone());
        }
    }
    let at: HashMap<PathBuf, usize> = files.iter().cloned().zip(&keys).map(|(f, k)| (f, fav.iter().position(|(fk, _)| fk == k).unwrap_or(usize::MAX))).collect();
    files.sort_by_key(|f| at[f]); // stable: pins the taskbar does not list keep the most-used order, after the listed ones
    // an order the user set (Move left / right) wins; pins not in it keep the order above, after the listed ones
    let order: Vec<String> = std::fs::read_to_string(pin_order_file()).unwrap_or_default().lines().map(|l| l.to_lowercase()).collect();
    files.sort_by_key(|f| order.iter().position(|n| *n == f.file_name().unwrap_or_default().to_string_lossy().to_lowercase()).unwrap_or(usize::MAX));
    for f in files {
        let lnk = wide(&f.to_string_lossy());
        let target = lnk_target(&lnk);
        let target = fix_msix_pin(&lnk, &target).unwrap_or(target);
        let icon = lnk_icon(&lnk, &target);
        let args = lnk_args(&lnk);
        let aumid = lnk_aumid(&lnk).to_lowercase();
        PINS.with_borrow_mut(|p| p.push(Pin { lnk, target, args, aumid, icon }));
    }
    // once: a File Explorer button for the installed file manager (the marker keeps an unpinned one gone)
    let marker = appdata_file("topbar-explorer-pin.txt");
    let rx = std::env::var_os("ProgramFiles").map(|pf| PathBuf::from(pf).join(r"rust-explorer\rust-explorer.exe"));
    if let Some(rx) = rx.filter(|rx| rx.is_file() && !marker.exists()) {
        pin_exe(&rx.to_string_lossy(), "");
        let _ = std::fs::write(marker, "1");
    }
}

/// The exe the File Explorer pin stands for (lower-case): its icon location, "%windir%\explorer.exe".
fn file_explorer_exe() -> String {
    expand_env(r"%windir%\explorer.exe").to_lowercase()
}

/// The windows of RustShell's file manager belong to the File Explorer pin when there is one: that pin is what the user clicks
/// to open "Explorer" here, and only windows of explorer.exe matched it, so its button never showed them (a minimized
/// window looked gone and the click started a second one). Without such a pin they keep their own exe's button.
fn as_pinned_exe(exe: &str, explorer: &str, explorer_pinned: bool) -> String {
    if explorer_pinned && exe.ends_with(r"\rust-explorer\rust-explorer.exe") { explorer.to_string() } else { exe.to_string() }
}

/// `...\app-1.0.9001\discord.exe` without the version folder: Squirrel apps (Discord, Slack...) move on every update.
fn unversioned(exe: &str) -> String {
    exe.split('\\').filter(|p| !p.strip_prefix("app-").is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))).collect::<Vec<_>>().join(r"\")
}

/// A window of `exe` (with AppUserModelID `id`) belongs to a pin of another exe (#198): the same AppUserModelID, a pin of
/// Squirrel's launcher (`Update.exe --processStart App.exe`) or of an older version folder. All lower-case but `args`.
fn pin_of_other_exe(target: &str, args: &str, aumid: &str, exe: &str, id: &str) -> bool {
    if !aumid.is_empty() && aumid == id {
        return true;
    }
    let args = args.to_lowercase();
    if let (Some(dir), Some(at)) = (target.strip_suffix(r"\update.exe"), args.find("--processstart")) {
        let name = args[at + "--processstart".len()..].trim_start_matches(['=', ' ', '"']).split(['"', ' ']).next().unwrap_or("");
        return !name.is_empty() && exe.strip_prefix(dir).is_some_and(|r| r.starts_with('\\') && r.rsplit('\\').next() == Some(name));
    }
    !exe.is_empty() && unversioned(target) == unversioned(exe)
}

fn refresh_buttons() {
    let mut wins: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut wins as *mut _ as LPARAM) };
    let mut btns = vec![Btn { pin: None, wins: vec![], icon: null_mut() }];
    PINS.with_borrow(|pins| btns.extend((0..pins.len()).map(|i| Btn { pin: Some(i), wins: vec![], icon: null_mut() })));
    let mut loose: Vec<HWND> = Vec::new();
    let explorer = file_explorer_exe();
    let explorer_pinned = PINS.with_borrow(|p| p.iter().any(|p| p.target == explorer));
    for w in wins {
        let exe = unsafe { exe_of(w) };
        let exe = as_pinned_exe(&exe, &explorer, explorer_pinned);
        // pins of one exe (two browser profiles, #132) tell their windows apart by AppUserModelID; a pin or window without one
        // takes any window of its exe
        let pin = PINS.with_borrow(|p| {
            let mine: Vec<usize> = (0..p.len()).filter(|&i| !p[i].target.is_empty() && p[i].target == exe).collect();
            let id = unsafe { win_meta(w).0 };
            if mine.is_empty() {
                return (0..p.len()).find(|&i| pin_of_other_exe(&p[i].target, &p[i].args, &p[i].aumid, &exe, &id));
            }
            mine.iter().copied().find(|&i| !id.is_empty() && p[i].aumid == id).or_else(|| mine.iter().copied().find(|&i| id.is_empty() || p[i].aumid.is_empty()))
        });
        match pin {
            Some(i) => btns[1 + i].wins.push(w),
            None => loose.push(w),
        }
    }
    // EnumWindows lists by z-order, so clicking a window would jump its button to the front: keep the order they first appeared in
    let mut keys: Vec<String> = vec![String::new(); btns.len()]; // keys[i] belongs to btns[i]; "" matches nothing
    ORDER.with_borrow_mut(|o| {
        o.retain(|w| loose.contains(w));
        o.extend(loose.iter().filter(|w| !o.contains(w)).copied().collect::<Vec<_>>());
        for &w in o.iter() {
            // windows of one app share a button (a click then offers the list); generic hosts (Store apps, java...) stay apart (#90)
            // the window's own AppUserModelID is part of the key: a web app installed from Brave runs as brave.exe too (#118, #117)
            let exe = unsafe { exe_of(w) };
            let key = format!("{exe}|{}", unsafe { win_meta(w).0 });
            let same = (!exe.is_empty() && !is_host(&exe)).then(|| keys.iter().position(|k| *k == key)).flatten();
            match same {
                Some(i) => btns[i].wins.push(w),
                None => {
                    btns.push(Btn { pin: None, wins: vec![w], icon: unsafe { win_meta(w).1 } });
                    keys.push(key);
                }
            }
        }
    });
    let keys: Vec<DragButton> = btns.iter().skip(1).filter_map(key_for_button).collect();
    BUTTON_ORDER.with_borrow_mut(|order| {
        order.retain(|key| keys.contains(key));
        for key in &keys { if !order.contains(key) { order.push(key.clone()); } }
        // the pinned apps keep the head of the row and the ones that are only running follow them, so the dock reads as two
        // groups; inside each group the saved order stands
        btns[1..].sort_by_key(|b| (b.pin.is_none(), key_for_button(b).and_then(|key| order.iter().position(|x| *x == key)).unwrap_or(usize::MAX)));
    });
    BTNS.set(btns);
}

thread_local! {
    // hwnd -> (pid, when read, AppUserModelID, icon): the AUMID is a COM call and a host app's icon up to two 40 ms
    // WM_GETICON round trips, too much for every refresh; re-read after META_TTL (apps set both shortly after start)
    static META: RefCell<HashMap<usize, (u32, u64, String, HICON)>> = RefCell::new(HashMap::new());
}
const META_TTL: u64 = 4000;

unsafe fn win_meta(w: HWND) -> (String, HICON) {
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    let now = now_ms();
    if let Some(v) = META.with_borrow(|m| m.get(&(w as usize)).filter(|e| e.0 == pid && now.saturating_sub(e.1) < META_TTL).map(|e| (e.2.clone(), e.3))) {
        return v;
    }
    let v = (win_aumid(w), win_icon(w));
    META.with_borrow_mut(|m| {
        if m.len() > 512 {
            m.clear(); // closed windows never leave on their own
        }
        m.insert(w as usize, (pid, now, v.0.clone(), v.1));
    });
    v
}

/// A minimized window that Windows left as a caption stub on the desktop (it sits at the bottom left with its restore /
/// maximize / close buttons) goes off screen, as explorer's taskbar would have done. Restoring it is unaffected.
unsafe fn hide_stub(w: HWND) {
    let mut r: RECT = zeroed();
    if IsIconic(w) != 0 && GetWindowRect(w, &mut r) != 0 && r.left > -30000 {
        SetWindowPos(w, null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn refresh() {
    refresh_windows();
    refresh_status();
}

/// The buttons: on window events (win_event) and every few seconds as a safety net.
fn refresh_windows() {
    refresh_buttons();
    BTNS.with_borrow(|b| b.iter().flat_map(|b| &b.wins).for_each(|&w| unsafe { hide_stub(w); fit_normal(w); fit_restored(w); fit_screen_sized(w) }));
    // the macOS bar is exactly as wide as its row: a window opening or closing, a pin, a tray icon or a wider menu title
    // changes how much the row needs, so the strip takes its new width at once instead of after the next display change
    unsafe {
        let bar = BAR.load(Relaxed) as HWND;
        if !bar.is_null() && style().mac_like() && !vert() && !dock() && want_w(sc(36)) as isize != BAR_WANT.load(Relaxed) {
            place(bar);
        }
    }
}

/// Everything polled once a second: battery, volume, wifi, explorer, dead tray icons.
fn refresh_status() {
    let n = TICK.get();
    TICK.set(n + 1);
    unsafe {
        let mut p: SYSTEM_POWER_STATUS = zeroed();
        let ok = GetSystemPowerStatus(&mut p) != 0 && p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100;
        BAT.set(if ok { (p.BatteryLifePercent as i32, p.ACLineStatus == 1) } else { (-1, false) });
        read_volume();
        let up = !find_other("Shell_TrayWnd").is_null();
        if EXPLORER_UP.swap(up, Relaxed) && !up {
            place(BAR.load(Relaxed) as HWND); // Explorer (started for Settings) is gone and took the reserved strip with it
            // icons that apps put into Explorer's (hidden) tray went with it: ask every app to register again, now with us.
            // The empty-tray check below misses this when some icons already reached the bar.
            announce();
        }
        if TAPPS.with_borrow(|t| t.is_empty()) && n % 4 == 2 {
            announce(); // no icons yet (apps started before us, or explorer restarted): ask them to register again
        }
        if n % 3 == 0 {
            read_wifi();
        }
    }
    unsafe {
        // icons of apps that died without NIM_DELETE
        TAPPS.with_borrow_mut(|t| {
            t.retain(|x| {
                let alive = IsWindow(x.hwnd) != 0;
                if !alive {
                    DestroyIcon(x.icon);
                }
                alive
            })
        });
        // explorer re-raises its own Shell_TrayWnd now and then; ours must stay in front so apps keep finding it first
        SetWindowPos(HOST.get(), HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

// ---------- layout / hit-testing ----------

// ---------- Restart and Shut down on the bar (#173): one pill between the system group and the clock ----------

/// The buttons of the pill; none when switched off in the bar's settings (#208), and the pill takes no room then. The
/// switch itself lives in the shared style store: Settings shows it too, and it is read on every paint.
fn power_keys() -> &'static [i32] {
    if rustshell_common::style::power_buttons() { &[POW_R, POW_S] } else { &[] }
}

/// Restart or shut down after a confirmation, so a stray click does not end the session.
unsafe fn power_click(key: i32) {
    if DLG_OPEN.get() {
        return; // the card is already up: the bar keeps pumping messages behind it, so the pill can be pressed again
    }
    let (title, body, glyph, ok) = if key == POW_R {
        (
            t!("Перезагрузить компьютер?", "Restart the computer?", ja: "コンピューターを再起動しますか?", pt: "Reiniciar o computador?", zh: "要重启计算机吗？").to_string(),
            t!("Несохранённые изменения будут потеряны.", "Unsaved changes will be lost.", ja: "保存されていない変更は失われます。", pt: "Alterações não salvas serão perdidas.", zh: "未保存的更改将丢失。").to_string(),
            "\u{E777}",
            t!("Перезагрузка", "Restart", ja: "再起動", pt: "Reiniciar", zh: "重启").to_string(),
        )
    } else {
        (
            t!("Выключить компьютер?", "Shut down the computer?", ja: "コンピューターをシャットダウンしますか?", pt: "Desligar o computador?", zh: "要关闭计算机吗？").to_string(),
            t!("Несохранённые изменения будут потеряны.", "Unsaved changes will be lost.", ja: "保存されていない変更は失われます。", pt: "Alterações não salvas serão perdidas.", zh: "未保存的更改将丢失。").to_string(),
            "\u{E7E8}",
            t!("Завершение работы", "Shut down", ja: "シャットダウン", pt: "Desligar", zh: "关机").to_string(),
        )
    };
    if power_confirm(&title, &body, glyph, &ok) {
        power_now(if key == POW_R { "/r" } else { "/s" });
    }
}

/// Runs the system's own power tool. The full path comes first: a bar started by a shell with a shortened PATH leaves the
/// bare name unresolved, and `/f` keeps the promise the card just made ("unsaved changes will be lost") - an app that
/// refuses to close would otherwise hold the shutdown back and the button would look like it did nothing. A launch that
/// still fails says so in the dock log instead of staying silent.
unsafe fn power_now(arg: &str) {
    use std::path::PathBuf;
    let exe = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("shutdown.exe"))
        .filter(|p| p.is_file());
    let mut cmd = match &exe {
        Some(p) => Command::new(p),
        None => Command::new("shutdown.exe"),
    };
    if let Err(e) = cmd.args([arg, "/f", "/t", "0"]).creation_flags(NO_WINDOW).spawn() {
        dockbar::note(&format!("power {arg} failed: {e}"));
    }
}

// ---------- the power confirmation card ----------
// A message box wears the frame Windows had two decades ago, not this bar's colours; the confirmation is drawn here
// instead: a rounded card in the current style, a tinted power badge, two buttons with hover and pressed states, and a
// short fade-in. Enter / Space confirm, Esc or a click outside cancels; the pointer and the keyboard both work.

struct DlgText {
    title: String,
    body: String,
    glyph: &'static str,
    ok: String,
    cancel: String,
}

thread_local! {
    static DLG_TEXT: RefCell<Option<DlgText>> = const { RefCell::new(None) };
    static DLG_HOT: Cell<i32> = const { Cell::new(0) }; // 2 = confirm, 1 = cancel, 0 = none
    static DLG_DOWN: Cell<i32> = const { Cell::new(0) }; // the button the press went down on
    static DLG_YES: Cell<bool> = const { Cell::new(false) };
    static DLG_FINAL: Cell<bool> = const { Cell::new(false) }; // the first answer is the only one that counts
    static DLG_SHOWN_AT: Cell<u64> = const { Cell::new(0) };
    static DLG_OPEN: Cell<bool> = const { Cell::new(false) };
}

const DLG_W: i32 = 404;
const DLG_H: i32 = 176;

/// The two buttons: cancel to the left of the confirm button, both at the bottom right of the card.
unsafe fn dlg_buttons(cr: RECT) -> (RECT, RECT) {
    let (p, bh) = (sc(24), sc(32));
    let top = cr.bottom - p - bh;
    let ok = RECT { left: cr.right - p - sc(96), top, right: cr.right - p, bottom: top + bh };
    let cancel = RECT { left: ok.left - sc(10) - sc(84), top, right: ok.left - sc(10), bottom: top + bh };
    (cancel, ok)
}

unsafe fn dlg_hit(hw: HWND, x: i32, y: i32) -> i32 {
    let mut cr: RECT = zeroed();
    GetClientRect(hw, &mut cr);
    let (cancel, ok) = dlg_buttons(cr);
    let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if inside(ok) {
        2
    } else if inside(cancel) {
        1
    } else {
        0
    }
}

unsafe fn dlg_paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hw, &mut cr);
    let dc = wdc;
    SetBkMode(dc, TRANSPARENT as i32);
    let Some((title, body, glyph, ok, cancel)) = DLG_TEXT.with_borrow(|t| {
        t.as_ref().map(|t| (t.title.clone(), t.body.clone(), t.glyph, t.ok.clone(), t.cancel.clone()))
    }) else {
        return;
    };

    // the card: a hairline in the style's line colour, one raised surface inside it
    fill(dc, cr, pal().line, sc(24));
    fill(dc, RECT { left: sc(1), top: sc(1), right: cr.right - sc(1), bottom: cr.bottom - sc(1) }, card(), sc(23));

    let p = sc(24);
    let d = sc(44);
    let badge = RECT { left: p, top: p, right: p + d, bottom: p + d };
    fill(dc, badge, mix(card(), pal().accent, 0.16), d);

    let (face, gface) = (wide(ui_face()), wide(rustshell_common::style::icon_face()));
    let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let (f_glyph, f_title, f_body, f_btn) = (font(&gface, 20, 400), font(&face, 15, 600), font(&face, 12, 400), font(&face, 13, 500));

    SelectObject(dc, f_glyph);
    text(dc, glyph, badge, pal().accent, DT_CENTER);

    // title and the line under it, both right of the badge
    let (tx, tr) = (p + d + sc(16), cr.right - p);
    SelectObject(dc, f_title);
    text(dc, &title, RECT { left: tx, top: p - sc(1), right: tr, bottom: p + sc(23) }, pal().text, DT_LEFT);
    SelectObject(dc, f_body);
    text(dc, &body, RECT { left: tx, top: p + sc(25), right: tr, bottom: p + sc(49) }, pal().dim, DT_LEFT);

    // the buttons: the confirm one in the accent, the cancel one a quiet surface
    let (cancel_rc, ok_rc) = dlg_buttons(cr);
    let (hot, down) = (DLG_HOT.get(), DLG_DOWN.get());
    let white = rgb(255, 255, 255);
    let ok_c = if down == 2 { mix(pal().accent, 0, 0.18) } else if hot == 2 { mix(pal().accent, white, 0.10) } else { pal().accent };
    let no_c = if down == 1 { mix(card(), pal().text, 0.18) } else if hot == 1 { mix(card(), pal().text, 0.12) } else { mix(card(), pal().text, 0.06) };
    fill(dc, ok_rc, ok_c, sc(16));
    fill(dc, cancel_rc, no_c, sc(16));
    SelectObject(dc, f_btn);
    text(dc, &ok, ok_rc, on_accent(), DT_CENTER);
    text(dc, &cancel, cancel_rc, pal().text, DT_CENTER);

    [f_glyph, f_title, f_body, f_btn].iter().for_each(|&f| {
        DeleteObject(f);
    });
    EndPaint(hw, &ps);
}

unsafe fn dlg_answer(hw: HWND, yes: bool) {
    // The card's own destruction sends WM_ACTIVATE(WA_INACTIVE), which the "clicked somewhere else" guard reads as a
    // cancel and answers a second time - that overwrote a confirmed "shut down" with false, and the button looked dead.
    if DLG_FINAL.replace(true) {
        return;
    }
    DLG_YES.set(yes);
    DestroyWindow(hw);
}

/// True when the window that holds the foreground belongs to the bar (the bar, a flyout, a ghost left by a fade). The card
/// must not read the bar's own windows taking the focus back while a flyout closes as "the user clicked somewhere else".
unsafe fn dlg_ours() -> bool {
    let mut cls = [0u16; 64];
    let n = GetClassNameW(GetForegroundWindow(), cls.as_mut_ptr(), 64).max(0) as usize;
    String::from_utf16_lossy(&cls[..n]).starts_with("topbar")
}

unsafe extern "system" fn dlg_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16 & 0xffff) as i16 as i32);
    match msg {
        WM_PAINT => {
            dlg_paint(hw);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let hot = dlg_hit(hw, x, y);
            if hot != DLG_HOT.get() {
                DLG_HOT.set(hot);
                InvalidateRect(hw, null(), 0);
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hw, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            0
        }
        WM_MOUSELEAVE => {
            if DLG_HOT.replace(0) != 0 {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            DLG_DOWN.set(dlg_hit(hw, x, y));
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let (hit, down) = (dlg_hit(hw, x, y), DLG_DOWN.replace(0));
            if hit != 0 && hit == down {
                dlg_answer(hw, hit == 2);
            } else {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            match wp as u16 {
                v if v == VK_ESCAPE as u16 => dlg_answer(hw, false),
                v if v == VK_RETURN as u16 || v == VK_SPACE as u16 => dlg_answer(hw, true),
                v if v == VK_TAB as u16 => {
                    DLG_HOT.set(if DLG_HOT.get() == 2 { 1 } else { 2 });
                    InvalidateRect(hw, null(), 0);
                }
                _ => {}
            }
            0
        }
        // a click anywhere else, or Alt+Tab: the dialog was not meant
        WM_ACTIVATE if (wp & 0xffff) == 0 && now_ms().saturating_sub(DLG_SHOWN_AT.get()) > 250 && !dlg_ours() => {
            dlg_answer(hw, false);
            0
        }
        WM_TIMER if wp == 1 => {
            let t = ((now_ms().saturating_sub(DLG_SHOWN_AT.get())) as f32 / 130.0).min(1.0);
            SetLayeredWindowAttributes(hw, 0, (ease(t) * 255.0) as u8, LWA_ALPHA);
            if t >= 1.0 {
                KillTimer(hw, 1);
            }
            0
        }
        WM_CLOSE => {
            dlg_answer(hw, false);
            0
        }
        WM_DESTROY => {
            DLG_TEXT.with_borrow_mut(|t| *t = None); // the plain-code title/body live until the window is gone
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

/// Shows the card over the middle of the bar's screen and waits for it: true = the user confirmed.
unsafe fn power_confirm(title: &str, body: &str, glyph: &'static str, ok: &str) -> bool {
    let hi = GetModuleHandleW(null());
    let class = wide("topbar_confirm");
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(dlg_proc),
        hInstance: hi,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    RegisterClassW(&wc); // already registered: returns 0 and keeps the first one, which is the same proc
    let cancel = t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消").to_string();
    DLG_TEXT.with_borrow_mut(|t| {
        *t = Some(DlgText { title: title.to_string(), body: body.to_string(), glyph, ok: ok.to_string(), cancel })
    });
    DLG_HOT.set(0);
    DLG_DOWN.set(0);
    DLG_YES.set(false);
    DLG_FINAL.set(false);
    DLG_OPEN.set(true);
    let (w, h) = (sc(DLG_W), sc(DLG_H));
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(BAR.load(Relaxed) as HWND, MONITOR_DEFAULTTONEAREST), &mut mi);
    let x = mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - w) / 2;
    let y = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - h) / 2 - sc(48);
    let hw = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, class.as_ptr(), null(), WS_POPUP, x, y, w, h, null_mut(), null_mut(), hi, null());
    if hw.is_null() {
        DLG_OPEN.set(false);
        return false;
    }
    SetLayeredWindowAttributes(hw, 0, 0, LWA_ALPHA); // starts invisible, the timer fades it in
    SetWindowRgn(hw, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(24), sc(24)), 1);
    DLG_SHOWN_AT.set(now_ms());
    ShowWindow(hw, SW_SHOW);
    force_fg(hw);
    SetForegroundWindow(hw);
    SetFocus(hw);
    SetTimer(hw, 1, 15, None);
    // a private loop: the bar keeps ticking behind the card, and this returns when the card is gone
    let mut m: MSG = zeroed();
    while !hw.is_null() && IsWindow(hw) != 0 {
        let r = GetMessageW(&mut m, null_mut(), 0, 0);
        if r <= 0 {
            if r == 0 {
                PostQuitMessage(0); // the bar asked to quit: it must still see its own WM_QUIT
            }
            break;
        }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    let yes = DLG_YES.get();
    DLG_OPEN.set(false);
    yes
}

/// Draws the power buttons; `cell(start, len)` is the button's rectangle along the bar.
unsafe fn paint_power(dc: HDC, l: &Layout, hot: i32, f_glyph: HFONT, cell: impl Fn(i32, i32) -> RECT) {
    let pill = cell(l.power.0, l.power.1 - l.power.0);
    fill(dc, pill, mix(pal().bg, pal().hover, 0.6), lozenge(pill));
    SelectObject(dc, f_glyph);
    for (i, &k) in power_keys().iter().enumerate() {
        let rc = cell(l.power.0 + i as i32 * sc(32), sc(32));
        glow(dc, k, hot == k, rc, mix(pal().bg, pal().hover, 0.6), mix(pal().hover, pal().accent, 0.35), sc(8));
        text(dc, if k == POW_R { "\u{E777}" } else { "\u{E7E8}" }, rc, pal().text, DT_CENTER);
    }
}

struct Layout {
    start_x: i32, // Start (Windows) button: far left corner when start_left is on, or in the main group
    x0: i32,      // first slot of the main group: Search, Task View, then Start (unless start_left) and apps
    bw: i32,
    gap: i32,
    // The boxes Search and Task View are given. An app button's slot is wide — the icon stands in the middle of it — and a row
    // of those put the three icons further apart than the menu titles beside them; where the titles follow the icons (the macOS
    // bar) these two boxes are cut down to the glyph and the air a title gets, so the whole left run reads as one row.
    lead_w: i32,
    lead_gap: i32,
    power: (i32, i32),
    apps: (i32, i32),
    sys: (i32, i32),
    wid: (i32, i32), // the mods' widgets, between the tray icons and the system group
    clock: (i32, i32),
    menu: (i32, i32), // the macOS menu titles, right of Start: (left, right), empty when they are not shown
}

impl Layout {
    fn btn_pos(&self, i: i32) -> i32 {
        if i == 0 {
            self.start_x
        } else {
            let sl = i18n::style::start_left();
            let lead = if sl { LEAD - 1 } else { LEAD };
            let x = self.x0 + (i + lead) * (self.bw + self.gap);
            // start_left: Start takes the corner, Search and Task View follow it, and the menu titles stand between
            // Task View and the first app button (as right of the Apple logo on a Mac)
            if sl && self.menu.1 > self.menu.0 && self.menu.0 > 0 {
                x + (self.menu.1 - self.menu.0) + self.gap
            } else {
                x
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum DragButton { Pin(Vec<u16>), Window(isize) }
struct ButtonDrag { button: DragButton, start_x: i32, start_y: i32, moved: bool }
thread_local! { static BUTTON_DRAG: RefCell<Option<ButtonDrag>> = const { RefCell::new(None) }; }

fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to { return false; }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

fn button_key(index: i32) -> Option<DragButton> {
    if index < 1 { return None; }
    BTNS.with_borrow(|b| b.get(index as usize).and_then(key_for_button))
}

fn key_for_button(button: &Btn) -> Option<DragButton> {
    match button.pin {
        Some(i) => PINS.with_borrow(|pins| pins.get(i).map(|p| DragButton::Pin(p.lnk.clone()))),
        None => button.wins.first().map(|w| DragButton::Window(*w as isize)),
    }
}

fn save_button_order() {
    BUTTON_ORDER.with_borrow(|order| {
        let pins = order.iter().filter_map(|key| match key { DragButton::Pin(path) => Some(std::path::Path::new(&wstr_of(path)).file_name().unwrap_or_default().to_string_lossy().into_owned()), _ => None }).collect::<Vec<_>>().join("\n");
        let _ = std::fs::write(appdata_file("topbar-pin-order.txt"), pins);
    });
}

fn reorder_buttons(from: DragButton, to: DragButton) {
    let changed = BUTTON_ORDER.with_borrow_mut(|order| {
        if let (Some(from), Some(to)) = (order.iter().position(|x| *x == from), order.iter().position(|x| *x == to)) {
            move_item(order, from, to)
        } else {
            false
        }
    });
    if changed {
        let pins: Vec<Vec<u16>> = BUTTON_ORDER.with_borrow(|order| order.iter().filter_map(|key| match key { DragButton::Pin(path) => Some(path.clone()), _ => None }).collect());
        PINS.with_borrow_mut(|items| items.sort_by_key(|item| pins.iter().position(|p| *p == item.lnk).unwrap_or(usize::MAX)));
        refresh_buttons();
    }
}

unsafe fn drag_target(hwnd: HWND, x: i32, y: i32) -> Option<DragButton> {
    let mut rect: RECT = zeroed();
    GetClientRect(hwnd, &mut rect);
    let (axis, length) = if vert() { (y, rect.bottom) } else { (x, rect.right) };
    let layout = layout(length);
    let count = if dockbar::wanted() { 1 } else { shown_n().max(0) };
    let lead = if i18n::style::start_left() { LEAD - 1 } else { LEAD }; // the same slots as Layout::btn_pos
    drag_slot(axis, layout.x0, layout.bw, layout.gap, count, layout.apps.0, lead).and_then(button_key)
}

/// The button under `axis`: button i sits in slot i + `lead` from x0 (Layout::btn_pos); Start (0) is never a target.
fn drag_slot(axis: i32, x0: i32, bw: i32, gap: i32, count: i32, apps_left: i32, lead: i32) -> Option<i32> {
    if count <= 1 || bw <= 0 || gap < 0 || axis < x0 || axis >= apps_left { return None; }
    Some(((axis - x0 + gap / 2) / (bw + gap) - lead).clamp(1, count - 1))
}

fn layout(w: i32) -> Layout {
    let gap = sc(4);
    let clock = (w - end_pad() - clock_w(), w - end_pad());
    let power = (clock.0 - sc(4) - sc(32) * power_keys().len() as i32, clock.0 - sc(4));
    let sys = (power.0 - sc(4) - sys_w(), power.0 - sc(4));
    let wid = (sys.0 - widgets::width(), sys.0);
    let apps = (wid.0 - sc(24) * tray_count() as i32, wid.0);
    let margin = (w - apps.0) + sc(8); // keep the button group centered and clear of both sides
    let sl = i18n::style::start_left();
    // the macOS dock below carries the app buttons: the bar keeps Start, search and Task View
    let shown = if dockbar::wanted() { 1 } else { shown_n() };
    // when the row cannot hold every button, one of its places becomes the "more" chip (see `shown_n`)
    let chip = i32::from(!dockbar::wanted() && shown < BTNS.with_borrow(|b| b.len()) as i32);
    let btns_len = shown + chip;
    let total_n = btns_len + LEAD; // + the search and Task View slots
    // a macOS bar hands the group the room it really has — from the left end to the tray icons, less the menu titles and a
    // margin each side — so its buttons grow with the strip instead of staying thumbnail-sized in a wide bar. (The other styles
    // keep the older, deliberately conservative estimate they were tuned with.)
    let menu_w = if menubar::wanted() && !appmenu::anchored() { menubar::width() } else { 0 };
    // A window that handed its title bar over stands its title and its own three buttons in the middle of the bar (see
    // `appmenu`): the app button group keeps to the room left of that block, so nothing it holds can ever land on the
    // window's buttons. `band` is where that room ends — the tray side itself when there is no such window.
    let head = head_need();
    // the rule between the window's menus and its title stands inside that block's left end, so the buttons stop short of it
    let band = if head > 0 { ((w - head) / 2 - appmenu::head_lead() - sc(8)).max(sc(8)) } else { apps.0 };
    let bw = if style().mac_like() && !vert() {
        let avail = (band - sc(8) - menu_w - end_pad()).max(0);
        (((avail + gap) / total_n.max(1)) - gap).clamp(sc(16), sc(44 + BAR_D[bar_class()]))
    } else {
        let span = if head > 0 { (band - end_pad()).max(0) } else { w - 2 * margin };
        (((span + gap) / total_n.max(1)) - gap).clamp(sc(16), sc(44 + BAR_D[bar_class()]))
    };
    let group_n = total_n - i32::from(sl);
    // Search's and Task View's boxes: a menu title's own air on each side of the glyph where the titles follow them, an app
    // button's full slot everywhere else
    // only the bar that keeps to Start, Search, Task View and the titles: the buttons it would otherwise hold are placed by an
    // app slot's own pitch, and would be shoved under the titles by a narrower lead run
    let tight = style().mac_like() && !vert() && menu_w > 0 && dockbar::wanted();
    let (lead_w, lead_gap) = if tight { (sc(24), sc(9)) } else { (bw, gap) };
    // The two lead boxes and the air between them; and the air between Start and the first of them. A button's slot already
    // leaves its icon a wide padding on either side, so the tight run needs none of its own before Search — with the usual
    // gap there the logo and the magnifier stood twice as far apart as the titles beside them.
    let lead_run = if tight { LEAD * lead_w + (LEAD - 1) * lead_gap } else { LEAD * (bw + gap) };
    let lead_head = if tight { -sc(5) } else { gap }; // a button's slot pads its icon so widely that the run needs a negative air
                                                      // in front of Search to stand as close as the titles
    // centred in what the bar actually has to offer: everything left of the tray icons. Centring on the full width put the
    // group a tray-width too far right, with a wide gap on the left and none before the clock; and the row is measured with
    // every button it holds (open windows included), or the extra ones hang out to the right and it still looks off-centre.
    let free_l = if sl { end_pad() + bw + gap } else { 0 };
    let free_w = (band - free_l).max(0);
    // with Start in the corner the menu titles stand inside the run, between Task View and the first app button (see
    // Layout::btn_pos), so they take up room the centring has to allow for — or the last buttons run into the tray
    let menu_run = if sl && menu_w > 0 { menu_w + gap } else { 0 };
    let gw = group_n * (bw + gap) - gap + menu_run;
    let right_limit = if head > 0 { band - gw } else { w - margin - gw }; // never so far right that the buttons run into the tray
    let centered = free_l + (free_w - gw).max(0) / 2;
    let (start_left_x, left_min) = if sl {
        let sx = end_pad();
        (sx, sx + bw + lead_head)
    } else {
        (0, end_pad())
    };
    let x0 = if i18n::style::align_left() || dockbar::wanted() { 0 } else { centered }.min(right_limit).max(left_min); // clear of Start when it is pinned left
    let start_x = if sl { start_left_x } else { x0 + lead_run + lead_head };
    // the macOS menu titles stand right after Start, as on a Mac (they take no slot: they are text, not buttons); with
    // Start pinned in the corner, Search and Task View stand between the two, so the titles follow them
    let menu_x = if sl { x0 + lead_run + lead_gap } else { start_x + bw + lead_gap };
    // a window that paints its menu row inside itself keeps that row exactly where the app has it: the titles are shown
    // there, and what would stand over them - search, Task View, Start and the pins - steps aside while it is in front
    let aside = -sc(4000);
    let (start_x, x0) = if appmenu::anchored() { (aside, aside) } else { (start_x, x0) };
    let menu = if !menubar::wanted() {
        (0, 0)
    } else if appmenu::anchored() {
        let x = appmenu::row_left();
        (x, x + appmenu::width())
    } else {
        (menu_x, menu_x + menubar::width())
    };
    Layout { start_x, x0, bw, gap, lead_w, lead_gap, power, apps, sys, wid, clock, menu }
}

unsafe fn hit(hwnd: HWND, x: i32, y: i32) -> i32 {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    // a side bar runs the same layout along its height
    let (x, l) = if vert() { (y, layout(r.bottom)) } else { (x, layout(r.right)) };
    let sl = i18n::style::start_left();
    if sl && x < l.start_x + l.bw {
        return 0; // Start reaches all the way to the screen corner
    }
    if x >= l.clock.1 {
        return SHOWDESK;
    }
    if x >= l.clock.0 {
        return CLOCK;
    }
    if x >= l.power.0 {
        return power_keys().get(((x - l.power.0) / sc(32)) as usize).copied().unwrap_or(NONE);
    }
    if x >= l.sys.0 {
        let d = x - l.sys.0;
        let (lw, ww) = (sc(SYS_LANG), sc(SYS_WIFI));
        let n = bt_shown();
        let stride = sc(SYS_BT + SYS_BT_SEP);
        let bt = if n > 0 { n * stride + if BAT.get().0 >= 0 { sc(SYS_BT_SEP) } else { 0 } } else { 0 };
        if d < lw {
            return LANG;
        }
        let d = d - lw;
        if d < ww {
            return WIFI_I;
        }
        let d = d - ww;
        if d < sc(SYS_VOL) {
            return VOL_I;
        }
        let d = d - sc(SYS_VOL);
        if d < bt {
            // one key per device cell, so the tooltip can name the device under the pointer; a hairline belongs to no device
            // and answers the pill itself
            let d = d - sc(SYS_BT_SEP); // past the hairline that opens the run
            if d < 0 {
                return SYS_GRP;
            }
            let i = (d / stride).min(n - 1);
            return if d - i * stride < sc(SYS_BT) { BT_I - i } else { SYS_GRP };
        }
        return if BAT.get().0 >= 0 { BAT_I } else { NONE };
    }
    if x >= l.wid.0 {
        return NONE; // a widget is text only
    }
    if x >= l.apps.0 {
        return TAPP + (x - l.apps.0) / sc(24);
    }
    // the macOS menu titles: text, wider than a button slot
    if x >= l.menu.0 && x < l.menu.1 {
        if let Some(id) = menubar::hit_id(x - l.menu.0) {
            return id;
        }
    }
    // a handed-over window keeps its buttons beside its title, in the middle of the bar
    if let Some(id) = appmenu::hit_buttons(x) {
        return id;
    }
    // search, Task View, then the buttons (Start first unless it is pinned left): each one where it is painted
    let btns = if dockbar::wanted() { 1 } else { shown_n().max(0) };
    for i in 0..btns.max(0) {
        let bx = l.btn_pos(i);
        if x >= bx && x < bx + l.bw {
            return i;
        }
    }
    if let Some(cx0) = more_x(&l) {
        if x >= cx0 && x < cx0 + l.bw {
            return MORE; // the chip standing in for the buttons that did not fit
        }
    }
    let search = l.x0;
    if x >= search && x < search + l.lead_w {
        return SEARCH;
    }
    let tv = l.x0 + l.lead_w + l.lead_gap;
    if x >= tv && x < tv + l.lead_w {
        return TASKVIEW;
    }
    NONE
}

// ---------- animation ----------

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t) as u32
    };
    ch(0) | ch(8) << 8 | ch(16) << 16
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

unsafe fn now_ms() -> u64 {
    GetTickCount64()
}

/// Eased 0..1 hover value of one element: glides toward `on` (1) / off (0) instead of jumping. Sets BUSY while it moves,
/// the painter then schedules another frame.
unsafe fn hv(key: i32, on: bool) -> f32 {
    let now = now_ms();
    let target = if on { 1.0 } else { 0.0 };
    let v = HV.with_borrow_mut(|m| {
        let e = m.entry(key).or_insert((0.0, now));
        let dt = now.saturating_sub(e.1).min(50) as f32; // a long pause must not make the first frame jump
        e.1 = now;
        e.0 = if e.0 < target { (e.0 + dt / 130.0).min(target) } else { (e.0 - dt / 180.0).max(target) };
        e.0
    });
    if v != target {
        BUSY.set(true);
    }
    ease(v)
}

/// Rounded highlight that fades in and out; `from` is the colour it sits on. A click also flashes it in the accent colour.
/// The macOS shape overrides the caller's tile radius with the lozenge its bar uses, so every highlight — a title, an icon, a
/// group of cells, a row in a flyout — is rounded the same way without each call site saying so.
unsafe fn glow(dc: HDC, key: i32, on: bool, r: RECT, from: u32, to: u32, rad: i32) {
    let t = hv(key, on);
    let p = press_t(key);
    if t > 0.01 || p > 0.0 {
        let rad = if style().mac_like() { lozenge(r) } else { rad };
        fill(dc, r, mix(mix(from, to, t), pal().accent, 0.5 * p), rad);
    }
}

/// The highlight under a row of a menu or a flyout: the fading lozenge `glow` draws, inside a hairline of the accent — the
/// chip a selected desktop box wears (`style::hover_chip` is the same recipe for the menus that paint their own items), so
/// every menu in the shell reads as one family. The ring fades in with the face, so a row does not put an outline on the
/// moment the pointer arrives, and a click still flashes the whole chip in the accent.
unsafe fn glow_row(dc: HDC, key: i32, on: bool, r: RECT, from: u32, to: u32, rad: i32) {
    let rad = if style().mac_like() { lozenge(r) } else { rad };
    chip(dc, key, on, r, from, to, rad);
}

/// The same chip at the radius the element is already drawn with, for a panel element that is a card rather than a row: a tile
/// in the control centre is a rounded square of 18, and the lozenge `glow_row` gives a row-height line runs out of it — a 76 px
/// tall pill cut across the tile's own corners, the outline hovering clear of the surface under the pointer instead of on it.
/// Whatever the caller rounded the surface with is the right shape here, so the ring sits on that surface (`glow_tile`).
unsafe fn glow_tile(dc: HDC, key: i32, on: bool, r: RECT, from: u32, to: u32, rad: i32) {
    let rad = rad.min(r.bottom - r.top).min(r.right - r.left).max(2);
    chip(dc, key, on, r, from, to, rad);
}

/// The chip itself: the accent laid down first, the fading face inset one pixel, so the outline and the tint share one arc.
unsafe fn chip(dc: HDC, key: i32, on: bool, r: RECT, from: u32, to: u32, rad: i32) {
    let t = hv(key, on);
    let p = press_t(key);
    if t <= 0.01 && p <= 0.0 {
        return;
    }
    let face = mix(mix(from, to, t), pal().accent, 0.5 * p);
    let edge = mix(from, rustshell_common::style::hover_edge(), t.max(p).min(1.0));
    fill(dc, r, edge, rad);
    fill(dc, RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 }, face, (rad - 2).max(2));
}

thread_local! {
    static PRESS: Cell<(i32, u64)> = const { Cell::new((i32::MIN, 0)) }; // last clicked element and when
    static SEEN: RefCell<HashMap<isize, u64>> = RefCell::new(HashMap::new()); // when each taskbar button first showed
}

/// Marks `key` as just clicked / dropped on: its highlight flashes and its icon squeezes for a moment.
unsafe fn press(key: i32) {
    PRESS.set((key, now_ms()));
}

/// 1.0 right after the click, easing to 0 over 320 ms (keeps the painter running meanwhile).
unsafe fn press_t(key: i32) -> f32 {
    let (k, t0) = PRESS.get();
    let t = now_ms().saturating_sub(t0) as f32 / 320.0;
    if k != key || t >= 1.0 {
        return 0.0;
    }
    BUSY.set(true);
    (1.0 - t) * (1.0 - t)
}

/// 0..1 over 260 ms after a taskbar button first appears: new windows pop in instead of snapping into place.
unsafe fn appear(key: isize) -> f32 {
    let now = now_ms();
    let t0 = SEEN.with_borrow_mut(|m| {
        if m.len() > 512 {
            m.clear(); // shortcut: closed windows are never pruned one by one; a clear only replays the pop-in
        }
        *m.entry(key).or_insert(now)
    });
    let t = now.saturating_sub(t0) as f32 / 260.0;
    if t >= 1.0 {
        return 1.0;
    }
    BUSY.set(true);
    ease(t)
}

/// How far the bar sits below its place: it rises in at start and drops out of the way (and back) when a fullscreen
/// window takes the screen.
fn bar_off() -> i32 {
    ((1.0 - ease(BAR_P.get())) * (bar_h() + dock_gap()) as f32) as i32
}

unsafe fn bar_anim(hwnd: HWND) {
    BAR_T.set(now_ms());
    SetTimer(hwnd, 5, 15, None);
}

unsafe fn bar_step(hwnd: HWND) {
    // hides for a fullscreen game or video, and with "auto-hide" on while the pointer is away (never otherwise: not over the desktop, not in any style)
    // the macOS look hides over a maximized window too: that window fills the screen there, and the bar comes back at the top edge
    let target = if FULLSCREEN.load(Relaxed) || (i18n::style::autohide() && DESK_HIDE.load(Relaxed)) || MAX_HIDE.load(Relaxed) { 0.0 } else { 1.0 };
    let now = now_ms();
    let dt = now.saturating_sub(BAR_T.replace(now)).min(50) as f32;
    let p = BAR_P.get();
    let p = if p < target { (p + dt / 380.0).min(target) } else { (p - dt / 240.0).max(target) };
    BAR_P.set(p);
    let shown = p > 0.0 && IsWindowVisible(hwnd) == 0;
    if shown {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    let (px, py) = bar_pos();
    // on top of the other topmost windows only when it comes back; sliding away must not raise it over a fullscreen game
    SetWindowPos(hwnd, HWND_TOPMOST, px, py, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | if shown { 0 } else { SWP_NOZORDER });
    if p == target {
        KillTimer(hwnd, 5);
        if p == 0.0 {
            ShowWindow(hwnd, SW_HIDE); // not just moved away: a hidden bar cannot cover a game
        }
    }
    // the shade under the bar and the pane that blurs what is behind it are windows of their own, and they kept the place they
    // were last painted at: driven from here, they slide out with the bar and go when it does, instead of leaving a frame of
    // shadow standing at the screen's edge with nothing above it
    // the blur first, the shade last: each pane puts itself right under the bar, so the shade ends up above the blur. The blur
    // pane is a rectangle and DWM frosts the whole of it, pill or no pill — left above the shade, it smeared the shade's ring
    // into a pale band hugging the bar's rounded ends, which is the light seam that read as the shade standing off the bar.
    blur::follow(hwnd);
    shadow::follow(hwnd);
}

/// True when the foreground window covers the whole primary monitor (game, F11 video, presentation).
/// A maximized window does not: the bar's reserved strip keeps it below the bar.
unsafe fn fullscreen_now(bar: HWND) -> bool {
    fg_covers(bar).is_some_and(|m| (m.left, m.top) == (0, 0))
}

/// The monitor the foreground window covers whole, if it covers one.
unsafe fn fg_covers(bar: HWND) -> Option<RECT> {
    let fg = GetForegroundWindow();
    if fg.is_null() || fg == bar || IsWindowVisible(fg) == 0 {
        return None;
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi);
    let m = mi.rcMonitor;
    // A fullscreen game brought back with Alt+Tab gets the foreground while still minimized and only then switches the screen
    // over: if the bar stayed on top then, the game lost fullscreen again. The window that was fullscreen counts as such
    // while it comes back, and so does any Direct3D game Windows itself reports as fullscreen.
    let mut quns = 0;
    if windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut quns) >= 0 && quns == 3 {
        return Some(m); // QUNS_RUNNING_D3D_FULL_SCREEN
    }
    if IsIconic(fg) != 0 {
        return (fg as isize == FS_WND.get()).then_some(m);
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, cls.as_mut_ptr(), 64).max(0) as usize;
    if matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RustExplorer") {
        return None; // the desktop itself is full size (rs-shell's desktop is a rust-explorer window; a file manager is never "fullscreen")
    }
    let mut r: RECT = zeroed();
    GetWindowRect(fg, &mut r);
    if appmenu::holds(fg) {
        return None; // a window that handed its bar over wears exactly this shape: it is no game
    }
    let caption = GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION;
    let fs = covers_monitor(r, m, caption, IsZoomed(fg) != 0);
    if fs {
        FS_WND.set(fg as isize);
    }
    fs.then_some(m)
}

/// A game switching into fullscreen leaves the screen without any foreground window for a moment, again and again until it
/// settles: the bar must not come back in that moment (it would land on top and knock the game out of fullscreen, which then
/// tries again, in a loop). So the bar returns only once fullscreen has been gone for 1.5 s without a break.
unsafe fn fs_settled(now_fs: bool) -> bool {
    if now_fs {
        FS_OFF.set(0);
        return true;
    }
    if !FULLSCREEN.load(Relaxed) {
        return false;
    }
    // the same window back with a frame (video left fullscreen) or gone: no game switching, no wait (#269)
    let w = FS_WND.get() as HWND;
    if !w.is_null() && (IsWindow(w) == 0 || (GetForegroundWindow() == w && IsIconic(w) == 0 && GetWindowLongW(w, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION)) {
        FS_OFF.set(0);
        return false;
    }
    let now = now_ms();
    if FS_OFF.get() == 0 {
        FS_OFF.set(now);
    }
    if now.saturating_sub(FS_OFF.get()) < 1500 {
        return true;
    }
    FS_OFF.set(0);
    false
}

/// A framed maximized window overhangs the monitor by its border and is not fullscreen (#88); but a game in "borderless
/// window" mode that keeps its caption style while sized to the monitor (SDL, GLFW, Dota 2 and others) is. Such a window
/// can sit a pixel past the monitor edge (Minecraft: 1921 wide on a 1920 monitor), so it has to "cover", not "equal".
fn covers_monitor(r: RECT, m: RECT, caption: bool, zoomed: bool) -> bool {
    if caption && zoomed {
        return false; // a framed maximized window: not a game (#88)
    }
    if caption && (r.left < m.left - 1 || r.top < m.top - 1) {
        return false; // its border overhangs: a framed window sized like a maximized one (Firefox after restore, #237)
    }
    r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
}

/// True when no app window is on screen (none open, or all minimized: Win+D): the user is looking at the desktop.
unsafe fn desktop_now() -> bool {
    BTNS.with_borrow(|b| b.iter().flat_map(|b| &b.wins).all(|&w| IsIconic(w) != 0))
}

unsafe fn fs_update(hwnd: HWND) {
    second::sync_if_switched(); // Settings can flip "a bar on every monitor" while the bar runs
    second::update(hwnd);
    let fs = fs_settled(fullscreen_now(hwnd));
    // a fullscreen game keeps the screen: the pointer at the bottom edge does not bring the bar (games park it at the
    // edges all the time); Win opens Start, which brings the bar with it
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // desktop in front: the bar leaves 2 s after the pointer does and comes back at the bottom edge (an open flyout keeps it)
    let now = now_ms();
    let sh = GetSystemMetrics(SM_CYSCREEN);
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let over = if vert() {
        if i18n::style::side() == i18n::style::Side::Left { pt.x <= 0 || (pt.x < bar_h() && BAR_P.get() > 0.0) } else { pt.x >= sw - 1 || (pt.x >= sw - bar_h() && BAR_P.get() > 0.0) }
    } else if at_top() { pt.y <= 0 || (pt.y < bar_h() && BAR_P.get() > 0.0) } else { pt.y >= sh - 1 || (pt.y >= sh - bar_h() - dock_gap() && BAR_P.get() > 0.0) };
    if fs || !(i18n::style::autohide() || desktop_now() || dock_covered()) || fly::any_open() || over {
        DESK_T.set(now);
    }
    let desk = !fs && now.saturating_sub(DESK_T.get()) >= 2000;
    if DESK_HIDE.swap(desk, Relaxed) != desk {
        bar_anim(hwnd);
    }
    // the macOS look: a maximized window fills the screen (the pill reserves no strip), so the bar slides away over it and
    // comes back when the pointer touches the top edge (or a flyout is open)
    let maxed = !fs && style().mac_like() && !vert() && !over && !fly::any_open() && fg_maxed(hwnd);
    if MAX_HIDE.swap(maxed, Relaxed) != maxed {
        bar_anim(hwnd);
    }
    if FULLSCREEN.swap(fs, Relaxed) != fs {
        if fs {
            fly::close_now();
            hide_tip(hwnd);
            thumbs::hide_preview();
        }
        bar_anim(hwnd);
    }
    // the 250 ms watch is only needed while the pointer decides (auto-hide, dock, desktop, bar away); otherwise
    // the foreground event, ABN_FULLSCREENAPP and the 1 s tick call this
    let poll = i18n::style::autohide() || dock() || desktop_now() || DESK_HIDE.load(Relaxed) || FS_OFF.get() != 0 || (style().mac_like() && !vert());
    if FS_POLL.replace(poll) != poll {
        if poll {
            SetTimer(hwnd, 3, 250, None);
        } else {
            KillTimer(hwnd, 3);
        }
    }
}

thread_local! {
    static FS_POLL: Cell<bool> = const { Cell::new(true) }; // timer 3 runs (set in main)
}

/// True when the window in front is a maximized app window (a framed window a user maximized). The macOS look lets such a
/// window fill the screen and takes the bar away over it, so this is what it hides for — our own windows and the desktop never are.
unsafe fn fg_maxed(bar: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.is_null() || fg == bar || IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if pid == std::process::id() {
        return false; // the dock, a flyout, a tip: our own windows are not "the maximized app"
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, cls.as_mut_ptr(), 64).max(0) as usize;
    if matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RustExplorer") {
        return false;
    }
    if IsWindowVisible(fg) != 0 && GetWindowLongW(fg, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
        return false; // a tool palette can be maximized too and is not the screen's only window
    }
    // a window the bar took over lost its maximize bit on the way (it is an ordinary window standing at the work area now):
    // what the bar holds is what tells it apart
    appmenu::holds(fg) || (IsZoomed(fg) != 0 && GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION)
}

/// The dock is in the way of the window in front (one dragged down under it): it hides like over the
/// desktop and comes back when the pointer touches the bottom edge.
unsafe fn dock_covered() -> bool {
    if !dock() {
        return false;
    }
    let fg = GetForegroundWindow();
    // a maximized window never hides the dock (it could stay gone until the window was restored)
    if fg.is_null() || IsIconic(fg) != 0 || IsZoomed(fg) != 0 || fg == BAR.load(Relaxed) as HWND || fly::any_open() {
        return false;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(fg, &mut r);
    let (x, w) = bar_x_w();
    let top = GetSystemMetrics(SM_CYSCREEN) - bar_h() - dock_gap();
    r.bottom > top && r.right > x && r.left < x + w
}

/// A bar that should be on screen but is hidden or off its edge (a late display change at boot) is put back (#287).
unsafe fn keep_in_place(hwnd: HWND) {
    if FULLSCREEN.load(Relaxed) || MAX_HIDE.load(Relaxed) || i18n::style::autohide() {
        return;
    }
    if BAR_P.get() < 1.0 {
        bar_anim(hwnd);
        return;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    let wrong_height = vert() && r.bottom - r.top != GetSystemMetrics(SM_CYSCREEN);
    if IsWindowVisible(hwnd) == 0 || (r.left, r.top) != bar_pos() || wrong_height {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        place(hwnd);
    }
}

thread_local! { static DRAG_OVER: Cell<i32> = const { Cell::new(NONE) }; }

/// Something dragged from another window and held over an app button brings that app forward (#265).
// shortcut: polled by the 1 s tick, so 1-2 s; an OLE drop target if that feels slow
unsafe fn drag_hover(hwnd: HWND) {
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    // our own presses are in BUTTON_DRAG: not a drag from outside
    let held = GetAsyncKeyState(VK_LBUTTON as i32) < 0 && BUTTON_DRAG.with_borrow(|d| d.is_none()) && WindowFromPoint(p) == hwnd;
    let mut h = NONE;
    if held {
        ScreenToClient(hwnd, &mut p);
        h = hit(hwnd, p.x, p.y);
    }
    if DRAG_OVER.replace(h) != h || button_key(h).is_none() { return; }
    let w = BTNS.with_borrow(|b| b.get(h as usize).and_then(|b| b.wins.first().copied()));
    if let Some(w) = w.filter(|&w| GetForegroundWindow() != w) { bring(w); }
}

/// SetForegroundWindow that also works when the request comes from a keyboard hook (we have not "received input" then).
unsafe fn force_fg(hw: HWND) {
    rustshell_common::fg::force(hw);
}

thread_local! {
    // windows topbar itself minimized while maximized: they must come back maximized even if the placement flags lost it (#268)
    static WAS_MAX: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

/// Records that `w` is being minimized from a maximized state, so `bring` returns it maximized.
unsafe fn note_minimize(w: HWND) {
    WAS_MAX.with_borrow_mut(|v| {
        v.retain(|&x| x != w && IsWindow(x) != 0);
        if IsZoomed(w) != 0 {
            v.push(w);
        }
    });
}

/// Switches to a window (Alt+Tab, its button, a preview, a menu). A maximized one comes back maximized in a single step; any
/// other minimized one goes through SwitchToThisWindow, the call Windows' own Alt+Tab makes: it activates and restores in one
/// step. Restoring first and activating after made a fullscreen game get the foreground, lose it to the previous window and
/// get it again; it then gave up on fullscreen (stayed black).
pub(crate) unsafe fn bring(w: HWND) {
    // WPF_RESTORETOMAXIMIZED: the window was maximized before it was minimized, so it must come back maximized.
    const RESTORE_TO_MAX: u32 = 0x0002;
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    let placed = GetWindowPlacement(w, &mut wp) != 0;
    let was_iconic = IsIconic(w) != 0;
    let remembered = WAS_MAX.with_borrow_mut(|v| v.iter().position(|&x| x == w).map(|i| { v.swap_remove(i); }));
    let was_max = was_iconic && (remembered.is_some() || (placed && wp.flags & RESTORE_TO_MAX != 0));
    if was_max && placed {
        // show it maximized straight away: SwitchToThisWindow first restores it, and maximizing after visibly flickers
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            clamp_rect(&mut wp.rcNormalPosition, workspace(mi.rcWork, mi.rcMonitor));
        }
        wp.showCmd = 3; // SW_SHOWMAXIMIZED
        if SetWindowPlacement(w, &wp) == 0 {
            SwitchToThisWindow(w, 1);
        }
    } else if was_iconic {
        SwitchToThisWindow(w, 1);
        if IsIconic(w) != 0 {
            ShowWindow(w, SW_RESTORE);
        }
    }
    if GetForegroundWindow() != w {
        force_fg(w); // the click that called us owns the foreground, so showing it may not have taken it
    }
}

/// Fills `r` (right / bottom exclusive) in colour `c`; `rad` > 0 rounds the corners (rad = corner diameter), anti-aliased
/// through GDI+. Plain GDI for square boxes and when GDI+ is not available.
unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    let rad = if style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        if rad <= 0 {
            FillRect(dc, &r, b);
        } else {
            let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
            SelectObject(dc, ob);
            SelectObject(dc, op);
        }
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): straight edges stay crisp
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

unsafe fn text(dc: HDC, s: &str, mut r: RECT, c: u32, flags: u32) {
    let w = wide(s);
    // An icon is a single glyph from the private use area. Drawn in one of the neutral inks — the text colour, or the two
    // shades of the secondary one an idle icon is given — it takes the icon colour instead (外观 → 图标与符号), so a look can
    // tint its icons apart from its labels. A caller that asks for an accent, a warning red or a hover tint still gets it:
    // the state of an icon stays readable.
    let g = w.first().copied().unwrap_or(0);
    let idle = c == pal().text || c == pal().dim || c == mix(pal().dim, pal().text, 0.5);
    let c = if idle && (0xE000..=0xF8FF).contains(&g) && w.get(1).copied().unwrap_or(0) == 0 { i18n::style::icon_ink() } else { c };
    // On the bar's own sheet a letter is noted so it can ride on what it sits on: on the plate it fades with the plate rather
    // than being pinned opaque, which would ring its strokes with a pale rim. Any other DC is left to the old behaviour.
    let f = glass::current();
    let hold = if f.is_null() { None } else { glass::glyphs_begin(&*f, dc, &w, &r, flags) };
    SetTextColor(dc, c);
    DrawTextW(dc, w.as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    if let Some(g) = hold {
        glass::glyphs_end(&mut *f, g);
    }
}

unsafe fn icon_of(h: HWND) -> HICON {
    for which in [1usize, 2] {
        // ICON_BIG, ICON_SMALL2
        let mut r = 0usize;
        SendMessageTimeoutW(h, WM_GETICON, which, 0, SMTO_ABORTIFHUNG, 40, &mut r);
        if r != 0 {
            return r as HICON;
        }
    }
    let c = GetClassLongPtrW(h, GCLP_HICON);
    (if c != 0 { c } else { GetClassLongPtrW(h, GCLP_HICONSM) }) as HICON
}

/// The app window the user is typing in: the foreground window, or, while our own bar / panel / menu holds the
/// foreground (after a right click, a closed Start...), the last app window that had it.
unsafe fn app_window() -> HWND {
    let fg = GetForegroundWindow();
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if !fg.is_null() && pid != std::process::id() {
        APP_FG.set(fg);
        return fg;
    }
    let last = APP_FG.get();
    if IsWindow(last) != 0 { last } else { fg }
}

thread_local! {
    static WIN_DIRTY: Cell<bool> = const { Cell::new(false) }; // a window refresh is already scheduled (timer 8)
}

/// Repaints (GDI+, the costly part) only when something shown changed; `tick`: every 10th tick anyway as a safety net.
thread_local! {
    // what the bar was drawn with: style, bar and icon size, side, opacity, the palette, and where Start and the app
    // buttons stand (the latter two move without any size or colour changing)
    static LOOK: Cell<Option<(u8, u8, u8, u8, u8, u32, u32, u32, u8, u8)>> = const { Cell::new(None) };
}

/// The gear menu that used to hold these switches is gone: the Settings window now writes the same shared style store, so
/// the bar compares what it draws with once a second and redoes what a click there used to do — refetch the icons at a new
/// size, then re-place, re-transparent and repaint the bar.
unsafe fn watch_style() {
    let p = pal();
    let now = (
        i18n::style::style() as u8,
        i18n::style::bar_size(),
        i18n::style::icon_size(),
        i18n::style::side() as u8,
        i18n::style::bar_opacity(),
        p.bg,
        p.line,
        p.accent,
        u8::from(i18n::style::start_left()),
        u8::from(i18n::style::align_left()),
    );
    let Some(before) = LOOK.replace(Some(now)) else { return }; // the first tick only records what it found
    if before == now {
        return;
    }
    if before.1 != now.1 || before.2 != now.2 {
        reload_icons(); // the class sets the buttons' base size too: refetch them, or the old icons turn to mush
    }
    relook(true);
}

unsafe fn repaint_if_changed(hwnd: HWND, tick: bool) {
    let (last, quiet) = SIG.get();
    let s = view_sig();
    if s != last || (tick && quiet >= 10) {
        SIG.set((s, 0));
        InvalidateRect(hwnd, null(), 0);
        second::invalidate();
    } else if tick {
        SIG.set((s, quiet + 1));
    }
}

/// Window events (WINEVENT_OUTOFCONTEXT: delivered on the bar's thread inside GetMessageW). Instead of enumerating every
/// window twice a second, the bar looks again ~30 ms after something that can change a button happened.
unsafe extern "system" fn win_event(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    if id != 0 || child != 0 || w.is_null() {
        return; // only whole windows (not carets, cursors, parts of controls)
    }
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    let known = || BTNS.with_borrow(|b| b.iter().any(|b| b.wins.contains(&w)));
    let top = || GetAncestor(w, GA_PARENT) == GetDesktopWindow();
    let relevant = match ev {
        0x0003 => {
            fs_update(bar); // EVENT_SYSTEM_FOREGROUND: the active button and fullscreen may change
            true
        }
        0x8001 => known(),           // destroyed: it can no longer be asked anything, but it may be one of ours
        0x800C => !known() && top(), // title set: a window with no title had no button yet
        _ => top() || known(),       // created, shown, hidden, cloaked, uncloaked, minimized, restored
    };
    if relevant && !WIN_DIRTY.replace(true) {
        SetTimer(bar, 8, 30, None);
    }
}

/// Geometry events (LOCATIONCHANGE): this hook also carries the caret and the cursor, which move all the time, so only the
/// one window that has just been maximized is looked at, and the bar is told about it right away.
unsafe extern "system" fn move_event(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    if ev != 0x800B || id != 0 || child != 0 || w.is_null() {
        return; // not a whole window moving or resizing
    }
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() || !appmenu::growing(w) {
        return;
    }
    // locked before the compositor can put the maximized frame up: the window goes straight from where it was to the shape
    // the bar gives it, and TAKE_NOW (or the 40 ms tick, whichever comes first) unlocks it again
    LockWindowUpdate(w);
    PostMessageW(bar, TAKE_NOW, 0, 0);
}

/// Hash of everything the bar paints from polled state.
unsafe fn view_sig() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    BTNS.with_borrow(|b| b.iter().for_each(|b| (b.pin, b.icon as usize, b.wins.iter().map(|&w| (w as usize, IsIconic(w))).collect::<Vec<_>>()).hash(&mut h)));
    (GetForegroundWindow() as usize, BAT.get(), VOL.get(), WIFI.get(), INET.get(), EXPLORER_UP.load(Relaxed), btbat::low(), btbat::count(), clock_texts(), lang_name()).hash(&mut h);
    TAPPS.with_borrow(|t| t.iter().for_each(|x| (x.hwnd as usize, x.uid, x.icon as usize, x.hidden, &x.tip).hash(&mut h)));
    h.finish()
}

unsafe fn clock_texts() -> (String, String) {
    clock_texts_of(0x0400) // LOCALE_USER_DEFAULT
}
/// The time and the date as `locale` (an LCID) formats them: short time without seconds, short date.
unsafe fn clock_texts_of(locale: u32) -> (String, String) {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let (mut a, mut b) = ([0u16; 40], [0u16; 40]);
    let n = GetTimeFormatW(locale, 2, &t, null(), a.as_mut_ptr(), 40).max(1) as usize - 1; // TIME_NOSECONDS
    let m = GetDateFormatW(locale, 1, &t, null(), b.as_mut_ptr(), 40).max(1) as usize - 1; // DATE_SHORTDATE
    (String::from_utf16_lossy(&a[..n]), String::from_utf16_lossy(&b[..m]))
}

/// The side bar: the same layout as the bottom one, run along the height (top to bottom: search, Start, pins and windows,
/// tray, system, clock), icons only.
unsafe fn paint_vert(dc: HDC, cr: RECT, fonts: [HFONT; 4], f_mark: HFONT) {
    let [f_txt, f_small, f_glyph, f_bold] = fonts;
    let l = layout(cr.bottom);
    let fg = GetForegroundWindow();
    let (lft, rgt) = (sc(6), cr.right - sc(6));
    let cx = (lft + rgt) / 2;
    let left = i18n::style::side() == i18n::style::Side::Left;
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12);
    let cell = |y: i32, len: i32| RECT { left: lft, top: y, right: rgt, bottom: y + len };
    let dim = mix(pal().dim, pal().text, 0.5);

    let sb = cell(l.x0, l.bw);
    glow(dc, SEARCH, hot == SEARCH, sb, pal().bg, pal().hover, sc(8));
    text(dc, "\u{E721}", sb, if hot == SEARCH { pal().text } else { dim }, DT_CENTER);
    let tb = cell(l.x0 + l.bw + l.gap, l.bw);
    glow(dc, TASKVIEW, hot == TASKVIEW, tb, pal().bg, pal().hover, sc(8));
    text(dc, "\u{E7C4}", tb, if hot == TASKVIEW { pal().text } else { dim }, DT_CENTER);

    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().enumerate().take(if dockbar::wanted() { 1 } else { usize::MAX }) {
            let y = l.btn_pos(i as i32);
            let r = cell(y, l.bw);
            let mid = y + l.bw / 2;
            let act = b.wins.contains(&fg);
            let att = attention_of(b, fg); // its window is flashing, or its tray icon wears a badge
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || ta > 0.01 || tp > 0.0 {
                fill(dc, r, mix(mix(mix(pal().bg, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), lozenge(r));
            }
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), lozenge(r));
            }
            if i == 0 {
                let t = ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32;
                let g = sc(1).max(1);
                let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
                for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            let key = b.pin.map(|p| -(p as isize) - 1).or_else(|| b.wins.first().map(|&w| w as isize)).unwrap_or(0);
            let isz = (icon_px().min(l.bw - sc(6)) as f32 * (1.0 - 0.18 * tp) * (0.55 + 0.45 * appear(key))) as i32;
            if !ic.is_null() {
                DrawIconEx(dc, cx - isz / 2, mid - isz / 2, ic, isz, isz, 0, null_mut(), DI_NORMAL);
            }
            if !b.wins.is_empty() {
                // the running-app pill stands on the edge facing the screen's border
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let pl = sc(6) + (sc(12) as f32 * ta) as i32;
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                let px = if left { sc(1) } else { cr.right - sc(4) };
                fill(dc, RECT { left: px, top: mid - pl / 2, right: px + sc(3), bottom: mid + pl / 2 }, col, sc(3));
            }
        }
    });

    fill(dc, RECT { left: cx - sc(9), top: l.apps.0 - sc(5), right: cx + sc(9), bottom: l.apps.0 - sc(5) + 1 }, pal().line, 0);

    glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
    let turn = ease(hv(TF_KEY, IsWindowVisible(TRAYFLY.get()) != 0));
    chevron(dc, cx, l.apps.0 + sc(12), icon_sc(5), if left { 90.0 } else { 270.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (i, ti) = (k + 1, &t[ix]);
            let y = l.apps.0 + i as i32 * sc(24);
            glow(dc, TAPP + i as i32, hot == TAPP + i as i32, cell(y, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let size = icon_sc(16);
                DrawIconEx(dc, cx - size / 2, y + (sc(24) - size) / 2, ti.icon, size, size, 0, null_mut(), DI_NORMAL);
            }
        }
    });

    paint_power(dc, &l, hot, f_glyph, cell);
    glow(dc, LANG, hot == LANG, cell(l.sys.0, sc(SYS_LANG)), pal().bg, pal().hover, sc(8));
    let grp = cell(l.sys.0 + sc(SYS_LANG + 2), l.sys.1 - l.sys.0 - sc(SYS_LANG + 2));
    let (tg, pg) = (
        hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || is_bt(hot) || fly::is_open(fly::Kind::Quick)),
        (0..bt_shown()).map(|i| press_t(BT_I - i)).fold(press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)), f32::max),
    );
    if tg > 0.01 || pg > 0.0 {
        fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), lozenge(grp));
    }
    text(dc, &lang_name(), cell(l.sys.0, sc(SYS_LANG)), pal().text, DT_CENTER);
    let y0 = l.sys.0 + sc(SYS_LANG);
    net_icon(dc, cx, y0 + sc(SYS_WIFI) / 2, icon_sc(17), f_glyph);
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let vg = if muted || vol == 0 { "\u{E74F}" } else if vol < 34 { "\u{E993}" } else if vol < 67 { "\u{E994}" } else { "\u{E995}" };
    let y1 = y0 + sc(SYS_WIFI);
    text(dc, vg, cell(y1, sc(SYS_VOL)), if muted { BAD } else { pal().text }, DT_CENTER);
    let mut yb = y1 + sc(SYS_VOL);
    // one cell per paired device that reports a level, right above the machine's own battery: the glyph says what the device
    // is (mouse, keyboard, headset) in the level's own colour, the number stays white so it reads as a number, the order is
    // lowest level first so the one that needs charging sits closest to the top, and a hairline opens each cell
    for d in btbat::list().into_iter().take(bt_shown() as usize) {
        hair_h(dc, yb + sc(SYS_BT_SEP / 2), (lft + rgt) / 2);
        yb += sc(SYS_BT_SEP);
        SelectObject(dc, f_glyph);
        text(dc, bt_glyph(d.kind), cell(yb, sc(SYS_BT_W)), bt_col(d.pct), DT_CENTER);
        SelectObject(dc, f_small);
        text(dc, &format!("{}%", d.pct), cell(yb + sc(SYS_BT_W + 2), sc(SYS_BT_PCT)), pal().text, DT_CENTER);
        yb += sc(SYS_BT);
    }
    // the hairline before the machine's own battery, for the same reason as on the bottom bar
    if btbat::count() > 0 && BAT.get().0 >= 0 {
        hair_h(dc, yb + sc(SYS_BT_SEP / 2), (lft + rgt) / 2);
        yb += sc(SYS_BT_SEP);
    }
    let (pct, ac) = BAT.get();
    let mut e = yb; // where the group's own ink ends, for the rule that sets the clock apart from it
    if pct >= 0 {
        let col = if ac { GOOD } else if pct <= 15 { BAD } else { pal().text };
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let (bx, by) = (cx - bw / 2 - sc(1), yb);
        fill(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, col, sc(4));
        fill(dc, RECT { left: bx + sc(1), top: by + sc(1), right: bx + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        let fw = ((bw - sc(4)) * pct / 100).max(sc(1));
        fill(dc, RECT { left: bx + sc(2), top: by + sc(2), right: bx + sc(2) + fw, bottom: by + bh - sc(2) }, col, sc(2));
        fill(dc, RECT { left: bx + bw + sc(1), top: by + sc(3), right: bx + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1));
        SelectObject(dc, f_small);
        text(dc, &format!("{pct}%"), cell(yb + sc(SYS_BAT_W + 8), sc(18)), pal().text, DT_CENTER);
        e = yb + sc(SYS_BAT_W + 8) + sc(18);
    }

    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    // the rule between the system group and the clock, in the middle of the air they leave (see the bottom bar)
    hair_h(dc, (e + cb.top) / 2, cx);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal), cb, pal().bg, pal().hover, sc(8));
    let (tm, dt) = clock_texts();
    let pieces = clock_pieces(&tm);
    let tw: i32 = pieces.iter().map(|(s, mark)| text_size(dc, if *mark { f_mark } else { f_bold }, s).0).sum();
    let mid = (cb.top + cb.bottom) / 2;
    let mut x = cb.left + ((cb.right - cb.left) - tw).max(0) / 2;
    for (s, mark) in &pieces {
        let f = if *mark { f_mark } else { f_bold };
        let w = text_size(dc, f, s).0;
        SelectObject(dc, f);
        text(dc, s, RECT { left: x, top: cb.top, right: x + w + sc(1), bottom: mid + sc(1) }, pal().text, DT_LEFT);
        x += w;
    }
    SelectObject(dc, f_small);
    text(dc, &dt, RECT { left: cb.left, top: mid - sc(1), right: cb.right, bottom: cb.bottom }, mix(pal().dim, pal().text, 0.35), DT_CENTER);
}

thread_local! {
    static BG: Cell<(HDC, HBITMAP, u64)> = const { Cell::new((null_mut(), null_mut(), 0)) }; // cached background layer and its key
    static FONTS: Cell<([HFONT; 5], u64)> = const { Cell::new(([null_mut(); 5], 0)) };
}

fn key_of(v: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish() | 1 // never 0, the "empty" key
}

/// The bar's background for this size, side and style, redrawn only when one of them changes.
unsafe fn bg_layer(wdc: HDC, cr: RECT) -> HDC {
    let h = cr.bottom;
    let p = pal();
    let key = key_of((cr.right, h, vert(), at_top(), i18n::style::side() == i18n::style::Side::Left, style().light(), format!("{:?}", style()), [p.bg, p.text, p.line, p.accent], SCALE.get().to_bits()));
    let (mut dc, mut bmp, k) = BG.get();
    if k == key && !dc.is_null() {
        return dc;
    }
    if dc.is_null() {
        dc = CreateCompatibleDC(wdc);
    }
    if !bmp.is_null() {
        DeleteObject(bmp);
    }
    bmp = CreateCompatibleBitmap(wdc, cr.right, h);
    SelectObject(dc, bmp); // the DC's first bitmap is the stock 1x1 one: nothing to give back
    BG.set((dc, bmp, key));
    // frosted-glass look: a hairline on top, a faint light catch under it, then the panel colour fading in
    let lit = mix(pal().bg, pal().text, 0.045);
    if vert() {
        fill(dc, cr, pal().bg, 0);
    } else {
        for y in 0..h {
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, mix(lit, pal().bg, (y as f32 / sc(18) as f32).min(1.0)), 0);
        }
    }
    rustshell_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    // only when the palette has been overridden on purpose does the mac pane wear the palette's colour: a hair lighter under
    // its rim than at its free edge. untouched, the pane keeps the stock mac surface, so the light theme stays stock light
    if !vert() && rustshell_common::style::custom_colors().is_some() && style().mac_like() {
        let (top, bottom) = if style().light() { (mix(p.bg, 0xFFFFFF, 0.55), p.bg) } else { (mix(p.bg, 0xFFFFFF, 0.085), mix(p.bg, 0x000000, 0.22)) };
        for y in 0..h {
            let t = y as f32 / h.max(1) as f32;
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, mix(top, bottom, t), 0);
        }
    }
    if vert() {
        // the hairline faces the windows
        let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - 1 } else { 0 };
        fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, pal().line, 0);
    }
    let edge = if at_top() { h - 1 } else { 0 }; // the hairline faces the windows
    if !vert() {
        fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, pal().line, 0);
    }
    if !at_top() && !vert() {
        fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(pal().bg, pal().text, 0.08), 0);
    }
    dc
}

fn bar_fonts_key(scale: f32, ui: &str, icon: &str, icon_size: u8) -> u64 {
    key_of((scale.to_bits(), ui, icon, icon_size))
}

/// The bar's five fonts, made again only when the scale, icon size or style's faces change: the label, the small date, the
/// icon face, the semibold time, and the smaller face the clock's 上午/下午 marker wears.
unsafe fn bar_fonts() -> [HFONT; 5] {
    let icon_size = i18n::style::icon_size();
    let key = bar_fonts_key(SCALE.get(), ui_face(), rustshell_common::style::icon_face(), icon_size);
    let (fonts, k) = FONTS.get();
    if k == key {
        return fonts;
    }
    fonts.iter().filter(|f| !f.is_null()).for_each(|&f| {
        DeleteObject(f);
    });
    let (face, gface) = (wide(ui_face()), wide(rustshell_common::style::icon_face()));
    let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let icon_px = (16.0 * icon_size as f32 / 100.0).round() as i32;
    let fonts = [font(&face, 13, 400), font(&face, 12, 400), font(&gface, icon_px, 400), font(&face, 13, 600), font(&face, CLOCK_MARK_PX, 400)];
    FONTS.set((fonts, key));
    fonts
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let h = cr.bottom;
    BUSY.set(false);
    // the frame is composed with its own alpha (see `glass`): the background at the strength Settings asks for, everything
    // drawn over it — icons, labels, pills — at full strength. Without the sheets, the bar falls back to the opaque frame it
    // always painted.
    let f = glass::frame(cr.right, h);
    let mut own: (HDC, HBITMAP) = (null_mut(), null_mut());
    let dc = if f.is_null() {
        let m = CreateCompatibleDC(wdc);
        let b = CreateCompatibleBitmap(wdc, cr.right, h);
        SelectObject(m, b as HGDIOBJ);
        own = (m, b);
        m
    } else {
        (*f).dc
    };
    // the background (gradient, facets, hairlines) is the same every frame: drawn once per size / style, then copied
    BitBlt(dc, 0, 0, cr.right, h, bg_layer(wdc, cr), 0, 0, SRCCOPY);
    if !f.is_null() {
        glass::mark(&*f); // whatever goes on the sheet from here on is content, and stays opaque
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, f_glyph, f_bold, f_mark] = bar_fonts();
    let of = SelectObject(dc, f_txt);

    'horiz: {

    if vert() {
        paint_vert(dc, cr, [f_txt, f_small, f_glyph, f_bold], f_mark);
        break 'horiz;
    }
    let l = layout(cr.right);
    let fg = GetForegroundWindow();
    let (top, bot) = (sc(4), h - sc(4));
    let mid = (top + bot) / 2;
    let cell = |x: i32, w: i32| RECT { left: x, top, right: x + w, bottom: bot };
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12); // the focused app's button: a hint of the accent, not plain grey

    // search button (left of Start)
    let sb = RECT { left: l.x0, top, right: l.x0 + l.lead_w, bottom: bot };
    glow(dc, SEARCH, hot == SEARCH, sb, pal().bg, pal().hover, sc(8));
    SelectObject(dc, f_glyph);
    text(dc, "\u{E721}", sb, if hot == SEARCH { pal().text } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);
    let tb = RECT { left: l.x0 + l.lead_w + l.lead_gap, top, right: l.x0 + 2 * l.lead_w + l.lead_gap, bottom: bot };
    glow(dc, TASKVIEW, hot == TASKVIEW, tb, pal().bg, pal().hover, sc(8));
    text(dc, "\u{E7C4}", tb, if hot == TASKVIEW { pal().text } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);

    // Start, pinned apps, open windows (center)
    let shown = if dockbar::wanted() { 1 } else { shown_n().max(0) as usize };
    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().enumerate().take(shown) {
            let x = l.btn_pos(i as i32);
            let r = RECT { left: x, top, right: x + l.bw, bottom: bot };
            let act = b.wins.contains(&fg);
            let att = attention_of(b, fg); // its window is flashing, or its tray icon wears a badge
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            // a button whose icon is lifted to twice its size keeps no hover plate of its own: the lit lozenge would stand
            // round the enlarged icon as a frame (the active and pressed tints are not the pointer's, and stay). Zeroing the
            // hover weight alone was not enough — the lozenge was still laid down in the bar's own colour, and on the glass bar
            // that opaque tile reads as a dark box round the icon, which the dock (no plate at all) does not show; so nothing
            // is painted when the pointer is the only reason there would be a plate.
            let lifted = hot == i as i32 && th > 0.02 && (b.pin.is_some() || !b.icon.is_null() || !b.wins.is_empty());
            let hotw = if lifted { 0.0 } else { th };
            if hotw > 0.01 || ta > 0.01 || tp > 0.0 {
                fill(dc, r, mix(mix(mix(pal().bg, pal().hover, hotw), active_bg, ta), pal().accent, 0.5 * tp), lozenge(r));
            }
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), lozenge(r));
            }
            if i == 0 {
                // Windows logo in four tiles, lit from the top left; grows a little on hover, squeezes on click
                let t = ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32;
                let (g, cx) = (sc(1).max(1), (r.left + r.right) / 2);
                let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
                for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            let key = b.pin.map(|p| -(p as isize) - 1).or_else(|| b.wins.first().map(|&w| w as isize)).unwrap_or(0);
            // squeezes on click, grows in when new, lifts a pixel on hover; the grow itself is the dock's magnified copy,
            // painted on its own window from the button's largest frame (see mag_bar_show)
            let isz = (icon_px().min(l.bw - sc(6)) as f32 * (1.0 - 0.18 * tp) * (0.55 + 0.45 * appear(key))) as i32;
            // while the enlarged copy stands over this slot it *is* the button's icon: the resting one underneath stays
            // visible round its edges and through its rounded corners, which reads as a second, smaller icon behind the
            // big one. It comes back by itself the moment the pointer leaves, since the hover then drops `th` to 0.
            let mag = hot == i as i32 && th > 0.02 && !ic.is_null();
            if mag {
                // the row's baseline: the bottom edge of the icon at rest
                let baseline = mid - icon_lift() + icon_px() / 2;
                mag_bar_show(hwnd, b, hot, th, x + l.bw / 2, baseline);
            } else if !ic.is_null() {
                DrawIconEx(dc, x + (l.bw - isz) / 2, mid - isz / 2 - icon_lift() - (sc(1) as f32 * th) as i32, ic, isz, isz, 0, null_mut(), DI_NORMAL);
            }
            if !b.wins.is_empty() {
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let pw = sc(6) + (sc(12) as f32 * ta) as i32; // the running-app pill stretches when its window is active
                let py = bot - sc(4);
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                fill(dc, RECT { left: x + (l.bw - pw) / 2, top: py, right: x + (l.bw + pw) / 2, bottom: py + sc(3) }, col, sc(3));
                if b.wins.len() > 1 {
                    // a second, shorter pill: more than one window behind this button
                    fill(dc, RECT { left: x + (l.bw + pw) / 2 + sc(2), top: py, right: x + (l.bw + pw) / 2 + sc(5), bottom: py + sc(3) }, col, sc(3));
                }
            }
        }
    });

    // the pointer left the app buttons: the magnified copy goes with it
    if hot < 0 || hot as usize >= shown {
        mag_bar_hide();
    }

    // the "more" chip: the buttons the row had no place for, listed on a click (see `shown_n`)
    if let Some(cx0) = more_x(&l) {
        let r = RECT { left: cx0, top, right: cx0 + l.bw, bottom: bot };
        let th = hv(MORE, hot == MORE);
        if th > 0.01 || press_t(MORE) > 0.0 {
            fill(dc, r, mix(mix(pal().bg, pal().hover, th), pal().accent, 0.5 * press_t(MORE)), lozenge(r));
        }
        SelectObject(dc, f_glyph);
        text(dc, "\u{E712}", r, mix(pal().dim, pal().text, 0.3 + 0.5 * th), DT_CENTER);
    }

    // a hairline between the app buttons and the tray side
    fill(dc, RECT { left: l.apps.0 - sc(5), top: mid - sc(9), right: l.apps.0 - sc(5) + 1, bottom: mid + sc(9) }, pal().line, 0);

    // the macOS menu row: File / Edit / View / Go / Window / Help
    if menubar::wanted() {
        menubar::paint(dc, l.menu.0, top, bot, hot);
    }

    // tray apps
    glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
    SelectObject(dc, f_glyph);
    let open_tf = IsWindowVisible(TRAYFLY.get()) != 0;
    let turn = ease(hv(TF_KEY, open_tf)); // the chevron turns over as the flyout opens, and back
    let cc = cell(l.apps.0, sc(24));
    chevron(dc, (cc.left + cc.right) / 2, mid, icon_sc(5), if at_top() { 180.0 } else { 0.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (i, ti) = (k + 1, &t[ix]);
            let x = l.apps.0 + i as i32 * sc(24);
            glow(dc, TAPP + i as i32, hot == TAPP + i as i32, cell(x, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let size = icon_sc(16);
                DrawIconEx(dc, x + (sc(24) - size) / 2, mid - size / 2, ti.icon, size, size, 0, null_mut(), DI_NORMAL);
            }
        }
    });

    widgets::paint(dc, l.wid.0, top, bot);
    // system group: language on its own, then one pill for wifi + volume + battery (like Windows 11: they open one panel)
    paint_power(dc, &l, hot, f_glyph, |s, len| RECT { left: s, top, right: s + len, bottom: bot });
    let tb = RECT { left: l.sys.0, top, right: l.sys.1, bottom: bot };
    glow(dc, LANG, hot == LANG, cell(tb.left, sc(SYS_LANG)), pal().bg, pal().hover, sc(8));
    let grp = RECT { left: tb.left + sc(SYS_LANG + 2), top, right: tb.right, bottom: bot };
    let (tg, pg) = (
        hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || is_bt(hot) || fly::is_open(fly::Kind::Quick)),
        (0..bt_shown()).map(|i| press_t(BT_I - i)).fold(press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)), f32::max),
    );
    if tg > 0.01 || pg > 0.0 {
        fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), lozenge(grp));
    }
    let x = tb.left + sc(SYS_LANG);
    text(dc, &lang_name(), cell(tb.left, sc(SYS_LANG)), pal().text, DT_CENTER);
    net_icon(dc, x + sc(SYS_WIFI) / 2, mid, icon_sc(17), f_glyph);
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let vg = if muted || vol == 0 { "\u{E74F}" } else if vol < 34 { "\u{E993}" } else if vol < 67 { "\u{E994}" } else { "\u{E995}" };
    let xv = x + sc(SYS_WIFI);
    text(dc, vg, cell(xv, sc(SYS_VOL)), if muted { BAD } else { pal().text }, DT_CENTER);
    let mut xb = xv + sc(SYS_VOL);
    // one cell per paired device that reports a level, before the machine's own battery: the glyph says what the device is and
    // carries the level's colour (green, amber under 30%, red under 15%), while the number stays white, lowest first, and a
    // hairline opens each cell so the run is bracketed like the other groups of the pill
    for d in btbat::list().into_iter().take(bt_shown() as usize) {
        hair_v(dc, xb + sc(SYS_BT_SEP / 2), mid);
        xb += sc(SYS_BT_SEP);
        SelectObject(dc, f_glyph);
        text(dc, bt_glyph(d.kind), cell(xb, sc(SYS_BT_W)), bt_col(d.pct), DT_CENTER);
        SelectObject(dc, f_small);
        text(dc, &format!("{}%", d.pct), cell(xb + sc(SYS_BT_W + 2), sc(SYS_BT_PCT)), pal().text, DT_CENTER);
        xb += sc(SYS_BT);
    }
    // the hairline before the machine's own battery: "100%" next to "100%" would read as one number
    if btbat::count() > 0 && BAT.get().0 >= 0 {
        hair_v(dc, xb + sc(SYS_BT_SEP / 2), mid);
        xb += sc(SYS_BT_SEP);
    }
    let (pct, ac) = BAT.get();
    let mut e = xb; // where the group's own ink ends, for the rule that sets the clock apart from it
    if pct >= 0 {
        let x = xb;
        let col = if ac { GOOD } else if pct <= 15 { BAD } else { pal().text };
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let by = mid - bh / 2;
        fill(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, col, sc(4)); // outline
        fill(dc, RECT { left: x + sc(1), top: by + sc(1), right: x + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        let fw = ((bw - sc(4)) * pct / 100).max(sc(1));
        fill(dc, RECT { left: x + sc(2), top: by + sc(2), right: x + sc(2) + fw, bottom: by + bh - sc(2) }, col, sc(2));
        fill(dc, RECT { left: x + bw + sc(1), top: by + sc(3), right: x + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1)); // terminal nub
        SelectObject(dc, f_txt);
        let t = format!("{pct}%");
        text(dc, &t, cell(x + bw + sc(8), sc(SYS_BAT_PCT)), pal().text, DT_LEFT);
        e = x + bw + sc(8) + text_size(dc, f_txt, &t).0;
    }

    // the clock: the time in the semibold face, the date right after it in the small dimmed one, the pair centred in a cell as
    // wide as both together. One row instead of two is what lets the macOS strip stay thin.
    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    let (tm, dt) = clock_texts();
    let pieces = clock_pieces(&tm);
    let tw: i32 = pieces.iter().map(|(s, mark)| text_size(dc, if *mark { f_mark } else { f_bold }, s).0).sum();
    let dw = text_size(dc, f_small, &dt).0;
    let x0 = cb.left + ((cb.right - cb.left) - (tw + sc(CLOCK_GAP) + dw)).max(0) / 2;
    // the rule between the system group and the clock, in the middle of the air they leave: a battery's number and the time
    // are two kinds of readout, and with nothing between them they ran together. Drawn before the clock's hover pill, which
    // takes the rule back into its own surface while the clock is hovered.
    hair_v(dc, (e + x0) / 2, mid);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal), cb, pal().bg, pal().hover, sc(8));
    let mut x = x0;
    for (s, mark) in &pieces {
        let f = if *mark { f_mark } else { f_bold };
        let w = text_size(dc, f, s).0;
        SelectObject(dc, f);
        text(dc, s, RECT { left: x, top: cb.top, right: x + w + sc(1), bottom: cb.bottom }, pal().text, DT_LEFT);
        x += w;
    }
    SelectObject(dc, f_small);
    text(dc, &dt, RECT { left: x0 + tw + sc(CLOCK_GAP), top: cb.top, right: cb.right, bottom: cb.bottom }, mix(pal().dim, pal().text, 0.35), DT_LEFT);
    }

    if f.is_null() {
        BitBlt(wdc, 0, 0, cr.right, h, dc, 0, 0, SRCCOPY);
    } else {
        glass::submit(hwnd, &*f);
    }
    shadow::follow(hwnd); // the shade under a floating plate (see `shadow`): kept in step with every paint
    SelectObject(dc, of);
    if !own.1.is_null() {
        DeleteObject(own.1 as HGDIOBJ);
        DeleteDC(own.0);
    }
    if BUSY.get() {
        SetTimer(hwnd, 4, 16, None); // next animation frame
    } else {
        KillTimer(hwnd, 4);
    }
    EndPaint(hwnd, &ps);
}

// ---------- input ----------

/// Presses the keys in order, releases them in reverse (e.g. Win+A).
unsafe fn keys(vks: &[u16]) {
    let send = |vk: u16, up: bool| {
        let mut i: INPUT = zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        SendInput(1, &i, size_of::<INPUT>() as i32);
    };
    vks.iter().for_each(|&v| send(v, false));
    vks.iter().rev().for_each(|&v| send(v, true));
}

/// Releases `vk` alone: a swallowed key-up handed back to the shell as a synthetic one (see `run::kb_hook`).
unsafe fn key_up(vk: u16) {
    let mut i: INPUT = zeroed();
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki.wVk = vk;
    i.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(1, &i, size_of::<INPUT>() as i32);
}

/// WM_CLOSE. A window of an elevated app ignores it from our normal-rights process (UIPI), so then
/// ask for admin once (UAC) and let an elevated taskkill send the close request.
unsafe fn close_window(w: HWND) {
    if PostMessageW(w, WM_CLOSE, 0, 0) == 0 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide("taskkill.exe").as_ptr(), wide(&format!("/PID {pid}")).as_ptr(), null(), SW_HIDE);
    }
}

/// App id of the Store app a .lnk of a pin points into (its package folder), None for anything else.
unsafe fn msix_app_id(lnk: &str) -> Option<String> {
    let (family, _) = msix_family(&lnk_target(&wide(lnk)))?;
    let prefix = format!("{family}!").to_lowercase();
    fly::apps_folder().into_iter().map(|a| a.1).find(|id| id.to_lowercase().starts_with(&prefix))
}

/// Starts a Store app by its app id. false = it did not start (the caller falls back to explorer).
unsafe fn activate_app(aumid: &str) -> bool {
    use windows::Win32::UI::Shell::{ACTIVATEOPTIONS, ApplicationActivationManager, IApplicationActivationManager};
    CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_ALL)
        .and_then(|m| m.ActivateApplication(PCWSTR(wide(aumid).as_ptr()), PCWSTR::null(), ACTIVATEOPTIONS(0)))
        .is_ok()
}

/// Opens `path` and drops the answer: what most callers can do about a launch that did not happen is nothing.
unsafe fn open(path: &[u16]) {
    let _ = start(path);
}

/// Opens a file, shortcut, URI or program with the desktop user's normal token: the bar itself may run elevated (see the
/// launcher), and everything started from it must not inherit that.
///
/// false = Windows refused to activate the Store app the target names, and that answer is final. Handing the app id on to
/// Explorer earns a system dialog titled "explorer.exe" that says "class not registered" — it names neither the app nor a
/// cure, and the app it is about is the one thing the user just clicked. A package that starts and dies at once (an app
/// built for a newer Windows, or a broken install) fails exactly here, so the caller gets to say so in the bar's words.
unsafe fn start(path: &[u16]) -> bool {
    let n = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let p = String::from_utf16_lossy(&path[..n]);
    // the bar never takes the foreground (WS_EX_NOACTIVATE), so what it starts (via explorer / runas) may not come to the
    // front either; it did get the click, which lets it hand that right on (#207)
    AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
    if p.to_lowercase().ends_with(".lnk") {
        bump(&p);
    }
    if p.to_lowercase().starts_with("ms-settings:") {
        rustshell_common::settings::open(&p); // needs Explorer as shell: it is started for the time Settings is open
        return true;
    }
    // Store (MSIX) apps: by app id through the activation manager. A path into the protected package folder ("no app
    // associated") and shell:AppsFolder via explorer ("class not registered") both fail, so there is nothing to fall back
    // to once the activation manager has said no.
    let aumid = if p.to_lowercase().starts_with(r"shell:appsfolder\") { Some(p[r"shell:appsfolder\".len()..].to_string()) } else { msix_app_id(&p) };
    if let Some(id) = aumid {
        return activate_app(&id);
    }
    // A program is a path to Explorer, and Explorer is not the shell on a RustShell machine: `explorer.exe wt.exe` only
    // opens a folder window, so the Win+X "Terminal" item showed the file manager and a task manager never started.
    if rustshell_common::launch::is_program(&p) {
        rustshell_common::launch::program(&p);
        return true;
    }
    // Everything else through explorer.exe: it hands paths, shortcuts, shell addresses and URIs to the shell with the
    // desktop user's normal token. ShellExecuteW from here would inherit this bar's admin rights, and an elevated app
    // cannot receive files dragged in from normal windows (UIPI), and PrtSc / Win+Shift+S (ms-screenclip:) do not work
    // when started elevated. With an argument and no explorer shell running, explorer.exe hands the target to its COM
    // host and does not become a shell or raise a taskbar.
    if Command::new("explorer.exe").arg(&p).spawn().is_err() {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&p).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
    true
}

/// Starts the disk cleaner (rs-du, installed next to the task manager) elevated: it reads the raw volume.
/// Right-click menu of an app button, like the Windows taskbar's jump list: pin / unpin, close, end process.
fn wstr_of(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}

/// "1 окно", "3 окна", "5 окон"; "1 window", "2 windows"; "3 个窗口" (no plural in Chinese).
fn windows_ru(n: usize) -> String {
    use i18n::Lang;
    let w = match lang!() {
        Lang::En => if n == 1 { "window" } else { "windows" },
        Lang::Pt => if n == 1 { "janela" } else { "janelas" },
        Lang::Ja => "ウィンドウ",
        Lang::Zh => "个窗口",
        Lang::Ru => match (n % 10, n % 100) {
            (1, x) if x != 11 => "окно",
            (2..=4, x) if !(12..=14).contains(&x) => "окна",
            _ => "окон",
        },
    };
    format!("{n} {w}")
}

/// The list behind the "more" chip: every button the row had no place for. A running app contributes a line per window, a
/// pinned one that is not running a line that starts it; the menu hangs under the chip like the app menus do.
/// The folded Bluetooth cell: the devices the bar has no room for a cell each, lowest level first, with the level and what the
/// device is in every line. A click on a line opens the page the levels come from — the same page a device cell opens when
/// they are not folded.
unsafe fn bt_menu(hwnd: HWND) {
    let items: Vec<fly::MItem> = (0..btbat::list().len()).map(|i| fly::MItem::new(btbat::tip_of(i))).collect();
    if items.is_empty() {
        open(&wide("ms-settings:bluetooth"));
        return;
    }
    let cx = tip_cx(&bar_layout(hwnd), BT_I);
    fly::menu(cx, None, items, |_| open(&wide("ms-settings:bluetooth")));
}

unsafe fn more_menu(hwnd: HWND) {
    #[derive(Clone)]
    enum A {
        Win(HWND),
        Open(Vec<u16>),
    }
    let shown = shown_n().max(1) as usize;
    let mut rows: Vec<(fly::MItem, A)> = Vec::new();
    BTNS.with_borrow(|b| {
        for btn in b.iter().skip(shown) {
            if btn.wins.is_empty() {
                // pinned but closed: the line is the way back to it, like a taskbar button that is a launcher
                if let Some(p) = btn.pin {
                    if let Some((lnk, icon)) = PINS.with_borrow(|p2| p2.get(p).map(|x| (wstr_of(&x.lnk), x.icon))) {
                        if !lnk.is_empty() {
                            let stem = std::path::Path::new(&lnk).file_stem().unwrap_or_default().to_string_lossy().to_string();
                            let name: String = stem.chars().take(1).flat_map(char::to_uppercase).chain(stem.chars().skip(1)).collect();
                            rows.push((fly::MItem { icon, ..fly::MItem::new(name) }, A::Open(wide(&lnk))));
                        }
                    }
                }
                continue;
            }
            for &w in &btn.wins {
                let mut b = [0u16; 256];
                let n = GetWindowTextW(w, b.as_mut_ptr(), 256).max(0) as usize;
                rows.push((fly::MItem { icon: icon_of(w), ..fly::MItem::new(String::from_utf16_lossy(&b[..n])) }, A::Win(w)));
            }
        }
    });
    if rows.is_empty() {
        return;
    }
    let acts: Vec<A> = rows.iter().map(|x| x.1.clone()).collect();
    let items: Vec<fly::MItem> = rows.into_iter().map(|x| x.0).collect();
    let cx = tip_cx(&bar_layout(hwnd), MORE);
    fly::menu(cx, None, items, move |i| match acts.get(i) {
        Some(A::Win(w)) => bring(*w),
        Some(A::Open(l)) => open(l),
        None => {}
    });
}

/// Right-click menu of an app button, like the Windows 11 jump list: the app on top, its windows (when there are several),
/// open / pin / Start, then close and end process in red.
unsafe fn app_menu(hwnd: HWND, h: i32) {
    app_menu_at(hwnd, h, None, false, None)
}

/// The same menu for a button on another monitor's bar: `frame` is that bar's screen rect and whether it stands at its
/// monitor's top, `cx` the button's screen x there. The menu hangs from that bar instead of the primary one.
pub(crate) unsafe fn app_menu_on(hwnd: HWND, h: i32, frame: (i32, i32, i32, i32, bool), cx: i32) {
    app_menu_at(hwnd, h, Some((cx, frame.3)), false, Some(frame))
}

/// The same menu, but placed by its owner: `over` is (center screen x, screen y its bottom stands on) for a dock icon, which
/// lifts the menu above the dock instead of hanging it under the menu bar.
unsafe fn app_menu_at(hwnd: HWND, h: i32, over: Option<(i32, i32)>, dock: bool, frame: Option<(i32, i32, i32, i32, bool)>) {
    #[derive(Clone, Copy)]
    enum A {
        Win(HWND),
        Open,
        Pin,
        Left,
        Right,
        Start,
        Close,
        Kill,
    }
    let (wins, pin, bicon) = BTNS.with_borrow(|b| b.get(h as usize).map(|b| (b.wins.clone(), b.pin, b.icon)).unwrap_or((vec![], None, null_mut())));
    let exe = wins.first().map(|&w| exe_of(w)).unwrap_or_default();
    let (lnk, picon) = pin.and_then(|p| PINS.with_borrow(|p2| p2.get(p).map(|x| (wstr_of(&x.lnk), x.icon)))).unwrap_or_default();
    let launch = if lnk.is_empty() { exe.clone() } else { lnk.clone() };
    let stem = std::path::Path::new(&launch).file_stem().unwrap_or_default().to_string_lossy().to_string();
    let name: String = stem.chars().take(1).flat_map(char::to_uppercase).chain(stem.chars().skip(1)).collect();
    let sub = match (wins.len(), pin.is_some()) {
        (0, _) => t!("Закреплено · не запущено", "Pinned · not running", ja: "固定済み · 未起動", pt: "Fixado · não está em execução", zh: "已固定 · 未运行").to_string(),
        (n, true) => tf!("Закреплено · {}", "Pinned · {}", ja: "固定済み · {}", pt: "Fixado · {}", zh: "已固定 · {}", windows_ru(n)),
        (n, false) => tf!("Запущено · {}", "Running · {}", ja: "実行中 · {}", pt: "Em execução · {}", zh: "运行中 · {}", windows_ru(n)),
    };
    let icon = if picon.is_null() { bicon } else { picon };
    let mut items: Vec<(fly::MItem, A)> = Vec::new();
    if wins.len() > 1 {
        for &w in wins.iter().take(6) {
            let mut b = [0u16; 256];
            let n = GetWindowTextW(w, b.as_mut_ptr(), 256).max(0) as usize;
            items.push((fly::MItem { icon: icon_of(w), ..fly::MItem::new(String::from_utf16_lossy(&b[..n])) }, A::Win(w)));
        }
    }
    if !launch.is_empty() {
        let it = fly::MItem::new(if wins.is_empty() { t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开") } else { t!("Новое окно", "New window", ja: "新しいウィンドウ", pt: "Nova janela", zh: "新建窗口") });
        items.push((if items.is_empty() { it } else { it.sep() }, A::Open));
    }
    if pin.is_some() {
        // on the dock the pin is what keeps the icon there, so the words are the dock's ("keep in Dock" / "remove")
        let it = if dock {
            fly::MItem::new(t!("Убрать из Dock", "Remove from Dock", ja: "Dockから取り除く", pt: "Remover do Dock", zh: "从 Dock 移除"))
        } else {
            fly::MItem::new(t!("Открепить от панели", "Unpin from the bar", ja: "バーから固定を外す", pt: "Desafixar da barra", zh: "从任务栏取消固定"))
        };
        items.push((it, A::Pin));
    } else if !exe.is_empty() {
        let it = if dock {
            fly::MItem::new(t!("Оставить в Dock", "Keep in Dock", ja: "Dockに残す", pt: "Manter no Dock", zh: "在 Dock 中保留"))
        } else {
            fly::MItem::new(t!("Закрепить на панели", "Pin to the bar", ja: "バーに固定する", pt: "Fixar na barra", zh: "固定到任务栏"))
        };
        items.push((it, A::Pin));
    }
    if let Some(p) = pin.filter(|_| !lnk.is_empty()) {
        let n = PINS.with_borrow(|p| p.len());
        if p > 0 {
            items.push((fly::MItem::new(if vert() { t!("Выше", "Move up", ja: "上へ移動", pt: "Mover para cima", zh: "上移") } else { t!("Сдвинуть влево", "Move left", ja: "左へ移動", pt: "Mover para a esquerda", zh: "左移") }), A::Left));
        }
        if p + 1 < n {
            items.push((fly::MItem::new(if vert() { t!("Ниже", "Move down", ja: "下へ移動", pt: "Mover para baixo", zh: "下移") } else { t!("Сдвинуть вправо", "Move right", ja: "右へ移動", pt: "Mover para a direita", zh: "右移") }), A::Right));
        }
    }
    if !launch.is_empty() {
        let s = fly::start_pinned(&launch);
        items.push((fly::MItem::new(if s { t!("Убрать из Пуска", "Remove from Start", ja: "スタートから削除", pt: "Remover do Iniciar", zh: "从开始菜单移除") } else { t!("Добавить в Пуск", "Add to Start", ja: "スタートに追加", pt: "Adicionar ao Iniciar", zh: "添加到开始菜单") }), A::Start));
    }
    if !wins.is_empty() {
        items.push((fly::MItem::new(if wins.len() > 1 { t!("Закрыть все окна", "Close all windows", ja: "すべてのウィンドウを閉じる", pt: "Fechar todas as janelas", zh: "关闭所有窗口") } else { t!("Закрыть окно", "Close window", ja: "ウィンドウを閉じる", pt: "Fechar janela", zh: "关闭窗口") }).hint("Alt+F4").sep(), A::Close));
        items.push((fly::MItem::new(t!("Завершить процесс", "End process", ja: "プロセスを終了", pt: "Finalizar processo", zh: "结束进程")).danger(), A::Kill));
    }
    let acts: Vec<A> = items.iter().map(|x| x.1).collect();
    let items = items.into_iter().map(|x| x.0).collect();
    let first_pid = wins.first().map_or(0, |&w| { let mut pid = 0; GetWindowThreadProcessId(w, &mut pid); pid });
    let x = over.map_or_else(|| tip_cx(&bar_layout(hwnd), h), |o| o.0);
    let pick = move |i| {
        match acts.get(i).copied() {
            Some(A::Win(w)) => {
                bring(w);
            }
            Some(A::Open) => open(&wide(&launch)),
            Some(A::Pin) => {
                // by path, not by the index seen when the menu opened: PINS may have changed meanwhile
                match PINS.with_borrow(|p| p.iter().position(|x| !lnk.is_empty() && wstr_of(&x.lnk) == lnk)) {
                    Some(p) => unpin(p),
                    None if lnk.is_empty() => pin_exe(&exe, &proc_args(first_pid)),
                    None => {}
                }
                refresh_buttons(); // the buttons hold indices into PINS: a stale one would index past the end on the next paint
            }
            Some(a @ (A::Left | A::Right)) => {
                // by path again; the new order is saved and load_pins takes it
                if let Some(p) = PINS.with_borrow(|p| p.iter().position(|x| wstr_of(&x.lnk) == lnk)) {
                    let to = if matches!(a, A::Left) { p.wrapping_sub(1) } else { p + 1 };
                    if PINS.with_borrow_mut(|v| (to < v.len()).then(|| v.swap(p, to))).is_some() {
                        let pins: Vec<DragButton> = PINS.with_borrow(|v| v.iter().map(|p| DragButton::Pin(p.lnk.clone())).collect());
                        BUTTON_ORDER.with_borrow_mut(|order| {
                            let mut pins = pins.into_iter();
                            for entry in order.iter_mut() { if matches!(entry, DragButton::Pin(_)) { if let Some(pin) = pins.next() { *entry = pin; } } }
                        });
                        save_pin_order();
                        refresh_buttons();
                    }
                }
            }
            Some(A::Start) => fly::start_toggle(&launch),
            Some(A::Close) => wins.iter().for_each(|&w| close_window(w)),
            Some(A::Kill) => {
                let mut pids: Vec<u32> = wins
                    .iter()
                    .map(|&w| {
                        let mut pid = 0u32;
                        GetWindowThreadProcessId(w, &mut pid);
                        pid
                    })
                    .collect();
                pids.sort_unstable();
                pids.dedup(); // several windows of one app: one kill (and at most one UAC prompt), not one per window
                for pid in pids {
                    let p = OpenProcess(1, 0, pid); // PROCESS_TERMINATE; works on elevated apps when the bar itself runs elevated
                    if p.is_null() || TerminateProcess(p, 1) == 0 {
                        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide("taskkill.exe").as_ptr(), wide(&format!("/F /T /PID {pid}")).as_ptr(), null(), SW_HIDE);
                    }
                    if !p.is_null() {
                        CloseHandle(p);
                    }
                }
            }
            None => {}
        }
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
    };
    if let Some(f) = frame {
        fly::menu_on(x, f, Some((icon, "", name, sub)), items, pick)
    } else {
        match over {
            Some((_, bottom)) => fly::menu_over(x, bottom, Some((icon, "", name, sub)), items, pick),
            None => fly::menu(x, Some((icon, "", name, sub)), items, pick),
        }
    }
}

fn pin_dir() -> PathBuf {
    appdata_file(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
}

unsafe fn unpin(i: usize) {
    let Some(p) = PINS.with_borrow_mut(|p| (i < p.len()).then(|| p.remove(i))) else { return };
    let n = p.lnk.iter().position(|&c| c == 0).unwrap_or(p.lnk.len());
    // remembered, or the next start would bring it back from the Windows taskbar's list
    let key = pin_key(&p.lnk);
    if !key.0.is_empty() {
        let mut t = std::fs::read_to_string(unpinned_file()).unwrap_or_default();
        t.push_str(&key_line(&key));
        t.push('\n');
        let _ = std::fs::create_dir_all(appdata_file("topbar-taskband"));
        let _ = std::fs::write(unpinned_file(), t);
    }
    let _ = std::fs::remove_file(String::from_utf16_lossy(&p.lnk[..n]));
    DestroyIcon(p.icon);
}

/// Arguments of a shortcut ("" if none).
unsafe fn lnk_args(lnk: &[u16]) -> String {
    (|| -> Option<String> {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
        let mut b = [0u16; 2048];
        sl.GetArguments(&mut b).ok()?;
        Some(wstr_of(&b))
    })()
    .unwrap_or_default()
}

/// What a running process was started with, minus the exe (e.g. `--profile-directory="Profile 2"`).
fn proc_args(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    // the PEB first (microseconds); WMI only for a process that cannot be opened for reading
    let cl = rustshell_common::proc::cmdline(pid).or_else(|| wmi::string(r"root\cimv2", &format!("SELECT CommandLine FROM Win32_Process WHERE ProcessId={pid}"), "CommandLine"));
    let cl = cl.map(|c| c.trim().to_string()).unwrap_or_default();
    let rest = match cl.strip_prefix('"') {
        Some(r) => r.split_once('"').map_or("", |x| x.1),
        None => cl.split_once(' ').map_or("", |x| x.1),
    };
    rest.trim().to_string()
}

/// Pins an app: a shortcut to its exe (with `args`) in the folder where Windows keeps taskbar pins.
/// A dropped .lnk is copied as it is, so its arguments (browser profile) and icon stay. Already pinned (same target and
/// arguments) = nothing.
unsafe fn pin_exe(path: &str, args: &str) {
    let is_lnk = path.to_lowercase().ends_with(".lnk");
    // targets are compared with exe_of(), which is lower-case
    let exe = if is_lnk { lnk_target(&wide(path)) } else { path.to_lowercase() };
    let args = if is_lnk { lnk_args(&wide(path)) } else { args.to_string() };
    let exe = exe.as_str();
    if exe.is_empty() || PINS.with_borrow(|p| p.iter().any(|p| p.target == exe && p.args == args)) {
        return;
    }
    let stem = std::path::Path::new(if is_lnk { path } else { exe }).file_stem().unwrap_or_default().to_string_lossy().to_string();
    let name: String = stem.chars().enumerate().map(|(i, c)| if i == 0 { c.to_ascii_uppercase() } else { c }).collect();
    let _ = std::fs::create_dir_all(pin_dir());
    // a free name: two pins of one exe with different arguments (two browser profiles) must not overwrite each other
    let Some(file) = (1..).map(|n| pin_dir().join(if n == 1 { format!("{name}.lnk") } else { format!("{name} ({n}).lnk") })).find(|p| !p.exists()) else { return };
    let lnk = wide(&file.to_string_lossy());
    let ok = if is_lnk && std::fs::copy(path, &file).is_ok() {
        Some(())
    } else {
        (|| -> Option<()> {
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            sl.SetPath(PCWSTR(wide(exe).as_ptr())).ok()?;
            if !args.is_empty() {
                sl.SetArguments(PCWSTR(wide(&args).as_ptr())).ok()?;
            }
            sl.cast::<IPersistFile>().ok()?.Save(PCWSTR(lnk.as_ptr()), true).ok()
        })()
    };
    if ok.is_some() {
        // pinned again: no longer on the unpinned list
        let line = key_line(&(exe.to_string(), args.to_lowercase()));
        if let Ok(t) = std::fs::read_to_string(unpinned_file()) {
            let _ = std::fs::write(unpinned_file(), t.lines().filter(|l| *l != line).map(|l| format!("{l}\n")).collect::<String>());
        }
        let icon = lnk_icon(&lnk, exe);
        PINS.with_borrow_mut(|p| p.push(Pin { lnk, target: exe.to_string(), args, aumid: String::new(), icon }));
    }
}

/// Files dropped on the bar: on the Start button they are added to Start (the panel opens and the new row pulses),
/// anywhere else they are pinned to the bar.
unsafe fn on_drop(hwnd: HWND, hd: HDROP) {
    let mut pt: POINT = zeroed();
    DragQueryPoint(hd, &mut pt);
    let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
    let files: Vec<String> = (0..n)
        .map(|i| {
            let len = DragQueryFileW(hd, i, null_mut(), 0) as usize;
            let mut b = vec![0u16; len + 1];
            DragQueryFileW(hd, i, b.as_mut_ptr(), b.len() as u32);
            String::from_utf16_lossy(&b[..len])
        })
        .collect();
    DragFinish(hd);
    let h = hit(hwnd, pt.x, pt.y);
    press(if h == NONE { 0 } else { h });
    if h == 0 {
        let added: Vec<&String> = files.iter().filter(|f| fly::start_pin(f)).collect();
        let name = |p: &str| std::path::Path::new(p).file_stem().unwrap_or_default().to_string_lossy().to_string();
        if !fly::is_open(fly::Kind::Start) {
            fly::toggle(fly::Kind::Start);
        }
        fly::note(&match added.len() {
            0 => "Already in Start".to_string(),
            1 => format!("Added to Start: {}", name(added[0])),
            n => format!("Added {n} items to Start"),
        });
    } else {
        files.iter().for_each(|f| pin_exe(f, ""));
        refresh_buttons();
    }
    InvalidateRect(hwnd, null(), 0);
}

/// One line per file dropped on a dock icon, in %TEMP%\topbar-dock.log: the icon's index, the file and what it resolves to.
/// A silent no-op there is otherwise invisible: the shell has already taken the file back by the time the drop returns.
fn log_drop(h: i32, file: &str, target: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("topbar-dock.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 200_000) {
        return; // a runaway log is worse than none
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "h={h} file={file} -> {target}");
    }
}

/// Opens `file` in the app of button `h`: a file dropped on a dock icon starts in that app, as it does on a Mac. The pinned
/// shortcut's own target comes first (a Store app's shortcut names an AppUserModelID and its path is the package's exe), the
/// running window's exe second.
unsafe fn open_with(h: i32, file: &str) {
    let (pin, exe) = BTNS.with_borrow(|b| b.get(h as usize).map(|b| (b.pin, b.wins.first().map_or(String::new(), |&w| exe_of(w)))).unwrap_or((None, String::new())));
    let target = pin
        .and_then(|p| PINS.with_borrow(|p2| p2.get(p).map(|x| if x.target.is_empty() { wstr_of(&x.lnk) } else { x.target.clone() })))
        .filter(|s| !s.is_empty())
        .unwrap_or(exe);
    if target.is_empty() {
        log_drop(h, file, "empty target");
        return;
    }
    log_drop(h, file, &target);
    AllowSetForegroundWindow(u32::MAX);
    ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&target).as_ptr(), wide(&format!("\"{file}\"")).as_ptr(), null(), SW_SHOWNORMAL);
}

/// The junk remover (purge, installed on request): lists what it would delete and asks for YES in its own elevated console.
pub(crate) fn purge_installed() -> bool {
    std::env::var_os("ProgramFiles").is_some_and(|pf| PathBuf::from(pf).join(r"purge\purge.exe").is_file())
}

unsafe fn open_purge() {
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let exe = PathBuf::from(pf).join(r"purge\purge.exe");
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&exe.to_string_lossy()).as_ptr(), wide("--ask").as_ptr(), null(), SW_SHOWNORMAL);
    }
}

/// Our own task manager (rtaskmgr-win32) when it is installed; the stock one only when it is not.
unsafe fn open_taskmgr() {
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let exe = PathBuf::from(pf).join(r"rtaskmgr\rtaskmgr-win32.exe");
        if exe.is_file() {
            open(&wide(&exe.to_string_lossy()));
            return;
        }
    }
    open(&wide(&format!(r"{}\System32\taskmgr.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))));
}

unsafe fn open_cleaner() {
    let Some(pf) = std::env::var_os("ProgramFiles") else { return };
    let exe = PathBuf::from(pf).join(r"rtaskmgr\rs-du.exe");
    if exe.is_file() {
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&exe.to_string_lossy()).as_ptr(), wide("C: --clean --ask").as_ptr(), null(), SW_SHOWNORMAL);
    }
}

unsafe extern "system" fn find_launcher(h: HWND, lp: LPARAM) -> i32 {
    let mut cls = [0u16; 32];
    let n = GetClassNameW(h, cls.as_mut_ptr(), 32).max(0) as usize;
    if String::from_utf16_lossy(&cls[..n]) == "rs_launcher" {
        *(lp as *mut HWND) = h;
        return 0;
    }
    1
}

/// Asks the running rs-launcher to show itself by sending the message its Alt+Space hotkey produces.
/// Faking the key presses did not reliably reach it from this (elevated) process. false = it is not running.
unsafe fn open_launcher() -> bool {
    let mut h: HWND = null_mut();
    EnumWindows(Some(find_launcher), &mut h as *mut _ as LPARAM);
    if h.is_null() {
        return false;
    }
    AllowSetForegroundWindow(u32::MAX); // else no focus, so no click-outside close (#292)
    PostMessageW(h, WM_HOTKEY, 1, (MOD_ALT | MOD_NOREPEAT) as isize | ((VK_SPACE as isize) << 16));
    true
}

/// Right click on Start: the Win+X menu (Explorer's own is gone with the bar).
unsafe fn start_menu() {
    let bar = BAR.load(Relaxed) as HWND;
    // (label in ru/en/ja/pt/zh, target); "!" targets are actions of ours, the rest goes through `open`
    let tools: [(&str, &str, &str, &str, &str, &str); 15] = [
        ("Приложения и возможности", "Apps and Features", "アプリと機能", "Aplicativos e Recursos", "应用和功能", "ms-settings:appsfeatures"),
        ("Электропитание", "Power Options", "電源オプション", "Opções de Energia", "电源选项", "powercfg.cpl"),
        ("Просмотр событий", "Event Viewer", "イベント ビューアー", "Visualizador de Eventos", "事件查看器", "eventvwr.msc"),
        ("Система", "System", "システム", "Sistema", "系统", "ms-settings:about"),
        ("Диспетчер устройств", "Device Manager", "デバイス マネージャー", "Gerenciador de Dispositivos", "设备管理器", "devmgmt.msc"),
        ("Сетевые подключения", "Network Connections", "ネットワーク接続", "Conexões de Rede", "网络连接", "ms-settings:network"),
        ("Управление дисками", "Disk Management", "ディスクの管理", "Gerenciamento de Disco", "磁盘管理", "diskmgmt.msc"),
        ("Управление компьютером", "Computer Management", "コンピューターの管理", "Gerenciamento do Computador", "计算机管理", "compmgmt.msc"),
        ("Терминал", "Terminal", "ターミナル", "Terminal", "终端", "!term"),
        ("Диспетчер задач", "Task Manager", "タスク マネージャー", "Gerenciador de Tarefas", "任务管理器", "!taskmgr"),
        ("Параметры", "Settings", "設定", "Configurações", "设置", "ms-settings:"),
        ("Проводник", "File Explorer", "エクスプローラー", "Explorador de Arquivos", "文件资源管理器", "!explorer"),
        ("Выполнить", "Run", "ファイル名を指定して実行", "Executar", "运行", "!run"),
        ("Рабочий стол", "Desktop", "デスクトップ", "Área de Trabalho", "桌面", "!desktop"),
        ("Представление задач", "Task View", "タスク ビュー", "Visão de Tarefas", "任务视图", "!taskview"),
    ];
    let power = [("Блокировка", "Lock", "ロック", "Bloquear", "锁定", "!lock"), ("Сон", "Sleep", "スリープ", "Suspender", "睡眠", "!sleep"), ("Перезагрузка", "Restart", "再起動", "Reiniciar", "重启", "!restart"), ("Завершение работы", "Shut down", "シャットダウン", "Desligar", "关机", "!shutdown")];
    let mut items = Vec::new();
    let mut targets = Vec::new();
    for (i, (ru, en, ja, pt, zh, to)) in tools.iter().chain(power.iter()).enumerate() {
        let it = fly::MItem::new(t!(*ru, *en, ja: *ja, pt: *pt, zh: *zh));
        items.push(if i == tools.len() { it.sep() } else { it });
        targets.push(*to);
    }
    let head = (null_mut(), "\u{E700}", t!("Пуск", "Start", ja: "開始", pt: "Iniciar", zh: "启动").to_string(), String::new());
    fly::menu(tip_cx(&bar_layout(bar), 0), Some(head), items, move |i| {
        let Some(&to) = targets.get(i) else { return };
        let quiet = |c: &mut Command| { let _ = c.creation_flags(NO_WINDOW).spawn(); };
        match to {
            "!term" => {
                let wt = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| p.is_file());
                open(&wide(if wt.is_some() { "wt.exe" } else { "powershell.exe" }));
            }
            "!run" => run_box(),
            "!taskmgr" => open_taskmgr(),
            // "Explorer" opens this system's file manager on This PC, not Explorer.exe (only if it is not installed)
            "!explorer" => {
                let rx = std::env::var_os("ProgramFiles").map(|pf| PathBuf::from(pf).join(r"rust-explorer\rust-explorer.exe")).filter(|p| p.is_file());
                match rx {
                    Some(rx) => quiet(Command::new(rx).args([r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"])),
                    None => open(&wide("shell:MyComputerFolder")),
                }
            }
            "!desktop" => rustshell_common::desktop::toggle(),
            "!taskview" => keys(&[VK_LWIN, VK_TAB]), // virtual desktops (#83)
            "!lock" => quiet(Command::new("rundll32.exe").args(["user32.dll,LockWorkStation"])),
            "!sleep" => fly::sleep_now(),
            // the same confirmation card the bar's power buttons use, not an immediate shutdown
            "!restart" => power_click(POW_R),
            "!shutdown" => power_click(POW_S),
            _ => open(&wide(to)),
        }
    });
}

/// Puts the open, not minimized windows side by side in the work area.
/// A window dropped with the pointer on the screen edge snaps (Windows 11 style): left / right edge = that half of the monitor's
/// work area, top edge = maximized. Only resizable windows; without Explorer nothing else does this.
unsafe extern "system" fn snap_proc(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, w: HWND, id: i32, _: i32, _: u32, _: u32) {
    if id != 0 || w.is_null() {
        return;
    }
    if ev == 0x000A {
        // the drag starts: its size, so that the end can tell a move (magnet) from a resize (left alone)
        let r = frame(w);
        DRAG_SIZE.set((r.right - r.left, r.bottom - r.top));
        return;
    }
    if IsWindowVisible(w) == 0 || IsZoomed(w) != 0 {
        return;
    }
    if stick() && !edge_snap(w) {
        let r = frame(w);
        if DRAG_SIZE.get() == (r.right - r.left, r.bottom - r.top) {
            magnet_window(w, r);
        }
        return;
    }
    if GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME == 0 {
        return;
    }
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let (m, a) = (mi.rcMonitor, mi.rcWork);
    let half = (a.right - a.left) / 2;
    if pt.y <= m.top + 1 {
        ShowWindow(w, SW_MAXIMIZE);
    } else if pt.x <= m.left + 1 {
        SetWindowPos(w, null_mut(), a.left, a.top, half, a.bottom - a.top, SWP_NOZORDER | SWP_NOACTIVATE);
    } else if pt.x >= m.right - 2 {
        SetWindowPos(w, null_mut(), a.left + half, a.top, half, a.bottom - a.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

// ---------- window magnet (#133): a dragged window that ends near a screen edge or another window's edge sticks to it ----------

thread_local! {
    static DRAG_SIZE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}
/// Windows snap to the screen edges and to each other. Kept in the shared style store (%APPDATA%\topbar-stick.txt), so
/// Settings can flip the same switch, and re-read once a second: a change there must not wait for the next logon.
pub(crate) fn stick() -> bool {
    rustshell_common::style::stick()
}

/// Would the edge snap above take this drop (the pointer on a screen edge)?
unsafe fn edge_snap(w: HWND) -> bool {
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
        && GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME != 0
        && (pt.y <= mi.rcMonitor.top + 1 || pt.x <= mi.rcMonitor.left + 1 || pt.x >= mi.rcMonitor.right - 2)
}

/// The window's visible frame (without the invisible resize borders Windows 10/11 add around it).
unsafe fn frame(w: HWND) -> RECT {
    let mut r: RECT = zeroed();
    if DwmGetWindowAttribute(w, 9, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) != 0 {
        GetWindowRect(w, &mut r); // DWMWA_EXTENDED_FRAME_BOUNDS failed
    }
    r
}

/// How far to move `r` so that its nearest edge within `d` px lands on one of the edges (0 when none is that close).
/// `xs`/`ys`: the vertical / horizontal lines it may stick to.
fn magnet(r: RECT, xs: &[i32], ys: &[i32], d: i32) -> (i32, i32) {
    let best = |a: i32, b: i32, es: &[i32]| es.iter().flat_map(|&e| [e - a, e - b]).filter(|v| v.abs() <= d).min_by_key(|v| v.abs()).unwrap_or(0);
    (best(r.left, r.right, xs), best(r.top, r.bottom, ys))
}

unsafe fn magnet_window(w: HWND, r: RECT) {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return;
    }
    let a = mi.rcWork;
    let (mut xs, mut ys) = (vec![a.left, a.right], vec![a.top, a.bottom]);
    // the other windows' edges: only those beside this one (overlapping along the other axis), so a far window does not pull
    let mut v: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut v as *mut _ as LPARAM);
    for o in v.into_iter().filter(|&o| o != w && IsIconic(o) == 0 && IsZoomed(o) == 0) {
        let f = frame(o);
        if f.top < r.bottom && f.bottom > r.top {
            xs.extend([f.left, f.right]);
        }
        if f.left < r.right && f.right > r.left {
            ys.extend([f.top, f.bottom]);
        }
    }
    let (dx, dy) = magnet(r, &xs, &ys, sc(14));
    if (dx, dy) != (0, 0) {
        let mut wr: RECT = zeroed();
        GetWindowRect(w, &mut wr);
        SetWindowPos(w, null_mut(), wr.left + dx, wr.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Win+1..9: opens the n-th app button's pin, or brings its window up (a second press on the only window minimizes it,
/// with several windows each press moves on to the next one).
unsafe fn win_num(n: usize) {
    let Some((wins, pin)) = BTNS.with_borrow(|b| b.get(n + 1).map(|b| (b.wins.clone(), b.pin))) else { return };
    if wins.is_empty() {
        if let Some(l) = pin.and_then(|p| PINS.with_borrow(|p2| p2.get(p).map(|x| x.lnk.clone()))) {
            open(&l);
        }
        return;
    }
    let i = wins.iter().position(|&w| w == GetForegroundWindow());
    let w = i.map_or(wins[0], |i| wins[(i + 1) % wins.len()]);
    if wins.len() == 1 && i.is_some() {
        note_minimize(w);
        ShowWindow(w, SW_MINIMIZE);
    } else {
        bring(w);
    }
}

unsafe fn tile_windows() {
    let wins: Vec<HWND> = BTNS.with_borrow(|b| b.iter().flat_map(|b| b.wins.iter().copied()).filter(|&w| IsIconic(w) == 0).collect());
    if wins.is_empty() {
        return;
    }
    let mut wa: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0);
    for &w in &wins {
        ShowWindow(w, SW_RESTORE); // a maximized window ignores tiling
    }
    TileWindows(null_mut(), MDITILE_VERTICAL, &wa, wins.len() as u32, wins.as_ptr());
}

unsafe fn click(h: i32, left: bool, mid: bool) {
    match h {
        SEARCH if left => {
            // our search (rs-launcher listens for Alt+Space); without it the Start panel's own search
            let exe = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"rs-search\rs-launcher.exe")).filter(|p| p.is_file());
            if let Some(exe) = exe {
                if !open_launcher() {
                    // killed: restart it; faked Alt+Space opens the window menu (#291)
                    let _ = i18n::launch::program(&exe.to_string_lossy());
                    fly::toggle(fly::Kind::Start);
                }
            } else {
                fly::toggle(fly::Kind::Start);
            }
        }
        // virtual desktops (#83). Task View lives in explorer's shell: without it Win+Tab does nothing (#120), so the button
        // opens our window grid instead (the Alt+Tab one: click a card, arrows + Enter, Esc or the button again closes)
        TASKVIEW if left && !find_other("Shell_TrayWnd").is_null() => keys(&[VK_LWIN, VK_TAB]),
        TASKVIEW if left => {
            if IsWindowVisible(SWWND.get()) != 0 {
                SWITCHING.store(false, Relaxed);
                alt_done(true);
            } else {
                SWITCHING.store(true, Relaxed);
                alt_tab(false);
            }
        }
        // left: the language picker; right: straight to the next one (Win+Space is explorer's, gone under rs-shell)
        LANG if left => lang_menu(BAR.load(Relaxed) as HWND),
        LANG => next_lang(BAR.load(Relaxed) as HWND, false),
        WIFI_I => fly::toggle_click(if left { fly::Kind::Quick } else { fly::Kind::Wifi }), // right click: the network list
        VOL_I | BAT_I => fly::toggle_click(fly::Kind::Quick),
        // the level comes from the system's Bluetooth page and that page is where it is explained: click opens it
        // any device cell opens the page the levels come from: the tooltip already says which device it was
        // ...except when the bar had no room for a cell per device and folded them into one: then the click lists them
        i if is_bt(i) && bt_shown() < btbat::count().max(0) => bt_menu(BAR.load(Relaxed) as HWND),
        i if is_bt(i) => open(&wide("ms-settings:bluetooth")),
        CLOCK if left => fly::toggle_click(fly::Kind::Cal),
        CLOCK => {
            // right click: like Windows 11, a menu with the date and time and notification settings (#126)
            let items = vec![
                fly::MItem::new(t!("Настройка даты и времени", "Adjust date and time", ja: "日付と時刻を調整する", pt: "Ajustar data e hora")),
                fly::MItem::new(t!("Параметры уведомлений", "Notification settings", ja: "通知の設定", pt: "Configurações de notificação")),
            ];
            fly::menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), CLOCK), None, items, |i| {
                if i == 0 {
                    // the classic applet opens at once with or without Explorer; the Settings page needs Explorer started first
                    let _ = Command::new("control.exe").arg("timedate.cpl").creation_flags(NO_WINDOW).spawn();
                } else {
                    open(&wide("ms-settings:notifications"));
                }
            });
        }
        SHOWDESK if left => rustshell_common::desktop::toggle(),
        POW_R | POW_S if left => power_click(h),
        TAPP..=-900 => {
            let slot = (h - TAPP) as usize;
            if slot == 0 {
                if left {
                    fly_toggle();
                }
            } else if mid {
                if let Some(k) = bar_idx().get(slot - 1).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| x.key.clone()))) {
                    toggle_shown(&k); // back into the flyout
                }
            } else {
                let cell = bar_idx().get(slot - 1).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| (x.key.clone(), x.hwnd, x.uid, x.cb, x.ver))));
                match cell {
                    // the bar's own hot-plug icon: there is no app to hand the click to, so the list is shown here
                    Some((k, _, _, _, _)) if k == hotplug::KEY => hotplug::menu(tip_cx(&bar_layout(BAR.load(Relaxed) as HWND), h)),
                    Some((_, hwnd, uid, cb, ver)) => tray_click((hwnd, uid, cb, ver), left),
                    None => {}
                }
            }
        }
        0 if left => fly::toggle_click(fly::Kind::Start),
        0 => start_menu(),
        MORE if left => more_menu(BAR.load(Relaxed) as HWND),
        h if menubar::owns(h) => menubar::activate(BAR.load(Relaxed) as HWND, h),
        1.. => {
            let (wins, lnk) = BTNS.with_borrow(|b| b.get(h as usize).map(|b| (b.wins.clone(), b.pin.and_then(|p| PINS.with_borrow(|p2| p2.get(p).map(|x| x.lnk.clone()))))).unwrap_or_default());
            match (wins.first(), left) {
                // not running: launch the pinned app (a Store app may have updated since the pins were loaded)
                (None, true) => lnk.iter().for_each(|l| {
                    PINS.with_borrow_mut(|p| p.iter_mut().filter(|x| x.lnk == *l).for_each(|x| x.target = fix_msix_pin(l, &x.target).unwrap_or(std::mem::take(&mut x.target))));
                    open(l)
                }),
                (Some(&w), false) => close_window(w), // right / middle click
                // several windows of one app: pick which one (the same list the right-click menu opens with)
                (Some(_), true) if wins.len() > 1 => app_menu(BAR.load(Relaxed) as HWND, h),
                (Some(&w), true) => {
                    // like the Windows taskbar: the active app's button minimizes it, a minimized one restores, any other raises
                    let fg = GetForegroundWindow();
                    if wins.contains(&fg) && IsIconic(fg) == 0 {
                        note_minimize(fg);
                        ShowWindow(fg, SW_MINIMIZE);
                    } else {
                        bring(w);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

#[repr(C)]
struct ShellHookInfo {
    hwnd: HWND,
    rc: RECT,
}

/// HSHELL_GETMINRECT: a window is minimizing / restoring and asks where its taskbar button is: the shrink animation
/// flies there instead of to the bottom left corner of the screen.
unsafe fn min_rect(info: *mut ShellHookInfo, bar: HWND) {
    let w = (*info).hwnd;
    // a window on another screen: its animation goes to the button on that screen's bar, not across the desk to this one
    if let Some([l, t, r, b]) = second::button_on(w) {
        (*info).rc = RECT { left: l, top: t, right: r, bottom: b };
        return;
    }
    let l = bar_layout(bar);
    let exe = exe_of(w);
    let i = BTNS.with_borrow(|b| b.iter().position(|b| b.wins.contains(&w)).or_else(|| b.iter().position(|b| !exe.is_empty() && b.wins.first().is_some_and(|&x| exe_of(x) == exe))));
    let x = match i {
        Some(i) if (i as i32) < shown_n() => l.btn_pos(i as i32),
        // its button is not on the row (it sits in the "more" chip): the middle of the bar is the closest thing to a place
        _ => (l.x0 + l.apps.0) / 2,
    };
    if vert() {
        let left = bar_x() + sc(4);
        (*info).rc = RECT { left, top: x, right: left + bar_h() - sc(8), bottom: x + l.bw };
        return;
    }
    let (top, x) = (bar_top() + sc(4), x + bar_x_w().0);
    (*info).rc = RECT { left: x, top, right: x + l.bw, bottom: top + bar_h() - sc(8) };
}

/// Screen x of the middle of a bar element, for its tooltip and menus.
unsafe fn tip_cx(l: &Layout, h: i32) -> i32 {
    // along the bar: screen x for a bottom bar, screen y for a side bar
    (if vert() { 0 } else { bar_x_w().0 }) + match h {
        appmenu::CLOSE | appmenu::MINI | appmenu::ZOOM => appmenu::pos_of(h).map_or(0, appmenu::dot_cx), // the window's buttons, beside its title
        SEARCH => l.x0 + l.lead_w / 2,
        TASKVIEW => l.x0 + (l.lead_w + l.lead_gap) + l.lead_w / 2,
        CLOCK => (l.clock.0 + l.clock.1) / 2,
        SHOWDESK => l.clock.1 + sc(3),
        POW_R | POW_S => l.power.0 + power_keys().iter().position(|&k| k == h).unwrap_or(0) as i32 * sc(32) + sc(16),
        LANG => l.sys.0 + sc(21),
        WIFI_I => l.sys.0 + sc(58),
        VOL_I => l.sys.0 + sc(90),
        // the middle of the cell under the pointer, so the tip sits over the device it describes
        i if is_bt(i) => l.sys.0 + sc(SYS_LANG + SYS_WIFI + SYS_VOL) + sc(SYS_BT) * ((BT_I - i) * 2 + 1) / 2,
        BAT_I => l.sys.0 + sc(130),
        MORE => more_x(l).map_or(l.apps.0 - sc(12), |x| x + l.bw / 2),
        t if (TAPP..TAPP + 100).contains(&t) => l.apps.0 + (t - TAPP) * sc(24) + sc(12),
        i => l.btn_pos(i) + l.bw / 2,
    }
}

unsafe fn bar_layout(hwnd: HWND) -> Layout {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    layout(if vert() { r.bottom } else { r.right })
}

/// Registers the bar as an appbar with explorer (again after explorer restarts: its list starts empty).
unsafe fn appbar_new(hwnd: HWND) {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    ab.uCallbackMessage = CALLBACK;
    SHAppBarMessage(ABM_NEW, &mut ab);
    EXP_TRAY.set(tray()[0]);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == SH_MSG.get() {
        if wp == 5 && lp != 0 {
            min_rect(lp as *mut ShellHookInfo, hwnd); // HSHELL_GETMINRECT
            return 1;
        }
        let w = lp as HWND;
        match wp {
            0x8006 => FLASH.with_borrow_mut(|f| if !f.contains(&w) { f.push(w) }), // HSHELL_FLASH
            4 | 0x8004 => {
                // the app is in front now: whatever its tray icon shows from here on is what "read" looks like
                FLASH.with_borrow_mut(|f| f.retain(|&x| x != w));
                let exe = exe_of(w);
                if is_wechat(&exe) {
                    WECHAT_FG.store(GetTickCount64(), Relaxed); // reading writes the database too: not a new message
                    wechat_unread(false);
                }
                tray_read(exe);
            }
            2 => FLASH.with_borrow_mut(|f| f.retain(|&x| x != w)), // destroyed: its tray icon is another matter, kept
            _ => return 0,
        }
        InvalidateRect(hwnd, null(), 0);
        second::invalidate();
        return 0;
    }
    if msg != 0 && msg == TB_MSG.get() {
        // also our own announce(): act only when explorer's taskbar is a new window (explorer restarted / came back)
        let t = tray()[0];
        if !t.is_null() && t != EXP_TRAY.get() {
            appbar_new(hwnd);
            hide_taskbar();
            place(hwnd);
        }
        return 0;
    }
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        WM_TIMER if wp == 2 => {
            KillTimer(hwnd, 2);
            let h = HOT.get();
            if h != NONE && !fly::any_open() {
                let cx = tip_cx(&bar_layout(hwnd), h);
                // an app button with windows shows their live previews (#92), anything else its tip
                if !thumbs::show_preview(h, cx) {
                    thumbs::hide_preview();
                    show_tip(tip_text(h), cx);
                }
            }
        }
        WM_TIMER if wp == 6 => {
            // a tick that was already due before the tip on screen went up must not take it down again
            let due = TIP_DUE.get();
            let now = now_ms();
            if now < due {
                SetTimer(hwnd, 6, (due - now).min(u32::MAX as u64) as u32, None);
            } else {
                hide_tip(hwnd); // the volume readout after a wheel turn, a screenshot's notice
            }
        }
        WM_TIMER if wp == 3 => fs_update(hwnd),
        WM_TIMER if wp == 7 => {
            KillTimer(hwnd, 7);
            let (tid, before, next) = LANG_TRY.get();
            if GetKeyboardLayout(tid) as usize == before && !EXPLORER_UP.load(Relaxed) {
                // no explorer, so no system switcher to fall back on: ask the app's top-level window as well (some apps
                // only listen there, not on the focused child)
                PostMessageW(app_window(), WM_INPUTLANGCHANGEREQUEST, 0, next as isize);
            } else if GetKeyboardLayout(tid) as usize == before {
                let w = app_window();
                if GetForegroundWindow() != w {
                    force_fg(w); // Win+Space switches the window in front: put the app back there first
                }
                keys(&[VK_LWIN, VK_SPACE]); // the app ignored the request: the system switcher always works (with explorer)
            }
            InvalidateRect(hwnd, null(), 0); // the label shows the new language right away
        }
        WM_TIMER if wp == 4 => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_TIMER if wp == 5 => bar_step(hwnd),
        WIN_START => fly::toggle(fly::Kind::Start),
        ALT_TAB => alt_tab(wp == 1),
        WIN_NUM => win_num(wp),
        WIN_X => start_menu(),
        WIN_V => {
            let (x, w) = bar_x_w();
            hist::show(hwnd, x + w / 2);
        }
        0x031D => hist::on_update(hwnd), // WM_CLIPBOARDUPDATE
        NEXT_LANG => next_lang(hwnd, wp == 1),
        TILE_WINDOWS => tile_windows(),
        ALT_UP if wp == 2 => alt_close(),
        ALT_UP => alt_done(wp == 1),
        // PrtSc: the snipper, as Windows 11 opens it — the toolbar first, the pixels on a click (see clip.rs)
        SNIP if wp == 1 => clip::start(),
        SNIP if wp == 2 => clip_notice(hwnd),
        SNIP => clip::start(),
        VOLKEY => {
            if wp == 2 { toggle_mute() } else { add_volume(if wp == 0 { 4 } else { -4 }) }
            KillTimer(hwnd, 2);
            show_tip(vol_tip(), tip_cx(&bar_layout(hwnd), VOL_I));
            SetTimer(hwnd, 6, 1200, None);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_DROPFILES => on_drop(hwnd, wp as HDROP),
        WM_TIMER if wp == 8 => {
            // window events since the last look (win_event): one refresh for the whole burst
            KillTimer(hwnd, 8);
            WIN_DIRTY.set(false);
            hide_taskbar_if_shown();
            refresh_windows();
            repaint_if_changed(hwnd, false);
        }
        WM_TIMER if wp == 9 => {
            // a window that has just been maximized hands its bar over at once: the app must not sit there with two title
            // bars while the bar waits for its slow tick
            if appmenu::waiting() {
                appmenu::follow();
                repaint_if_changed(hwnd, true);
            }
            LockWindowUpdate(null_mut()); // the last word on a window move_event locked: it draws again from here on
        }
        update::READY => {
            // the look found a newer release: offer it (lp is the boxed (newest, installed))
            let (v, cur) = *Box::from_raw(lp as *mut (String, String));
            update::prompt(v, cur);
        }
        update::RESTART => {
            // the updater put a newer release in place behind this bar's back: offer to restart onto it
            let v = *Box::from_raw(lp as *mut String);
            update::prompt_restart(v);
        }
        TAKE_NOW => {
            // a window has just grown onto the screen (move_event): it hands its bar over right now, in this very pass
            if appmenu::waiting() {
                appmenu::follow();
                repaint_if_changed(hwnd, true);
            }
            LockWindowUpdate(null_mut()); // it draws again either way, taken over or not
            if appmenu::waiting() {
                // the system had not finished growing the window when its first event came: look once more within a frame
                SetTimer(hwnd, 10, 8, None);
            }
        }
        WM_TIMER if wp == 10 => {
            KillTimer(hwnd, 10);
            if appmenu::waiting() {
                appmenu::follow();
                repaint_if_changed(hwnd, true);
            }
        }
        WM_TIMER => {
            hide_taskbar_if_shown();
            // "auto-hide" turned on or off: the work area has to give the strip back (or take it again) at once, or a window
            // maximized before the switch keeps a band of screen it cannot use
            if work_area_drifted() || strip_of() != STRIP.get() { place(hwnd); }
            refresh_status();
            btbat::watch(); // a device that connected or went away is read at once, within the second
            btbat::tick(15_000); // a level every 15 s on a worker thread, which repaints when the list changed
            hotplug::sync(); // a stick plugged in or pulled out: its tray icon follows within the second
            dockbar::sync(); // the macOS dock follows the app buttons and the style
            appmenu::follow(); // a maximized window's title bar and menus live on the bar
            if widgets::poll() {
                // a mod's widget text changed (a file date check, once a second); this tick may run on another window
                InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
            }
            if TICK.get() % 5 == 0 {
                refresh_windows(); // safety net for a window event the hook did not report
            }
            fs_update(hwnd); // style switches (auto-hide, dock) take effect without a window event
            watch_style(); // the Settings window's switches (theme, colours, size, icons, edge) do too
            drag_hover(hwnd);
            keep_in_place(hwnd);
            repaint_if_changed(hwnd, true);
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            BUTTON_DRAG.with_borrow_mut(|d| if let Some(d) = d { if (x - d.start_x).abs() >= sc(4) || (y - d.start_y).abs() >= sc(4) { d.moved = true; } });
            let moving = BUTTON_DRAG.with_borrow(|d| d.as_ref().filter(|d| d.moved).map(|d| d.button.clone()));
            if let Some(from) = moving {
                if let Some(to) = drag_target(hwnd, x, y) { reorder_buttons(from, to); }
                hide_tip(hwnd);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            let h = hit(hwnd, (lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if HOT.replace(h) != h {
                hide_tip(hwnd);
                if h != NONE {
                    SetTimer(hwnd, 2, 450, None);
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            hide_tip(hwnd);
            HOT.set(-1);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_MOUSEWHEEL => {
            add_volume(if (wp >> 16) as i16 > 0 { 2 } else { -2 }); // wheel anywhere on the bar = volume
            press(VOL_I); // the speaker flashes so it is clear what the wheel changed
            KillTimer(hwnd, 2);
            if !fly::any_open() {
                show_tip(vol_tip(), tip_cx(&bar_layout(hwnd), VOL_I)); // and the level shows above it for a moment
                SetTimer(hwnd, 6, 1200, None);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let h = hit(hwnd, x, y);
            if msg == WM_LBUTTONDOWN {
                if let Some(button) = button_key(h) {
                    BUTTON_DRAG.set(Some(ButtonDrag { button, start_x: x, start_y: y, moved: false }));
                    SetCapture(hwnd);
                    hide_tip(hwnd);
                    press(h);
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                // two presses on an empty stretch of the bar in a row: the window this bar answers for zooms or comes back
                // down, the way a double click on its title bar does -- a maximized window's title is on the bar, not on the
                // window. Counted by hand: the class is registered without CS_DBLCLKS, so a double click would otherwise
                // arrive as two ordinary presses and every button on the bar would still answer each of them.
                let now = GetTickCount64() as u32;
                let (was, tx, ty) = TAP.get();
                let twice = h == NONE && now.wrapping_sub(was) <= GetDoubleClickTime() && (x - tx).abs() <= sc(8) && (y - ty).abs() <= sc(8);
                TAP.set(if h == NONE && !twice { (now, x, y) } else { (0, 0, 0) });
                if twice {
                    hide_tip(hwnd);
                    thumbs::hide_preview();
                    if appmenu::toggle_zoom() {
                        InvalidateRect(hwnd, null(), 0);
                        return 0;
                    }
                }
            }
            let x = if vert() { (lp >> 16) as i16 as i32 } else { x }; // position along the bar
            hide_tip(hwnd);
            thumbs::hide_preview();
            if h != NONE {
                press(h);
            }
            if h == NONE && msg == WM_RBUTTONDOWN {
                fly::context_menu(x); // right click on an empty spot
            } else if h >= 1 && msg == WM_RBUTTONDOWN {
                app_menu(hwnd, h);
            } else {
                click(h, msg == WM_LBUTTONDOWN, msg == WM_MBUTTONDOWN);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LBUTTONUP => {
            let drag = BUTTON_DRAG.take();
            if let Some(drag) = drag {
                ReleaseCapture();
                let target = hit(hwnd, (lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
                if drag.moved {
                    if let Some(to) = drag_target(hwnd, (lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32) { reorder_buttons(drag.button, to); }
                    save_button_order();
                } else if button_key(target).as_ref() == Some(&drag.button) {
                    click(target, true, false);
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_CAPTURECHANGED => { if BUTTON_DRAG.take().is_some_and(|d| d.moved) { save_button_order(); } }
        CALLBACK => {
            if wp == ABN_FULLSCREENAPP as usize {
                fs_update(hwnd);
            } else if wp == ABN_POSCHANGED as usize {
                place(hwnd);
            }
        }
        WM_DISPLAYCHANGE => place(hwnd),
        WM_DEVICECHANGE => {
            // a Bluetooth device came or went: read the levels at once instead of waiting out the fifteen seconds, so a headset
            // that disconnects loses its cell and one that connects gets one in the moment the system itself notices
            btbat::device_event(wp as u32);
            if wp == DBT_DEVNODES_CHANGED as usize {
                btbat::tick(0);
                repaint_if_changed(hwnd, true);
            }
        }
        WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {
            if work_area_drifted() { place(hwnd); }
        }
        WM_DESTROY => {
            // a window the bar answers for was left without its own title bar and menu: put both back before going, or it
            // would sit there stripped with nothing left to give them back
            appmenu::give_all_back();
            let mut ab: APPBARDATA = zeroed();
            ab.cbSize = size_of::<APPBARDATA>() as u32;
            ab.hWnd = hwnd;
            SHAppBarMessage(ABM_REMOVE, &mut ab);
            set_work_area(RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }); // ours: give the strip back
            second::release();
            show_taskbar(OLD_STATE.get());
            forget_taskbar_state();
            DestroyWindow(HOST.replace(null_mut()));
            announce(); // icons go back to explorer's tray
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

/// A name the desktop hands out once, and the process that gets it is the bar. A second bar would place its own bars on every
/// screen and fight the first over the work areas, which reads as windows jumping between two rectangles -- so the later
/// process leaves instead. The system gives the name back when the process ends, so a killed bar never blocks the next one and
/// the shell's own supervisor can still bring one up after a crash.
unsafe fn single_instance() -> Option<HANDLE> {
    let h = CreateMutexW(null(), 0, wide("Global\\RustShellTopbar").as_ptr());
    if h.is_null() {
        return Some(null_mut()); // cannot tell one way or the other: a bar is better than no bar at all
    }
    if GetLastError() == ERROR_ALREADY_EXISTS {
        CloseHandle(h);
        return None;
    }
    Some(h)
}

fn main() {
    unsafe {
        if std::env::args().any(|a| a == "--restore") {
            show_taskbar(saved_taskbar_state().unwrap_or(ABS_ALWAYSONTOP as usize));
            forget_taskbar_state();
            set_work_area(RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }); // a killed bar's reserved strip
            second::restore_work_areas();
            announce(); // a killed bar took its tray icons with it; apps re-register with explorer
            return;
        }
        // `topbar --bt-live`: what the stack answers about each paired address, one line each
        if std::env::args().any(|a| a == "--bt-live") {
            for (a, le, s) in btbat::live_probe() {
                println!("{a} {} {s}", if le { "LE" } else { "classic" });
            }
            return;
        }
        // `topbar --bt-keys <instance id>`: every property of one node, to find the flag that says "connected"
        if let Some(id) = std::env::args().skip_while(|a| a != "--bt-keys").nth(1) {
            for (k, v) in btbat::node_keys(&id) {
                println!("{k} = {v}");
            }
            return;
        }
        // `topbar --bt-node <instance id>`: what cfgmgr32 says about one node, to tell a device that is here from a phantom
        if let Some(id) = std::env::args().skip_while(|a| a != "--bt-node").nth(1) {
            println!("{}", btbat::node_probe(&id));
            return;
        }
        // `topbar --bt-watch`: the read the bar itself makes, repeated in one process, to see it settle or flap
        if std::env::args().any(|a| a == "--bt-watch") {
            for n in 0..12 {
                let t0 = std::time::Instant::now();
                let v = btbat::read_once();
                let ms = t0.elapsed().as_millis();
                let cells: Vec<String> = v.iter().map(|d| format!("{} {}% {:?}", d.name, d.pct, d.kind)).collect();
                println!("{n:>2} {ms:>4}ms n={} {}", v.len(), cells.join(" | "));
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
            return;
        }
        // `topbar --bt-battery`: what the bar would show, printed once (a check without the bar running)
        if std::env::args().any(|a| a == "--bt-battery") {
            if let Some(f) = std::env::args().skip_while(|a| a != "--bt-aqs").nth(1) {
                if f == "none" {
                    println!("no filter: {:?}", btbat::query_none());
                    return;
                }
                match btbat::try_filter(&f) {
                    Ok(v) => {
                        println!("{f}: {} devices", v.len());
                        for (name, on, pct, chg, id) in v {
                            println!("  {name:<26} connected={on:?} level={pct:?}{}{}", if chg { " charging" } else { "" }, id.map(|i| format!("\n      {i}")).unwrap_or_default());
                        }
                    }
                    Err(e) => println!("{f}: failed {e:?}"),
                }
                return;
            }
            if std::env::args().any(|a| a == "--all") {
                for (name, on, pct, chg) in btbat::dump() {
                    println!("{name:<28} connected={on:?} level={pct:?}{}{chg}", if chg { " charging" } else { "" });
                }
                return;
            }
            let v = btbat::read_once();
            if v.is_empty() {
                println!("no connected Bluetooth device reports a level");
            }
            for d in v {
                // the kind too: it decides the glyph, so a wrong one is visible here before it reaches the bar
                println!("{}%{}  {:<8} {}", d.pct, if d.charging { " charging" } else { "" }, format!("{:?}", d.kind), d.name);
            }
            return;
        }
        // `topbar --bt-hid`: what the HID tree classes each address as, and the address each node carries (why a glyph is plain)
        if std::env::args().any(|a| a == "--bt-hid") {
            let (map, nodes) = btbat::hid_probe();
            println!("HID raw:");
            for (inst, cls) in btbat::hid_raw() {
                println!("  {inst}  {cls}");
            }
            println!("HID classes:");
            for (addr, k) in map {
                println!("  {addr}  {k:?}");
            }
            println!("node addresses:");
            for (addr, id) in nodes {
                println!("  {:<14} {id}", if addr.is_empty() { "-" } else { &addr });
            }
            return;
        }
        // `topbar --bt-nodes`: every Bluetooth node and its level, to see where a read stops
        if std::env::args().any(|a| a == "--bt-nodes") {
            for (id, pct, name) in btbat::nodes_probe() {
                println!("{:<6} {name:<28} {id}", pct.map(|p| format!("{p:>3}%")).unwrap_or_else(|| "   - ".into()));
            }
            return;
        }
        // `topbar --bt-props <filter>`: every property of the first endpoints, to see which key carries a battery
        if let Some(f) = std::env::args().skip_while(|a| a != "--bt-props").nth(1) {
            for (name, rows) in btbat::dump_props(&f, 3) {
                println!("=== {name}");
                for (k, v) in rows {
                    println!("  {k} = {v}");
                }
            }
            return;
        }
        if std::env::args().any(|a| a == "--shot") {            SetProcessDPIAware();
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
            inp.GdiplusVersion = 1;
            GdiplusStartup(&mut tok, &inp, null_mut());
            screenshot();
            return;
        }
        // `topbar --preview quick|wifi|start`: one flyout on its own (no bar, no hooks), to look at a style change; the process is closed by hand
        if let Some(p) = std::env::args().skip_while(|a| a != "--preview").nth(1) {
            SetProcessDPIAware();
            let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, zeroed());
            inp.GdiplusVersion = 1;
            GdiplusStartup(&mut tok, &inp, null_mut());
            fly::init(GetModuleHandleW(null()));
            fly::PREVIEW.store(true, Relaxed);
            fly::toggle(match p.as_str() {
                "wifi" => fly::Kind::Wifi,
                "start" => fly::Kind::Start,
                _ => fly::Kind::Quick,
            });
            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            return;
        }
        // Atomic single-instance guard (FindWindow alone raced when two launchers started us at once); the handle lives until exit.
        let m = windows_sys::Win32::System::Threading::CreateMutexW(null(), 0, wide("Local\\topbar-single").as_ptr());
        if m.is_null() || GetLastError() == ERROR_ALREADY_EXISTS || !FindWindowW(wide("topbar").as_ptr(), null()).is_null() {
            return; // already running
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Without explorer nobody hides minimized windows: they sit as small caption stubs at the bottom left of the screen.
        // ARW_HIDE moves them off screen (this session only: fWinIni 0 does not touch the saved setting).
        let mut mm: MINIMIZEDMETRICS = zeroed();
        mm.cbSize = size_of::<MINIMIZEDMETRICS>() as u32;
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as *mut _, 0) != 0 {
            mm.iArrange |= ARW_HIDE as i32;
            SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as *mut _, 0);
        }
        let (mut gtok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
        gin.GdiplusVersion = 1;
        GdiplusStartup(&mut gtok, &gin, null_mut()); // anti-aliased shapes; fill() falls back to GDI if this failed
        TB_MSG.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        SH_MSG.set(RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()));
        if single_instance().is_none() {
            return;
        }
        SetProcessDPIAware();
        let dc = GetDC(null_mut());
        SCALE.set(GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0);
        ReleaseDC(null_mut(), dc);
        SHOWN.set(std::fs::read_to_string(appdata_file("topbar-tray.txt")).ok().map(|s| s.lines().map(str::to_string).collect()));
        load_pins();
        fly::init(GetModuleHandleW(null()));
        thread::spawn(fly::load_apps);
        thread::spawn(wechat_watch); // WeChat in the tray: its database write is the only sign a message arrived
        thread::spawn(rustshell_common::eco::auto_loop); // efficiency mode for background CPU hogs while the Game profile is on
        thread::spawn(rustshell_common::mem::auto_loop); // standby purge when memory runs short, switched on from the task manager's Speed page
        let hi = GetModuleHandleW(null());
        let class = wide("topbar");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, GetSystemMetrics(SM_CXSCREEN), bar_h(), null_mut(), null_mut(), hi, null());
        // Our own Shell_TrayWnd (hidden, topmost, so apps find it before explorer's): apps register their tray icons here.
        let tc = wide("Shell_TrayWnd");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tray_proc), hInstance: hi, lpszClassName: tc.as_ptr(), ..zeroed() });
        HOST.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, tc.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), hi, null()));
        // The bar may run elevated while apps and explorer do not; UIPI would drop their messages to us (icon data, appbar callbacks).
        ChangeWindowMessageFilterEx(HOST.get(), WM_COPYDATA, MSGFLT_ALLOW, null_mut());
        // ITaskbarList::HrInit reads the task band from this property of the first Shell_TrayWnd, which is ours: without it
        // HrInit failed (E_NOTIMPL) for every app while the bar ran. DeleteTab / AddTab then come here (tray_proc).
        SetPropW(HOST.get(), wide("TaskbandHWND").as_ptr(), HOST.get());
        ChangeWindowMessageFilterEx(HOST.get(), SH_MSG.get(), MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, CALLBACK, MSGFLT_ALLOW, null_mut());
        ChangeWindowMessageFilterEx(hwnd, TB_MSG.get(), MSGFLT_ALLOW, null_mut()); // explorer restarted (it runs unelevated)
        // files dragged from a normal-rights app onto the (elevated) bar: Start button = add to Start, elsewhere = pin
        DragAcceptFiles(hwnd, 1);
        for m in [WM_DROPFILES, 0x49 /* WM_COPYGLOBALDATA */, WM_COPYDATA] {
            ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, null_mut());
        }
        let fc = wide("topbar_trayfly");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fly_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: fc.as_ptr(), ..zeroed() });
        TRAYFLY.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, fc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let tipc = wide("topbar_tip");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tip_proc), hInstance: hi, lpszClassName: tipc.as_ptr(), ..zeroed() });
        TIPWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, tipc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let swc = wide("topbar_alttab");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(sw_proc), hInstance: hi, lpszClassName: swc.as_ptr(), ..zeroed() });
        SWWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, swc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        let pvc = wide("topbar_preview");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(thumbs::pv_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: pvc.as_ptr(), ..zeroed() });
        thumbs::PVWND.set(CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, pvc.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null()));
        OLD_STATE.set(remember_taskbar_state());
        appbar_new(hwnd);
        // Without explorer nobody is the "taskman" window, so Windows treats minimized windows as loose icons and leaves
        // them as caption stubs on the desktop. Becoming that window (what explorer's taskbar does) makes them hide properly
        // and gets us HSHELL_GETMINRECT. Only when explorer's taskbar is absent: with it running its own registration stays.
        if find_other("Shell_TrayWnd").is_null() {
            if let Some(f) = GetProcAddress(GetModuleHandleW(wide("user32.dll").as_ptr()), b"SetTaskmanWindow\0".as_ptr()) {
                std::mem::transmute::<_, unsafe extern "system" fn(HWND) -> i32>(f)(hwnd);
            }
        }
        // window events for the shell (minimize target, HSHELL_FLASH): also next to explorer, whose taskbar we hide
        RegisterShellHookWindow(hwnd);
        hide_taskbar();
        place(hwnd);
        refresh();
        announce(); // apps already running re-add their icons to us
        SetTimer(hwnd, 1, 1000, None); // status poll; windows come from win_event
        BAR.store(hwnd as isize, Relaxed);
        hist::init(hwnd);
        update::watch(hwnd); // the periodic look for a newer release (Settings › About sets the interval)
        bar_anim(hwnd); // the bar slides in (it starts hidden above the screen)
        SetTimer(hwnd, 3, 250, None); // fullscreen watch
        SetTimer(hwnd, 9, 40, None); // a maximized window hands its bar over within a frame, not within a tick
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(0x800B, 0x800B, null_mut(), Some(move_event), 0, 0, 2); // a window growing onto the screen
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(0x000A, 0x000B, null_mut(), Some(snap_proc), 0, 0, 0); // EVENT_SYSTEM_MOVESIZESTART..END
        // foreground, minimize start/end, create..hide, name, cloaked/uncloaked (2 = WINEVENT_SKIPOWNPROCESS). Not
        // LOCATIONCHANGE: it fires for every caret and cursor move; a fullscreen switch comes as ABN_FULLSCREENAPP and the 1 s tick
        for (a, b) in [(0x0003, 0x0003), (0x0016, 0x0017), (0x8000, 0x8003), (0x800C, 0x800C), (0x8017, 0x8018)] {
            windows_sys::Win32::UI::Accessibility::SetWinEventHook(a, b, null_mut(), Some(win_event), 0, 0, 2);
        }
        thread::spawn(|| {
            let mut hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), GetModuleHandleW(null()), 0);
            // Windows silently drops a low-level hook that once answers too slowly (busy boot), leaving Win+R, Start and
            // Alt+Tab dead with no explorer to fall back on: set it again now and then. Callbacks run only inside
            // GetMessageW on this thread, so swapping here never delivers a key twice.
            SetTimer(null_mut(), 0, 30_000, None);
            let mut m: MSG = zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                if m.message == WM_TIMER {
                    let new = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), GetModuleHandleW(null()), 0);
                    if !new.is_null() {
                        if !hook.is_null() {
                            UnhookWindowsHookEx(hook);
                        }
                        hook = new;
                    }
                }
            }
        });
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod pin_match_tests {
    use super::pin_of_other_exe;

    #[test]
    fn windows_find_their_pin_across_exes() {
        let up = r"c:\users\a\appdata\local\discord\update.exe";
        let app = r"c:\users\a\appdata\local\discord\app-1.0.9002\discord.exe";
        assert!(pin_of_other_exe(up, "--processStart Discord.exe", "", app, ""));
        assert!(pin_of_other_exe(up, "--processStart=\"Discord.exe\"", "", app, ""));
        assert!(pin_of_other_exe(r"c:\users\a\appdata\local\discord\app-1.0.9001\discord.exe", "", "", app, ""));
        assert!(pin_of_other_exe(r"c:\x\launcher.exe", "", "com.app", app, "com.app"));
        assert!(!pin_of_other_exe(up, "--processStart Slack.exe", "", app, ""));
        assert!(!pin_of_other_exe(r"c:\x\launcher.exe", "", "", app, ""));
        assert!(!pin_of_other_exe("", "", "", app, ""));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn magnet_picks_the_nearest_edge_within_reach() {
        let r = windows_sys::Win32::Foundation::RECT { left: 105, top: 50, right: 505, bottom: 350 };
        assert_eq!(super::magnet(r, &[100, 900], &[0, 1000], 14), (-5, 0)); // left edge to 100
        assert_eq!(super::magnet(r, &[512, 100], &[], 14), (-5, 0)); // 105->100 (5) beats 505->512 (7)
        assert_eq!(super::magnet(r, &[515], &[340], 14), (10, -10)); // right edge to 515, bottom to 340
        assert_eq!(super::magnet(r, &[130, 0], &[80], 14), (0, 0)); // nothing close enough
    }

    #[test]
    fn a_far_off_appbar_edge_goes_back_to_the_screen_edge() {
        assert_eq!(super::sane_edge(48, 1080), 48); // another bar below ours: stack above it
        assert_eq!(super::sane_edge(540, 1080), 0); // half the screen (#106)
        assert_eq!(super::sane_edge(-20, 1080), 0);
    }

    /// The clock cell is measured from the time and the date in the bar's own fonts, so the air around the block is the
    /// same in every language, and both still fit in the one row they share (no ellipsis, no clipped slash).
    #[test]
    fn clock_cell_fits_every_locale() {
        use super::*;
        const LOCALES: [(u32, &str); 5] = [(0x0409, "en-US"), (0x0419, "ru-RU"), (0x0411, "ja-JP"), (0x0416, "pt-BR"), (0x0804, "zh-CN")];
        unsafe {
            SCALE.set(2.0); // the 200 % case, the tightest one: everything else scales with it
            let [_, f_date, _, f_time, f_mark] = bar_fonts(); // the fonts the bar paints the clock with
            let dc = CreateCompatibleDC(null_mut());
            for (locale, name) in LOCALES {
                let (tm, dt) = clock_texts_of(locale);
                let pieces = clock_pieces(&tm);
                let tw: i32 = pieces.iter().map(|(s, mark)| text_size(dc, if *mark { f_mark } else { f_time }, s).0).sum();
                let dw = text_size(dc, f_date, &dt).0;
                let w = clock_cell_w(tw, dw);
                assert!(tw + dw + sc(CLOCK_GAP) <= w - 2 * sc(CLOCK_PAD), "{name}: the time {tm} and the date {dt} do not fit their cell");
                assert!(w >= sc(CLOCK_MIN), "{name}: the cell is narrower than the minimum");
            }
            DeleteDC(dc);
        }
    }

    /// The right group ends where its last icon ends: a wider slot was the hole between the volume icon and the clock
    /// (and a battery panel under a click on empty space).
    #[test]
    fn system_group_is_as_wide_as_it_draws() {
        use super::*;
        BAT.set((-1, false)); // a desktop: no battery in the group
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + SYS_END);
        BAT.set((80, false));
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + SYS_BAT + SYS_END);
        // every paired device reporting a level adds a cell of its own with a hairline in front of it, between the volume and
        // the machine's battery, plus the hairline before that battery
        btbat::set_low_for_test(51, 1);
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + SYS_BT + 2 * SYS_BT_SEP + SYS_BAT + SYS_END);
        // two devices: two cells, a hairline in front of each and the one before the battery
        btbat::set_low_for_test(51, 2);
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + 2 * (SYS_BT + SYS_BT_SEP) + SYS_BT_SEP + SYS_BAT + SYS_END);
        BAT.set((-1, false));
        assert_eq!(sys_w(), SYS_LANG + SYS_WIFI + SYS_VOL + 2 * (SYS_BT + SYS_BT_SEP) + SYS_END);
        btbat::set_low_for_test(-1, 0);
    }

    /// A level is green while the device is comfortable, amber on its way down, red when it is nearly empty, and the two
    /// boundaries belong to the friendlier band (30% is still green, 15% is still amber).
    #[test]
    fn a_level_is_green_amber_or_red() {
        use super::*;
        let (green, amber, red) = (bt_col(100), bt_col(20), bt_col(5));
        assert_eq!(bt_col(30), green);
        assert_eq!(bt_col(15), amber);
        assert_eq!(bt_col(29), amber);
        assert_eq!(bt_col(14), red);
        assert_ne!(green, amber);
        assert_ne!(amber, red);
        assert_ne!(green, red);
    }

    #[test]
    fn borderless_games_count_as_fullscreen() {
        use super::{RECT, covers_monitor};
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers_monitor(m, m, false, false)); // plain borderless / exclusive fullscreen
        assert!(covers_monitor(m, m, true, false)); // borderless window that kept its caption style
        // Minecraft (SDL_app): caption style, not maximized, sized one pixel past the monitor — still fullscreen
        assert!(covers_monitor(RECT { left: 0, top: 0, right: 1921, bottom: 1080 }, m, true, false));
        assert!(!covers_monitor(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, true, true)); // framed maximized window (#88)
        assert!(!covers_monitor(m, m, true, true)); // a maximized window is never a game
        assert!(!covers_monitor(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, m, true, false)); // same, IsZoomed false (#237)
        assert!(!covers_monitor(RECT { left: 0, top: 0, right: 1920, bottom: 1032 }, m, false, false)); // leaves the bar's strip
    }

    fn pinned_and_running_items_can_be_reordered_together() {
        use super::DragButton::{Pin, Window};
        let mut items = vec![Pin(vec![1]), Window(42), Pin(vec![2])];
        assert!(super::move_item(&mut items, 0, 1));
        assert!(matches!(items.as_slice(), [Window(42), Pin(_), Pin(_)]));
        assert!(super::move_item(&mut items, 2, 0));
        assert!(matches!(items.as_slice(), [Pin(_), Window(42), Pin(_)]));
    }
    #[test]
    fn drag_accepts_gaps_and_edges_without_targeting_start() {
        assert_eq!(super::drag_slot(208, 100, 40, 4, 5, 400, 1), Some(1));
        assert_eq!(super::drag_slot(232, 100, 40, 4, 5, 400, 1), Some(2));
        assert_eq!(super::drag_slot(399, 100, 40, 4, 5, 400, 1), Some(4));
        assert_eq!(super::drag_slot(400, 100, 40, 4, 5, 400, 1), None);
        // search and Task View before Start: the first button after Start is three slots in
        assert_eq!(super::drag_slot(100 + 3 * 44, 100, 40, 4, 5, 400, 2), Some(1));
    }
    #[test]
    fn network_icon_state() {
        use super::{INET, Link, WIFI, arcs_lit, net};
        let at = |q: i32, inet: bool| {
            WIFI.set(q);
            INET.set(inet);
            net()
        };
        assert!(at(80, true) == Link::Wifi(80));
        assert!(at(80, false) == Link::NoInternet(80)); // wifi without a way out: the warning icon
        assert!(at(-1, true) == Link::Cable);
        assert!(at(-1, false) == Link::Offline); // nothing at all: the crossed-out wifi icon
        assert_eq!((arcs_lit(0), arcs_lit(40), arcs_lit(100)), (1, 2, 3));
    }

    #[test]
    fn file_manager_windows_belong_to_the_file_explorer_pin() {
        use super::as_pinned_exe;
        let (rx, ex) = (r"c:\program files\rust-explorer\rust-explorer.exe", r"c:\windows\explorer.exe");
        assert_eq!(as_pinned_exe(rx, ex, true), ex); // the pin the user clicks gets the windows
        assert_eq!(as_pinned_exe(rx, ex, false), rx); // no such pin: the file manager's own pin keeps them
        assert_eq!(as_pinned_exe(r"c:\tools\other.exe", ex, true), r"c:\tools\other.exe");
    }

    #[test]
    fn bar_fonts_key_changes_with_icon_size() {
        let a = super::bar_fonts_key(1.0, "Segoe UI Variable", "Segoe Fluent Icons", 60);
        let b = super::bar_fonts_key(1.0, "Segoe UI Variable", "Segoe Fluent Icons", 100);
        assert_ne!(a, b);
    }

    #[test]
    fn mix_blends() {
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 0.0), super::rgb(0, 0, 0));
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 1.0), super::rgb(200, 100, 50));
        assert_eq!(super::mix(super::rgb(0, 0, 0), super::rgb(200, 100, 50), 0.5), super::rgb(100, 50, 25));
    }

    #[test]
    fn msix_family_from_package_path() {
        let f = super::msix_family(r"C:\Program Files\WindowsApps\Claude_5.11492.5.0_x64__pzs8sxrjxfjjc\app\claude.exe");
        assert_eq!(f, Some(("claude_pzs8sxrjxfjjc".into(), r"app\claude.exe".into())));
        assert_eq!(super::msix_family(r"C:\Program Files\Steam\steam.exe"), None);
    }

    #[test]
    fn stale_claude_pin_resolves_to_installed_version() {
        // real system check: skipped where the Claude package is not installed (CI)
        let old = r"c:\program files\windowsapps\claude_5.11492.5.0_x64__pzs8sxrjxfjjc\app\claude.exe";
        let Some((fam, _)) = super::msix_family(old) else { panic!() };
        let mut n = 0u32;
        let mut len = 0u32;
        unsafe { windows_sys::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily(super::wide(&fam).as_ptr(), &mut n, std::ptr::null_mut(), &mut len, std::ptr::null_mut()) };
        if n == 0 {
            return;
        }
        let tmp = std::env::temp_dir().join("topbar-msix-test.lnk");
        let _ = std::fs::remove_file(&tmp);
        unsafe {
            use windows::Win32::System::Com::*;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let sl: windows::Win32::UI::Shell::IShellLinkW = CoCreateInstance(&windows::Win32::UI::Shell::ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            sl.SetPath(windows::core::PCWSTR(super::wide(old).as_ptr())).unwrap();
            windows::core::Interface::cast::<IPersistFile>(&sl).unwrap().Save(windows::core::PCWSTR(super::wide(&tmp.to_string_lossy()).as_ptr()), true).unwrap();
            let lnk = super::wide(&tmp.to_string_lossy());
            let new = super::fix_msix_pin(&lnk, old).expect("re-pointed");
            assert!(std::path::Path::new(&new).exists() && new.ends_with(r"\app\claude.exe"), "{new}");
            assert_eq!(super::lnk_target(&lnk), new);
        }
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod env_tests {
    #[test]
    fn expands_known_variables_only() {
        let windir = std::env::var("windir").unwrap();
        assert_eq!(super::expand_env(r"%windir%\explorer.exe"), format!(r"{windir}\explorer.exe"));
        assert_eq!(super::expand_env(r"%no_such_var_x%\a.exe"), r"%no_such_var_x%\a.exe");
        assert_eq!(super::expand_env("100% sure"), "100% sure");
    }
}

#[cfg(test)]
mod restore_rect_tests {
    use super::*;

    #[test]
    fn maximized_restore_rect_fits_under_a_top_bar() {
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let work = workspace(RECT { top: 40, ..m }, m);
        let mut n = RECT { left: -8, top: -8, right: 1928, bottom: 1088 };
        assert!(clamp_rect(&mut n, work));
        assert_eq!((n.left, n.top, n.right, n.bottom), (0, 0, 1920, 1040));
        assert!(!clamp_rect(&mut n, work));
    }
}
