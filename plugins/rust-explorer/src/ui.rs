// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! The look of the file manager window, in the same palette as topbar: the top part (tabs, back / forward / up / reload,
//! address pill) and the status line are painted by hand (double buffered, eased hover, click flash); the file list is the
//! native list themed dark with taller rows. Everything is scaled by the system DPI.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::Cell, collections::{HashMap, HashSet}, hash::{DefaultHasher, Hash, Hasher}, path::Path};
use windows_sys::Win32::{Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*}, System::{LibraryLoader::{GetProcAddress, LoadLibraryW}, SystemInformation::GetTickCount64}, UI::{Input::KeyboardAndMouse::{GetFocus, TRACKMOUSEEVENT, TME_LEAVE, TrackMouseEvent}, WindowsAndMessaging::{GetForegroundWindow, SendMessageW, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_NCACTIVATE}}};

// The colours come from the RustShell style the topbar gear picks (normal, terminal, dock, tiling): the same palette as the bar.
pub use rustshell_common::style::{pal, ui_face};
use rustshell_common::{lang, Lang, t, tf};
// sunk surfaces: darker than the window on the dark styles, white on the light one
pub fn listbg() -> u32 { if rustshell_common::style::style().light() { rustshell_common::style::card() } else { mix(pal().bg, 0, 0.22) } }
pub fn pill() -> u32 { if rustshell_common::style::style().light() { mix(pal().bg, pal().text, 0.06) } else { mix(pal().bg, 0, 0.35) } }
pub fn off() -> u32 { mix(pal().dim, pal().bg, 0.45) }

pub const CHROME_H: i32 = 128;
pub const STATUS_H: i32 = 26;
pub const WM_UI: u32 = WM_APP + 4; // chrome -> window: wp = action (see Hit), lp = tab index
const WM_MOUSELEAVE: u32 = 0x02A3; // not exported under the enabled features

// what the pointer is over / what a click does
const NONE: i32 = -1;
const BACK: i32 = 1;
const FWD: i32 = 2;
const UP: i32 = 3;
const RELOAD: i32 = 4;
const SEARCH: i32 = 5;
const VIEW: i32 = 6;
const PLUS: i32 = 7;
const NEWB: i32 = 8; // the action band's "New", "Sort" and "View": a glyph, a word and a chevron each
const SORTB: i32 = 9;
const VIEWB: i32 = 15;
const PAIRB: i32 = 16; // the 并排对比 switch: a second file area beside this one, for comparing two folders
const CMD: i32 = 10; // + 0..5: cut, copy, paste, rename, delete (Windows 11 command buttons)
const CMD_GLYPHS: [&str; 5] = ["\u{E8C6}", "\u{E8C8}", "\u{E77F}", "\u{E8AC}", "\u{E74D}"];
const TAB: i32 = 100; // + index
const CLOSE: i32 = 200; // + index
const CRUMB: i32 = 400; // + index: a part of the path in the address pill

/// The view button's glyph follows the view the list is in: a list for the text views, a grid for the icon ones, tiles
/// for the tiles.
fn view_glyph() -> &'static str {
    match super::view() {
        super::V_MEDIUM | super::V_LARGE => "\u{E80A}",
        super::V_TILES => "\u{E8FD}",
        _ => "\u{E8A9}",
    }
}

thread_local! {
    static CRUMBS: RefCell<Vec<(RECT, PathBuf)>> = const { RefCell::new(Vec::new()) }; // where each path part was painted
    static SEARCHING: RefCell<Option<String>> = const { RefCell::new(None) }; // the list shows hits for this query
    static NOTE: RefCell<Option<String>> = const { RefCell::new(None) }; // what the status line says instead of the count (a folder still being read)
}

/// The list shows search hits for `q` (None: a folder again); the pill says so instead of showing the path.
pub fn set_search(q: Option<String>) { SEARCHING.set(q); }

/// The status line reads `note` instead of this folder's count until it is cleared (Network: the shell is still being asked).
pub fn set_note(n: Option<String>) { NOTE.with_borrow_mut(|x| *x = n); }

/// The list is showing hits of a search, not a folder.
pub fn searching() -> bool { SEARCHING.with_borrow(|s| s.is_some()) }

/// A search hit carries its whole path: a cell shows only the last part, like Explorer's search results.
fn leaf(name: &str) -> String {
    if !Path::new(name).is_absolute() { return name.to_string(); }
    Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Folder of the path part `i` of the address pill.
pub fn crumb_path(i: usize) -> Option<PathBuf> { CRUMBS.with_borrow(|c| c.get(i).map(|x| x.1.clone())) }

fn crumb_at(x: i32, y: i32) -> Option<usize> { CRUMBS.with_borrow(|c| c.iter().position(|(r, _)| inside(r, x, y))) }

/// Path parts with the folder each one opens: C:\Users\me -> [("C:", C:\), ("Users", C:\Users), ("me", C:\Users\me)].
fn crumbs_of(dir: &Path) -> Vec<(String, PathBuf)> {
    // This PC is one part, named like Explorer names it (its address would read as "::{20D04FE0-…}")
    if dir == Path::new(crate::THIS_PC) { return vec![(t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑").to_string(), dir.to_path_buf())]; }
    if dir == Path::new(crate::NET) { return vec![(t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络").to_string(), dir.to_path_buf())]; }
    if dir == Path::new(crate::CP) { return vec![(t!("Панель управления", "Control Panel", ja: "コントロール パネル", pt: "Painel de Controle", zh: "控制面板").to_string(), dir.to_path_buf())]; }
    // a page inside the panel (所有控制面板项, 字体, 程序和功能 …): "控制面板 > 字体", each part opening its own page
    if crate::addr_view(dir) {
        let a = dir.to_string_lossy().into_owned();
        let panel = t!("Панель управления", "Control Panel", ja: "コントロール パネル", pt: "Painel de Controle", zh: "控制面板").to_string();
        if a.len() > crate::CP.len() && a[..crate::CP.len()].eq_ignore_ascii_case(crate::CP) {
            return vec![(panel, PathBuf::from(crate::CP)), (crate::label(dir), dir.to_path_buf())];
        }
        return vec![(crate::label(dir), dir.to_path_buf())];
    }
    let mut acc = PathBuf::new();
    dir.components().filter_map(|c| {
        acc.push(c.as_os_str());
        match c {
            std::path::Component::RootDir => None, // folded into the drive part
            std::path::Component::Prefix(p) => { acc.push("\\"); Some((p.as_os_str().to_string_lossy().into_owned(), acc.clone())) }
            _ => Some((c.as_os_str().to_string_lossy().into_owned(), acc.clone())),
        }
    }).collect()
}

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static HV: RefCell<HashMap<i32, (f32, u64)>> = RefCell::new(HashMap::new()); // eased hover per element: (0..1, last update)
    static BUSY: Cell<bool> = const { Cell::new(false) }; // something is still easing: paint another frame
    static HOT: Cell<i32> = const { Cell::new(NONE) };
    static PRESS: Cell<(i32, u64)> = const { Cell::new((i32::MIN, 0)) };
    static BRUSH: Cell<isize> = const { Cell::new(0) }; // address box background
}

pub fn init_scale() {
    unsafe {
        let dc = GetDC(ptr::null_mut());
        SCALE.set(GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.0);
        ReleaseDC(ptr::null_mut(), dc);
    }
}

/// user32!GetDpiForWindow (Windows 10 1607+), looked up at run time: the Win32 feature that would declare it is off.
unsafe fn dpi_of_window(h: HWND) -> u32 {
    let u = LoadLibraryW(w("user32.dll").as_ptr());
    if u.is_null() { return 0; }
    let f = GetProcAddress(u, w("GetDpiForWindow").as_ptr().cast());
    let Some(f) = f else { return 0 };
    let f: unsafe extern "system" fn(HWND) -> u32 = std::mem::transmute(f);
    f(h)
}

/// The sizes follow the monitor the window is on (the window is per-monitor DPI aware): 150 % sees everything at 1.5,
/// exactly like Explorer, instead of being bitmap-stretched by the system.
pub fn init_scale_for(h: HWND) {
    let dpi = unsafe { dpi_of_window(h) };
    if dpi >= 48 { SCALE.set((dpi as f32 / 96.0).clamp(0.5, 4.0)); }
}

/// Another monitor, another scaling: the fonts measured for the old one are thrown away and remade in the new size.
pub fn set_scale(dpi: u32) {
    if dpi < 48 { return; }
    let s = (dpi as f32 / 96.0).clamp(0.5, 4.0);
    if (s - SCALE.get()).abs() < 0.01 { return; }
    SCALE.set(s);
    let (a, b) = FONTS.get();
    if a != 0 { unsafe { DeleteObject(a as HGDIOBJ); DeleteObject(b as HGDIOBJ); } }
    FONTS.set((0, 0));
    if let Some(list) = ST.with(|c| c.try_borrow().ok().map(|s| s.list)).filter(|l| !l.is_null()) {
        unsafe { style_list(list); }
    }
    unsafe { InvalidateRect(ptr::null_mut(), ptr::null(), 0) }; // every window repaints in the new size
}

pub fn sc(v: i32) -> i32 { (v as f32 * SCALE.get()).round() as i32 }

/// The other way round: a screen pixel count back in the units the window is asked for them in (a saved window place).
pub fn unsc(v: i32) -> i32 { (v as f32 / SCALE.get().max(0.1)).round() as i32 }

/// One line of the list font, in pixels (measured, so a bigger DPI or another face keeps the cells right).
pub fn line_h() -> i32 {
    unsafe {
        let dc = GetDC(ptr::null_mut());
        let f = font(12, 400, ui_face());
        let old = SelectObject(dc, f as HGDIOBJ);
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);
        SelectObject(dc, old);
        DeleteObject(f as HGDIOBJ);
        ReleaseDC(ptr::null_mut(), dc);
        tm.tmHeight + tm.tmExternalLeading
    }
}

/// The cell of an icon view: the picture, then the name on at most `lines` rows and a little air — Explorer's spacing.
/// The cell is what makes the control stop at that many rows instead of stacking a third one over the next icon.
pub fn icon_cell(icon: i32, lines: i32) -> (i32, i32) {
    let lh = line_h().max(sc(14));
    (icon + sc(48), icon + lines * lh + sc(12))
}

fn now() -> u64 { unsafe { GetTickCount64() } }

fn ease(t: f32) -> f32 { t * t * (3.0 - 2.0 * t) }

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t) as u32
    };
    ch(0) | ch(8) << 8 | ch(16) << 16
}

/// Eased 0..1 hover value of one element; keeps the painter running while it moves.
fn hv(key: i32, on: bool) -> f32 {
    let t = now();
    let target = if on { 1.0 } else { 0.0 };
    let v = HV.with_borrow_mut(|m| {
        let e = m.entry(key).or_insert((0.0, t));
        let dt = t.saturating_sub(e.1).min(50) as f32;
        e.1 = t;
        e.0 = if e.0 < target { (e.0 + dt / 120.0).min(target) } else { (e.0 - dt / 200.0).max(target) };
        e.0
    });
    if v != target { BUSY.set(true); }
    ease(v)
}

/// 1.0 right after a click, easing to 0 over 320 ms.
fn press_t(key: i32) -> f32 {
    let (k, t0) = PRESS.get();
    let t = now().saturating_sub(t0) as f32 / 320.0;
    if k != key || t >= 1.0 { return 0.0; }
    BUSY.set(true);
    (1.0 - t) * (1.0 - t)
}

pub fn font(px: i32, weight: i32, face: &str) -> isize {
    unsafe { CreateFontW(-sc(px), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, w(face).as_ptr()) as isize }
}

// ---------- window frame ----------

/// Dark title bar in the bar's colours, rounded corners.
pub fn dark_title(h: HWND) {
    unsafe {
        let set = |attr: u32, v: i32| { DwmSetWindowAttribute(h, attr, &v as *const _ as _, 4); };
        set(20, !rustshell_common::style::style().light() as i32); // immersive dark mode, except on the light style
        set(33, if rustshell_common::style::style().square() { 1 } else { 2 }); // round corners, square in the terminal and tiling styles
        set(35, pal().bg as i32); // caption
        set(36, pal().text as i32); // caption text
        set(34, pal().line as i32); // border
        // the attribute alone does not reach the pixels: DWM keeps the frame it built and repaints the caption only when the
        // window is activated next, which is why a switched look left an old caption until the window was clicked. Asking for
        // the frame again and telling the window its activation state changed — once against, once back, a sent message paints
        // the non-client area at once — makes DWM build the caption with the attributes just set.
        SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let active = GetForegroundWindow() == h;
        SendMessageW(h, WM_NCACTIVATE, if active { 0 } else { 1 }, 0); // the other state first …
        SendMessageW(h, WM_NCACTIVATE, usize::from(active), 0); // … then the one the window is really in
    }
}

/// Dark context menus / scrollbars for the whole process (uxtheme's unnamed exports 135 and 136), dark or light as the
/// style is: a light style with ForceDark left on gets black scrollbars next to white panes. Missing = stays light.
pub fn dark_mode() {
    unsafe {
        let m = LoadLibraryW(w("uxtheme.dll").as_ptr());
        if m.is_null() { return; }
        // SetPreferredAppMode: 0 default, 1 allow dark, 2 force dark, 3 force light
        let mode = if rustshell_common::style::style().light() { 3 } else { 2 };
        if let Some(f) = GetProcAddress(m, 135usize as *const u8) { std::mem::transmute::<_, extern "system" fn(i32) -> i32>(f)(mode); }
        if let Some(f) = GetProcAddress(m, 136usize as *const u8) { std::mem::transmute::<_, extern "system" fn()>(f)(); } // FlushMenuThemes
    }
}

/// The RustShell style changed (the topbar's broadcast): the lists take the new colours and font, everything repaints.
pub unsafe fn restyle(h: HWND) {
    dark_mode(); // the process-wide menu / scrollbar mode follows the style too
    unsafe extern "system" fn each(c: HWND, _: LPARAM) -> i32 {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(c, cls.as_mut_ptr(), 32).max(0) as usize;
        if String::from_utf16_lossy(&cls[..n]) == "SysListView32" {
            style_list(c);
        }
        1
    }
    EnumChildWindows(h, Some(each), 0);
    // the list rows' cached fonts and the title bar follow too
    let (a, b) = FONTS.replace((0, 0));
    for f in [a, b].into_iter().filter(|&f| f != 0) {
        DeleteObject(f as HGDIOBJ);
    }
    dark_title(h);
    // the window class was registered with the old background brush (shows while a pane resizes)
    let old = SetClassLongPtrW(h, GCLP_HBRBACKGROUND, CreateSolidBrush(pal().bg) as isize);
    DeleteObject(old as HGDIOBJ);
    RedrawWindow(h, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME);
}

/// The list and its header: themed scrollbars and header that follow the style, own colours and font, taller rows.
pub fn style_list(list: HWND) {
    unsafe {
        // the light style needs the plain theme back, or a list that was dark keeps its black scrollbars and header
        let light = rustshell_common::style::style().light();
        SetWindowTheme(list, w(if light { "Explorer" } else { "DarkMode_Explorer" }).as_ptr(), ptr::null());
        let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
        SetWindowTheme(hdr, w(if light { "ItemsView" } else { "DarkMode_ItemsView" }).as_ptr(), ptr::null());
        for (m, c) in [(LVM_SETBKCOLOR, listbg()), (LVM_SETTEXTBKCOLOR, listbg()), (LVM_SETTEXTCOLOR, pal().text)] { SendMessageW(list, m, 0, c as isize); }
        SendMessageW(list, WM_SETFONT, font(12, 400, ui_face()) as usize, 1);
        row_height(list, true);
        SetWindowSubclass(list, Some(list_sub), 1, 0); // paints the column header (the theme alone leaves it dim)
    }
}

pub const ROW_H: i32 = 26; // a details row: Explorer's are 22 at 96 dpi, this one leaves air for the 16 px icon

/// Details rows get ROW_H tall through an empty 1 px wide state image list (a row is as tall as its tallest image).
/// Off for the thumbnail view, where a state image would take room next to every thumbnail.
pub fn row_height(list: HWND, on: bool) {
    unsafe {
        let il = if on { ImageList_Create(1, sc(ROW_H), ILC_COLOR32, 1, 1) as isize } else { 0 };
        let old = SendMessageW(list, LVM_SETIMAGELIST, LVSIL_STATE as usize, il);
        if old != 0 { ImageList_Destroy(old as _); }
    }
}

thread_local! {
    static ROWHOT: Cell<isize> = const { Cell::new(-1) }; // list row under the pointer
    static FONTS: Cell<(isize, isize)> = const { Cell::new((0, 0)) }; // (name, details) fonts of the list rows
    // What one paint of the details list asks the control for once, instead of once per row: the four column widths, the
    // shell's image list and the size of one picture in it. Eight messages were sent per row otherwise.
    static PAINT: Cell<Option<Paint>> = const { Cell::new(None) };
    // The row background in one brush. A brush created and freed per row, per frame, is a GDI handle per row.
    static LBRUSH: Cell<(u32, isize)> = const { Cell::new((0, 0)) };
    // The strings every details row repeats — its date, its file type, its size — by content: a repaint of a folder of
    // thousands of rows asked the clock and the formatter for each of them again, every frame.
    static LTEXT: RefCell<Texts> = RefCell::new(Texts::default());
    // The finished blur under a desktop name, by (name, box, font): the desktop draws every name again on every repaint.
    static SHADOWS: RefCell<HashMap<(String, i32, i32, u64), Vec<u32>>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Copy)]
struct Paint { list: isize, cw: [i32; 4], himl: isize, iw: i32, ih: i32 }

#[derive(Default)]
struct Texts {
    today: String,
    yest: String,
    at: Option<std::time::Instant>,
    date: HashMap<u64, String>,
    kind: HashMap<u64, String>,
    size: HashMap<u64, String>,
}

fn now_ft() -> u64 {
    let mut n: windows_sys::Win32::Foundation::FILETIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut n) };
    (n.dwHighDateTime as u64) << 32 | n.dwLowDateTime as u64
}

/// "Today, 09:48" / "Yesterday, 21:50" for recent files, the plain date otherwise.
pub(crate) fn friendly_date(ft: u64) -> String {
    let now = now_ft();
    let (today, yest) = (date_text(now), date_text(now.saturating_sub(864_000_000_000))); // 24 h in 100 ns ticks
    recent_date(&date_text(ft), &today, &yest)
}

/// The date column of a details row, from the cache: the same file time formatted once per day, not once per frame.
fn cached_date(ft: u64) -> String {
    if ft == 0 { return String::new(); }
    LTEXT.with_borrow_mut(|c| {
        // the clock is read once a second at most: "today" and "yesterday" are what the cache is keyed against
        if c.at.map_or(true, |t| t.elapsed().as_millis() >= 1000) {
            let now = now_ft();
            c.today = date_text(now);
            c.yest = date_text(now.saturating_sub(864_000_000_000));
            c.at = Some(std::time::Instant::now());
            if c.date.len() > 4096 { c.date.clear(); } // a day's worth of rows is nothing; a runaway cache is dropped
        }
        if let Some(s) = c.date.get(&ft) { return s.clone(); }
        let s = recent_date(&date_text(ft), &c.today, &c.yest);
        c.date.insert(ft, s.clone());
        s
    })
}

/// The type column: by the row's name and whether it is a folder.
fn cached_kind(name: &str, is_dir: bool) -> String {
    let key = { let mut h = DefaultHasher::new(); is_dir.hash(&mut h); name.hash(&mut h); h.finish() };
    LTEXT.with_borrow_mut(|c| match c.kind.get(&key) {
        Some(s) => s.clone(),
        None => {
            let s = type_text(name, is_dir);
            if c.kind.len() > 65536 { c.kind.clear(); }
            c.kind.insert(key, s.clone());
            s
        }
    })
}

/// The size column.
fn cached_size(b: u64) -> String {
    LTEXT.with_borrow_mut(|c| match c.size.get(&b) {
        Some(s) => s.clone(),
        None => {
            let s = size_text(b);
            if c.size.len() > 65536 { c.size.clear(); }
            c.size.insert(b, s.clone());
            s
        }
    })
}

/// The row's background brush, kept while the colour stays the same (the theme can change while the window is open).
unsafe fn row_brush() -> HBRUSH {
    let c = listbg();
    let (cc, b) = LBRUSH.get();
    if cc == c && b != 0 { return b as HBRUSH; }
    let nb = CreateSolidBrush(c);
    let old = LBRUSH.replace((c, nb as isize));
    if old.1 != 0 { DeleteObject(old.1 as HGDIOBJ); }
    nb
}

fn recent_date(s: &str, today: &str, yest: &str) -> String {
    match s.get(..10) {
        Some(d) if s.len() >= 16 && today.get(..10) == Some(d) => tf!("Сегодня, {}", "Today, {}", ja: "今日 {}", pt: "Hoje, {}", zh: "今天 {}", &s[11..]),
        Some(d) if s.len() >= 16 && yest.get(..10) == Some(d) => tf!("Вчера, {}", "Yesterday, {}", ja: "昨日 {}", pt: "Ontem, {}", zh: "昨天 {}", &s[11..]),
        _ => s.to_string(),
    }
}

/// "3 items" with the right plural: the status line counts rows and the selection.
fn items_text(k: usize) -> String {
    match lang!() {
        Lang::Ru => match (k % 10, k % 100) {
            (1, x) if x != 11 => format!("{k} объект"),
            (2..=4, x) if !(12..=14).contains(&x) => format!("{k} объекта"),
            _ => format!("{k} объектов"),
        },
        Lang::Ja => format!("{k} 個の項目"),
        Lang::Pt => format!("{k} ite{}", if k == 1 { "m" } else { "ns" }),
        Lang::Zh => format!("{k} 个项目"),
        Lang::En => format!("{k} item{}", if k == 1 { "" } else { "s" }),
    }
}

/// The medium icons, painted by hand: the icon, then the name on two lines at most and an ellipsis for the rest, in a
/// cell that leaves room for both (the control itself stacks a third line over the icon of the row below).
unsafe fn grid_draw(cd: &NMLVCUSTOMDRAW) -> LRESULT {
    let list = cd.nmcd.hdr.hwndFrom;
    let dc = cd.nmcd.hdc;
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as isize,
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ST.with(|c| {
                let mut st = c.try_borrow_mut().ok()?;
                let State { dir, rows, .. } = &mut *st;
                let r = rows.get_mut(i)?;
                if r.icon < 0 && !r.hdr { r.icon = icon_of(&dir.join(&r.name), r.dir); }
                Some((leaf(&r.name), r.icon, r.hdr))
            });
            let Some((name, icon, hdr)) = row else { return CDRF_DODEFAULT as isize };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            if SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 { return CDRF_DODEFAULT as isize; }
            let bg = CreateSolidBrush(listbg());
            FillRect(dc, &r, bg);
            DeleteObject(bg);
            if hdr {
                // a date heading has no icon: its text keeps the accent colour of the details view
                let f = font(12, 400, ui_face());
                let of = SelectObject(dc, f as HFONT);
                SetBkMode(dc, TRANSPARENT as i32);
                text(dc, name.trim_start_matches('\u{1}'), rc(r.left + sc(6), r.top, r.right - sc(6), r.top + line_h()), pal().accent, DT_LEFT);
                SelectObject(dc, of);
                DeleteObject(f as HGDIOBJ);
                return CDRF_SKIPDEFAULT as isize;
            }
            let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32 & (LVIS_SELECTED | LVIS_DROPHILITED) as u32 != 0;
            let hot = ROWHOT.get() == i as isize;
            // The name is measured before the plate is laid down: the plate wraps the icon *and* the name under it, as
            // Explorer's icon views do. The control sizes its item rectangle for the picture and one line of label, and it
            // clips the item paint to that rectangle, so the plate used to be cut across the name. The clip is widened to
            // the name's last line here, and the band that opens up is painted with the list's own background first.
            let f = font(12, 400, ui_face());
            let of = SelectObject(dc, f as HFONT);
            SetBkMode(dc, TRANSPARENT as i32);
            let lh = line_h();
            let lines = two_lines(dc, &name, r.right - r.left - sc(10));
            let top = r.top + sc(3);
            // the name sits right under the icon box, and the air of the cell stays below it: the slot the control reserves for
            // the image is taller than the picture (it keeps room for the largest icon), and measuring the name from that slot
            // left two lines of nothing between icon and name
            let slot = sc(48);
            let name_top = top + slot + sc(2);
            let bottom = (name_top + lines.len() as i32 * lh + sc(6)).max(r.bottom);
            let mut save = CreateRectRgn(0, 0, 0, 0);
            let had = GetClipRgn(dc, save);
            SelectClipRgn(dc, std::ptr::null_mut());
            IntersectClipRect(dc, r.left, r.top, r.right, bottom);
            let bg = CreateSolidBrush(listbg());
            FillRect(dc, &rc(r.left, r.top, r.right, bottom), bg);
            DeleteObject(bg);
            if sel || hot {
                let c = match (sel, GetFocus() == list) {
                    (true, true) => mix(listbg(), pal().accent, 0.20),
                    (true, false) => mix(listbg(), pal().text, 0.10),
                    _ => mix(listbg(), pal().text, 0.05),
                };
                fill(dc, rc(r.left + sc(2), r.top + sc(2), r.right - sc(2), bottom - sc(3)), c, sc(10));
            }
            let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0);
            let (mut iw, mut ih) = (0, 0);
            if himl != 0 { ImageList_GetIconSize(himl as _, &mut iw, &mut ih); }
            if himl != 0 && icon >= 0 { ImageList_Draw(himl as _, icon, dc, (r.left + r.right - iw) / 2, top + (slot - ih).max(0) / 2, ILD_TRANSPARENT); }
            for (k, line) in lines.iter().enumerate() {
                let ty = name_top + k as i32 * lh;
                text(dc, line, rc(r.left + sc(4), ty, r.right - sc(4), ty + lh), pal().text, DT_CENTER);
            }
            if had == 1 { SelectClipRgn(dc, save); } else { SelectClipRgn(dc, std::ptr::null_mut()); }
            DeleteObject(save);
            SelectObject(dc, of);
            DeleteObject(f as HGDIOBJ);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

/// The small icons, painted by hand: the 16 px icon on the left, the name on one line beside it, in columns of such
/// rows (Explorer's "small icons"). The control's own small view lays them in a single column here, so it is not used.
unsafe fn small_draw(cd: &NMLVCUSTOMDRAW) -> LRESULT {
    let list = cd.nmcd.hdr.hwndFrom;
    let dc = cd.nmcd.hdc;
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as isize,
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ST.with(|c| {
                let mut st = c.try_borrow_mut().ok()?;
                let State { dir, rows, .. } = &mut *st;
                let r = rows.get_mut(i)?;
                if r.icon < 0 && !r.hdr { r.icon = icon_of(&dir.join(&r.name), r.dir); }
                Some((leaf(&r.name), r.icon, r.hdr))
            });
            let Some((name, icon, hdr)) = row else { return CDRF_DODEFAULT as isize };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            if SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 { return CDRF_DODEFAULT as isize; }
            let bg = CreateSolidBrush(listbg());
            FillRect(dc, &r, bg);
            DeleteObject(bg);
            let h = (r.bottom - r.top).max(sc(16));
            let f = font(12, 400, ui_face());
            let of = SelectObject(dc, f as HFONT);
            SetBkMode(dc, TRANSPARENT as i32);
            if hdr {
                // a date heading keeps the accent colour of the details view
                text(dc, name.trim_start_matches('\u{1}'), rc(r.left + sc(6), r.top, r.right - sc(4), r.top + h), pal().accent, DT_LEFT);
            } else {
                let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32 & (LVIS_SELECTED | LVIS_DROPHILITED) as u32 != 0;
                if sel || ROWHOT.get() == i as isize {
                    let c = match (sel, GetFocus() == list) {
                        (true, true) => mix(listbg(), pal().accent, 0.20),
                        (true, false) => mix(listbg(), pal().text, 0.10),
                        _ => mix(listbg(), pal().text, 0.05),
                    };
                    fill(dc, rc(r.left + sc(1), r.top + sc(1), r.right - sc(3), r.bottom - sc(2)), c, sc(6));
                }
                let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0);
                let (mut iw, mut ih) = (sc(16), sc(16));
                if himl != 0 { ImageList_GetIconSize(himl as _, &mut iw, &mut ih); }
                if himl != 0 && icon >= 0 { ImageList_Draw(himl as _, icon, dc, r.left + sc(3), r.top + (h - ih) / 2, ILD_TRANSPARENT); }
                text(dc, &name, rc(r.left + sc(3) + iw + sc(4), r.top, r.right - sc(2), r.top + h), pal().text, DT_LEFT);
            }
            SelectObject(dc, of);
            DeleteObject(f as HGDIOBJ);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

/// The width of a small-icons column: as wide as the longest name of the folder, so the columns line up (Explorer does
/// the same). Rooms for the 16 px icon and the air around it, within sensible bounds.
pub unsafe fn small_spacing(list: HWND) {
    let dc = GetDC(list);
    let f = font(12, 400, ui_face());
    let of = SelectObject(dc, f as HFONT);
    let mut wide = 0;
    ST.with(|c| {
        if let Ok(st) = c.try_borrow() {
            for r in st.rows.iter().filter(|r| !r.hdr) {
                let u: Vec<u16> = r.name.encode_utf16().collect();
                let mut sz: windows_sys::Win32::Foundation::SIZE = std::mem::zeroed();
                GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32, &mut sz);
                wide = wide.max(sz.cx);
            }
        }
    });
    SelectObject(dc, of);
    DeleteObject(f as HGDIOBJ);
    ReleaseDC(list, dc);
    let cw = (wide + sc(16) + sc(26)).clamp(sc(130), sc(250));
    let ch = line_h().max(sc(14)) + sc(10);
    SendMessageW(list, LVM_SETICONSPACING, 0, ((ch as isize) << 16) | cw as isize);
}

/// The name on at most two lines: broken on a separator where one fits, the second line cut with an ellipsis when the
/// rest is longer than it (Explorer gives a cell three lines, the icon views here stay at two).
pub(crate) unsafe fn two_lines(dc: HDC, name: &str, width: i32) -> Vec<String> {
    let unit = |s: &[u16]| {
        let mut sz: windows_sys::Win32::Foundation::SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
        sz.cx
    };
    let u: Vec<u16> = name.encode_utf16().collect();
    if width <= 0 || u.is_empty() || unit(&u) <= width { return vec![name.to_string()]; }
    let (mut cut, mut soft) = (0usize, 0usize);
    for k in 1..=u.len() {
        if unit(&u[..k]) > width { break; }
        cut = k;
        if let Some(' ' | '_' | '-' | '.') = char::from_u32(u[k - 1] as u32) { soft = k; }
    }
    if cut == 0 { return vec![name.to_string()]; }
    if soft * 5 >= cut * 3 { cut = soft; } // a break on a separator reads better than a cut inside a word
    let head = String::from_utf16_lossy(&u[..cut]).trim_end().to_string();
    let tail = &u[cut..];
    if unit(tail) <= width { vec![head, String::from_utf16_lossy(tail)] } else { vec![head, ellipsized(dc, tail, width)] }
}

/// `text` cut short so that it and a trailing "…" fit `width`.
pub(crate) unsafe fn ellipsized(dc: HDC, text: &[u16], width: i32) -> String {
    let dots: Vec<u16> = "…".encode_utf16().collect();
    let mut k = text.len();
    loop {
        let mut s = text[..k].to_vec();
        s.extend_from_slice(&dots);
        let mut sz: windows_sys::Win32::Foundation::SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
        if sz.cx <= width || k == 0 { return String::from_utf16_lossy(&s); }
        k -= 1;
    }
}

/// How wide `s` is in the font the DC has.
pub(crate) unsafe fn text_width(dc: HDC, s: &[u16]) -> i32 {
    let mut sz: windows_sys::Win32::Foundation::SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
    sz.cx
}

/// The details rows, painted by hand (NM_CUSTOMDRAW of the list): a rounded accent pill with a marker for the selection,
/// a soft one under the pointer, the name bright and the rest dimmed. The thumbnail view keeps the list's own drawing.
pub unsafe fn list_draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    if super::view() == super::V_MEDIUM { return grid_draw(cd); }
    if super::view() == super::V_SMALL { return small_draw(cd); }
    let list = cd.nmcd.hdr.hwndFrom;
    if ST.with(|c| c.try_borrow().map_or(true, |s| s.thumbs)) { return CDRF_DODEFAULT as isize; }
    let dc = cd.nmcd.hdc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => {
            // once per paint: the column widths, the shell's image list and one picture's size in it
            let cw: [i32; 4] = [0, 1, 2, 3].map(|k| SendMessageW(list, LVM_GETCOLUMNWIDTH, k, 0) as i32);
            let himl = SendMessageW(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
            let (mut iw, mut ih) = (0, 0);
            ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
            PAINT.set(Some(Paint { list: list as isize, cw, himl, iw, ih }));
            (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize
        }
        CDDS_POSTPAINT => {
            PAINT.set(None);
            if SendMessageW(list, LVM_GETITEMCOUNT, 0, 0) == 0 {
                // an empty folder says so instead of showing a blank list
                let (f_big, f_txt) = (font(34, 400, rustshell_common::style::icon_face()) as HFONT, font(12, 400, ui_face()) as HFONT);
                SetBkMode(dc, TRANSPARENT as i32);
                let mid = cr.bottom / 3;
                let of = SelectObject(dc, f_big);
                text(dc, "\u{E8B7}", rc(0, mid - sc(40), cr.right, mid + sc(10)), mix(listbg(), pal().dim, 0.5), DT_CENTER);
                SelectObject(dc, f_txt);
                let msg = if SEARCHING.with_borrow(|s| s.is_some()) { t!("Ничего не найдено", "Nothing found", ja: "何も見つかりません", pt: "Nada encontrado", zh: "未找到任何内容") } else { t!("Эта папка пуста", "This folder is empty", ja: "このフォルダーは空です", pt: "Esta pasta está vazia", zh: "此文件夹为空") };
                text(dc, msg, rc(0, mid + sc(14), cr.right, mid + sc(40)), pal().dim, DT_CENTER);
                SelectObject(dc, of);
                DeleteObject(f_big);
                DeleteObject(f_txt);
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ST.with(|c| {
                let mut st = c.try_borrow_mut().ok()?;
                let State { dir, rows, .. } = &mut *st;
                let r = rows.get_mut(i)?;
                if r.icon < 0 && !r.hdr { r.icon = icon_of(&dir.join(&r.name), r.dir); }
                Some((r.name.clone(), r.dir, r.time, r.size, r.sized, r.icon, r.hdr, crate::is_net(&*dir)))
            });
            let Some(paint) = PAINT.get() else { return CDRF_DODEFAULT as isize }; // an item drawn outside our paint
            let Some((name, is_dir, time, size, sized, icon, hdr, net)) = row else { return CDRF_DODEFAULT as isize };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            let row_r = rc(0, r.top, cr.right, r.bottom);
            FillRect(dc, &row_r, row_brush());
            if hdr {
                // a date heading: only its name, in the accent colour, never highlighted
                let x0 = r.left;
                if FONTS.get().0 == 0 { FONTS.set((font(12, 400, ui_face()), font(11, 400, ui_face()))); }
                SetBkMode(dc, TRANSPARENT as i32);
                let of = SelectObject(dc, FONTS.get().0 as HFONT);
                text(dc, &name[1..], rc(x0 + sc(16), r.top + sc(8), cr.right, r.bottom), pal().accent, DT_LEFT);
                fill(dc, rc(sc(16), r.bottom - 1, cr.right - sc(16), r.bottom), pal().line, 0);
                SelectObject(dc, of);
                return CDRF_SKIPDEFAULT as isize;
            }
            let sel = SendMessageW(list, LVM_GETITEMSTATE, i, (LVIS_SELECTED | LVIS_DROPHILITED) as isize) as u32 & (LVIS_SELECTED | LVIS_DROPHILITED) != 0; // or a drag is over it
            let hot = ROWHOT.get() == i as isize;
            let focus = GetFocus() == list;
            let pill = rc(sc(6), r.top + sc(2), cr.right - sc(6), r.bottom - sc(2));
            let bg = match (sel, focus) {
                (true, true) => mix(listbg(), pal().accent, if hot { 0.26 } else { 0.20 }),
                (true, false) => mix(listbg(), pal().text, 0.10),
                _ if hot => mix(listbg(), pal().text, 0.055),
                _ => listbg(),
            };
            if bg != listbg() { fill(dc, pill, bg, sc(10)); }
            if sel { fill(dc, rc(pill.left, pill.top + sc(8), pill.left + sc(3), pill.bottom - sc(8)), if focus { pal().accent } else { pal().dim }, sc(3)); }
            // the column widths, the image list and one picture's size: asked once per paint, not once per row
            let (cw, himl, iw, ih) = (paint.cw, paint.himl, paint.iw, paint.ih);
            let x: Vec<i32> = (0..4).map(|k| r.left + cw[..k].iter().sum::<i32>()).collect();
            if icon >= 0 { ImageList_Draw(himl as _, icon, dc, x[0] + sc(16), (r.top + r.bottom - ih) / 2, ILD_TRANSPARENT); }
            if FONTS.get().0 == 0 { FONTS.set((font(12, 400, ui_face()), font(11, 400, ui_face()))); }
            let (f_name, f_det) = FONTS.get();
            SetBkMode(dc, TRANSPARENT as i32);
            let of = SelectObject(dc, f_name as HFONT);
            let p = Path::new(&name);
            let hit_of_search = p.is_absolute(); // search hits are absolute paths: show the name, and where it lies in the type column
            let shown = if hit_of_search { p.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned()) } else { name.clone() };
            text(dc, &shown, rc(x[0] + sc(16) + iw + sc(12), r.top, x[1] - sc(8), r.bottom), pal().text, DT_LEFT);
            SelectObject(dc, f_det as HFONT);
            let dim = if sel { mix(pal().dim, pal().text, 0.45) } else { pal().dim };
            text(dc, &cached_date(time), rc(x[1] + sc(10), r.top, x[2] - sc(8), r.bottom), dim, DT_LEFT);
            // a row of Network is a device the shell found: no date, and "network device" in place of a file type
            let kind = if net { t!("Сетевое устройство", "Network device", ja: "ネットワーク デバイス", pt: "Dispositivo de rede", zh: "网络设备").to_string() } else if hit_of_search { p.parent().map_or(String::new(), |d| d.to_string_lossy().into_owned()) } else { cached_kind(&name, is_dir) };
            text(dc, &kind, rc(x[2] + sc(10), r.top, x[3] - sc(8), r.bottom), dim, DT_LEFT | DT_PATH_ELLIPSIS);
            // a folder's size is walked only once it is asked for (picked, or shown here): until then the cell is empty
            if !is_dir || sized { text(dc, &cached_size(size), rc(x[3], r.top, x[3] + cw[3] - sc(14), r.bottom), dim, DT_RIGHT); }
            SelectObject(dc, of);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

/// Name column takes what the other three leave, so the list never needs a horizontal scrollbar.
pub unsafe fn fit_columns(list: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let rest: i32 = (1..4).map(|k| SendMessageW(list, LVM_GETCOLUMNWIDTH, k, 0) as i32).sum();
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, (cr.right - rest).max(sc(200)) as isize);
}

/// The list row under the pointer (-1: none), kept by the list's subclass.
pub fn row_hot() -> isize { ROWHOT.get() }

/// Repaints one row (hover moved on or off it).
unsafe fn redraw_row(list: HWND, i: isize) {
    if i < 0 { return; }
    let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
    if SendMessageW(list, LVM_GETITEMRECT, i as usize, &mut r as *mut _ as isize) != 0 {
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(list, &mut cr);
        // the medium icons draw the plate and the name below the control's item rectangle (see grid_draw): the band of a
        // row reaches past it, or a plate left there would stay behind after the item is no longer under the pointer
        let extra = if super::view() == super::V_MEDIUM { line_h() * 2 + sc(8) } else { 0 };
        InvalidateRect(list, &rc(0, r.top, cr.right, (r.bottom + extra).min(cr.bottom)), 0);
    }
}

/// Column header, drawn by hand: bar colour, white / dim title, a sort arrow on the sorted column. The header reports its
/// custom draw to its parent, the list, so the hook sits on the list.
unsafe extern "system" fn list_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if m == WM_MOUSEMOVE {
        // hover row for list_draw
        let mut ht: LVHITTESTINFO = std::mem::zeroed();
        ht.pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
        let i = SendMessageW(h, LVM_HITTEST, 0, &mut ht as *mut _ as isize);
        let old = ROWHOT.replace(i);
        if old != i {
            redraw_row(h, old);
            redraw_row(h, i);
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
        }
    } else if m == WM_MOUSELEAVE {
        redraw_row(h, ROWHOT.replace(-1));
    } else if m == WM_SETFOCUS || m == WM_KILLFOCUS {
        InvalidateRect(h, ptr::null(), 0); // the selection is accent-coloured only while the list has the focus
    }
    if m == WM_NOTIFY {
        let nm = &*(lp as *const NMCUSTOMDRAW);
        let hdr = SendMessageW(h, LVM_GETHEADER, 0, 0) as HWND;
        if nm.hdr.hwndFrom == hdr && nm.hdr.code == NM_CUSTOMDRAW {
            return match nm.dwDrawStage {
                CDDS_PREPAINT => {
                    let b = CreateSolidBrush(pal().bg); // the bar behind the columns too
                    FillRect(nm.hdc, &nm.rc, b);
                    DeleteObject(b);
                    CDRF_NOTIFYITEMDRAW as isize
                }
                CDDS_ITEMPREPAINT => {
                    let (dc, r, i) = (nm.hdc, nm.rc, nm.dwItemSpec);
                    let b = CreateSolidBrush(pal().bg);
                    FillRect(dc, &r, b);
                    DeleteObject(b);
                    fill(dc, rc(r.right - 1, r.top + sc(8), r.right, r.bottom - sc(8)), pal().line, 0);
                    let mut buf = [0u16; 128];
                    let mut it: HDITEMW = std::mem::zeroed();
                    it.mask = HDI_TEXT;
                    it.pszText = buf.as_mut_ptr();
                    it.cchTextMax = 128;
                    SendMessageW(hdr, HDM_GETITEMW, i, &mut it as *mut _ as isize);
                    let sorted = SORT_COL.load(Relaxed) == i;
                    let arrow = if !sorted { "" } else if SORT_ASC.load(Relaxed) { "  \u{2191}" } else { "  \u{2193}" };
                    let f = font(12, if sorted { 600 } else { 400 }, ui_face()) as HFONT;
                    let of = SelectObject(dc, f);
                    SetBkMode(dc, TRANSPARENT as i32);
                    let align = if i == 3 { DT_RIGHT } else { DT_LEFT }; // the size column is right-aligned like its numbers
                    text(dc, &format!("{}{arrow}", wstr(buf.as_ptr())), rc(r.left + sc(10), r.top, r.right - sc(12), r.bottom), if sorted { pal().text } else { pal().dim }, align);
                    SelectObject(dc, of);
                    DeleteObject(f);
                    CDRF_SKIPDEFAULT as isize
                }
                _ => 0,
            };
        }
    }
    DefSubclassProc(h, m, wp, lp)
}

// ---------- layout and hit testing ----------

struct Layout { tabs: Vec<RECT>, close: Vec<RECT>, plus: RECT, back: RECT, fwd: RECT, up: RECT, reload: RECT, pill: RECT, search: RECT, view: RECT, pair: RECT, cmds: Vec<RECT>, new: RECT, sort: RECT }

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }

fn layout(cw: i32, n: usize) -> Layout {
    let (ty0, ty1) = (sc(8), sc(36));
    let tw = ((cw - sc(12) * 2 - sc(36)) / n.max(1) as i32 - sc(4)).clamp(sc(90), sc(220));
    let tabs: Vec<RECT> = (0..n as i32).map(|i| { let l = sc(12) + i * (tw + sc(4)); rc(l, ty0, l + tw, ty1) }).collect();
    let close = tabs.iter().map(|t| rc(t.right - sc(26), (t.top + t.bottom) / 2 - sc(10), t.right - sc(6), (t.top + t.bottom) / 2 + sc(10))).collect();
    let px = tabs.last().map_or(sc(12), |t| t.right + sc(4));
    let plus = rc(px, ty0 + sc(2), px + sc(26), ty1 - sc(2));
    // the second band: back / forward / up / reload, the address pill, and the search box along the right edge
    let (by0, by1, bs) = (sc(44), sc(80), sc(36));
    let btn = |i: i32| rc(sc(10) + i * (bs + sc(2)), by0, sc(10) + i * (bs + sc(2)) + bs, by1);
    let reload = btn(3);
    let sw = sc(208).min((cw / 4).max(sc(120)));
    let search = rc(cw - sc(10) - sw, by0, cw - sc(10), by1);
    let pill = rc(reload.right + sc(8), by0, search.left - sc(8), by1);
    // the third band: new | cut copy paste rename delete | sort | view, in the order Windows 11 puts them
    let (ay0, ay1) = (sc(88), sc(124));
    let new = rc(sc(10), ay0, sc(10) + sc(80), ay1);
    let mut cmds = Vec::with_capacity(5);
    let mut x = new.right + sc(12);
    for _ in 0..5 { cmds.push(rc(x, ay0, x + sc(34), ay1)); x += sc(34) + sc(2); }
    x += sc(8);
    let sort = rc(x, ay0, x + sc(92), ay1);
    x = sort.right + sc(12);
    let view = rc(x, ay0, x + sc(96), ay1);
    // the side-by-side switch stands after 查看: it changes the window's shape, not what the list shows
    let pair = rc(view.right + sc(8), ay0, view.right + sc(8) + sc(104), ay1);
    Layout { tabs, close, plus, back: btn(0), fwd: btn(1), up: btn(2), reload, pill, search, view, pair, cmds, new, sort }
}

fn inside(r: &RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }

fn hit(l: &Layout, x: i32, y: i32) -> i32 {
    for (i, c) in l.close.iter().enumerate() { if inside(c, x, y) && l.tabs.len() > 1 { return CLOSE + i as i32; } }
    for (i, t) in l.tabs.iter().enumerate() { if inside(t, x, y) { return TAB + i as i32; } }
    for (k, r) in [(BACK, &l.back), (FWD, &l.fwd), (UP, &l.up), (RELOAD, &l.reload), (SEARCH, &l.search), (VIEWB, &l.view), (PAIRB, &l.pair), (PLUS, &l.plus), (NEWB, &l.new), (SORTB, &l.sort)] {
        if k == PAIRB && super::pane_mode() { continue; } // the paired window has no switch of its own: it *is* the second side
        if inside(r, x, y) { return k; }
    }
    for (i, r) in l.cmds.iter().enumerate() { if inside(r, x, y) { return CMD + i as i32; } }
    NONE
}

/// Puts the address box inside the pill.
pub fn place_edit(chrome: HWND) {
    unsafe {
        let edit = ST.with(|c| c.try_borrow().map_or(ptr::null_mut(), |s| s.edit));
        if edit.is_null() { return; }
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(chrome, &mut r);
        let p = layout(r.right, 1).pill;
        let eh = sc(20);
        MoveWindow(edit, p.left + sc(40), (p.top + p.bottom - eh) / 2, (p.right - p.left - sc(40) - sc(16)).max(0), eh, 1);
        if GetFocus() != edit { ShowWindow(edit, SW_HIDE); } // the path parts are painted instead until the pill is clicked
    }
}

// ---------- toolbar tooltips ----------

thread_local! {
    static TIP: Cell<isize> = const { Cell::new(0) }; // the chrome's tooltip window, made on first hover
    static TIPKEY: Cell<i32> = const { Cell::new(NONE) }; // button under the pointer while a tip may be due
}
const TIP_TIMER: usize = 7; // the hover delay, Explorer's half second

/// What a toolbar icon does, worded like Explorer's own tooltips.
fn tip_text(k: i32) -> Option<&'static str> {
    Some(match k {
        BACK => t!("Назад (Alt+←)", "Back (Alt+Left arrow)", ja: "戻る (Alt+←)", pt: "Voltar (Alt+←)", zh: "后退 (Alt+←)"),
        FWD => t!("Вперёд (Alt+→)", "Forward (Alt+Right arrow)", ja: "進む (Alt+→)", pt: "Avançar (Alt+→)", zh: "前进 (Alt+→)"),
        UP => t!("Вверх (Alt+↑)", "Up (Alt+Up arrow)", ja: "上へ (Alt+↑)", pt: "Acima (Alt+↑)", zh: "向上 (Alt+↑)"),
        RELOAD => t!("Обновить (F5)", "Refresh (F5)", ja: "最新の情報に更新 (F5)", pt: "Atualizar (F5)", zh: "刷新 (F5)"),
        SEARCH => t!("Поиск (Ctrl+E)", "Search (Ctrl+E)", ja: "検索 (Ctrl+E)", pt: "Pesquisar (Ctrl+E)", zh: "在此电脑中搜索 (Ctrl+E)"),
        VIEWB => t!("Вид", "View", ja: "表示", pt: "Exibir", zh: "查看"),
        PAIRB => t!("Бок о бок: два окна рядом (Ctrl+Shift+D)", "Side by side: two windows (Ctrl+Shift+D)", ja: "並べて表示: 2 つのウィンドウ (Ctrl+Shift+D)", pt: "Lado a lado: duas janelas (Ctrl+Shift+D)", zh: "并排对比：两个窗口 (Ctrl+Shift+D)"),
        NEWB => t!("Создать", "New", ja: "新規作成", pt: "Novo", zh: "新建"),
        SORTB => t!("Сортировка", "Sort", ja: "並べ替え", pt: "Classificar", zh: "排序"),
        PLUS => t!("Новая вкладка (Ctrl+T)", "New tab (Ctrl+T)", ja: "新しいタブ (Ctrl+T)", pt: "Nova guia (Ctrl+T)", zh: "新建标签页 (Ctrl+T)"),
        k if (CMD..CMD + 5).contains(&k) => match k - CMD {
            0 => t!("Вырезать (Ctrl+X)", "Cut (Ctrl+X)", ja: "切り取り (Ctrl+X)", pt: "Recortar (Ctrl+X)", zh: "剪切 (Ctrl+X)"),
            1 => t!("Копировать (Ctrl+C)", "Copy (Ctrl+C)", ja: "コピー (Ctrl+C)", pt: "Copiar (Ctrl+C)", zh: "复制 (Ctrl+C)"),
            2 => t!("Вставить (Ctrl+V)", "Paste (Ctrl+V)", ja: "貼り付け (Ctrl+V)", pt: "Colar (Ctrl+V)", zh: "粘贴 (Ctrl+V)"),
            3 => t!("Переименовать (F2)", "Rename (F2)", ja: "名前の変更 (F2)", pt: "Renomear (F2)", zh: "重命名 (F2)"),
            _ => t!("Удалить (Del)", "Delete (Del)", ja: "削除 (Del)", pt: "Excluir (Del)", zh: "删除 (Del)"),
        },
        k if (CLOSE..CLOSE + 64).contains(&k) => t!("Закрыть вкладку (Ctrl+W)", "Close tab (Ctrl+W)", ja: "タブを閉じる (Ctrl+W)", pt: "Fechar guia (Ctrl+W)", zh: "关闭标签页 (Ctrl+W)"),
        _ => return None,
    })
}

fn key_rect(l: &Layout, k: i32) -> Option<RECT> {
    Some(match k {
        BACK => l.back, FWD => l.fwd, UP => l.up, RELOAD => l.reload, SEARCH => l.search, VIEWB => l.view, PAIRB => l.pair, PLUS => l.plus, NEWB => l.new, SORTB => l.sort,
        k if (CMD..CMD + 5).contains(&k) => *l.cmds.get((k - CMD) as usize)?,
        k if (CLOSE..CLOSE + 64).contains(&k) => *l.close.get((k - CLOSE) as usize)?,
        _ => return None,
    })
}

unsafe fn tip_make(h: HWND) -> HWND {
    let t = CreateWindowExW(WS_EX_TOPMOST, w("tooltips_class32").as_ptr(), ptr::null(), WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
        CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, h, 0 as _, GetModuleHandleW(ptr::null()), ptr::null());
    if t.is_null() { return t; }
    let mut ti: TTTOOLINFOW = std::mem::zeroed();
    ti.cbSize = size_of::<TTTOOLINFOW>() as u32;
    ti.uFlags = TTF_TRACK | TTF_ABSOLUTE; // shown and placed by hand, so the tip follows the very button that is hovered
    ti.hwnd = h;
    ti.uId = 1;
    SendMessageW(t, TTM_ADDTOOLW, 0, &mut ti as *mut _ as isize);
    SendMessageW(t, TTM_SETMAXTIPWIDTH, 0, sc(320) as isize);
    SendMessageW(t, TTM_SETDELAYTIME, 3, 5000); // TTDT_AUTOPOP = 3: a tip goes away by itself after five seconds
    t
}

unsafe fn tip_hide(h: HWND) {
    let t = TIP.get() as HWND;
    if t.is_null() { return; }
    let mut ti: TTTOOLINFOW = std::mem::zeroed();
    ti.cbSize = size_of::<TTTOOLINFOW>() as u32;
    ti.hwnd = h;
    ti.uId = 1;
    SendMessageW(t, TTM_TRACKACTIVATE, 0, &mut ti as *mut _ as isize);
}

unsafe fn tip_show(h: HWND, k: i32) {
    let Some(txt) = tip_text(k) else { tip_hide(h); return; };
    let mut t = TIP.get() as HWND;
    if t.is_null() { t = tip_make(h); TIP.set(t as isize); }
    if t.is_null() { return; }
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let l = layout(cr.right, ST.with(|c| c.try_borrow().map_or(1, |s| s.tabs.len())));
    let Some(br) = key_rect(&l, k) else { tip_hide(h); return; };
    let text = w(txt);
    let mut ti: TTTOOLINFOW = std::mem::zeroed();
    ti.cbSize = size_of::<TTTOOLINFOW>() as u32;
    ti.hwnd = h;
    ti.uId = 1;
    ti.lpszText = text.as_ptr() as *mut u16;
    SendMessageW(t, TTM_UPDATETIPTEXTW, 0, &mut ti as *mut _ as isize);
    let mut p = POINT { x: (br.left + br.right) / 2, y: br.bottom + sc(3) }; // under the button, its middle on it
    ClientToScreen(h, &mut p);
    SendMessageW(t, TTM_TRACKPOSITION, 0, (((p.y as isize) & 0xFFFF) << 16) | ((p.x as isize) & 0xFFFF));
    SendMessageW(t, TTM_TRACKACTIVATE, 1, &mut ti as *mut _ as isize);
}

// ---------- painting ----------

/// GDI+ for anti-aliased rounded shapes (started once in main); fill() falls back to plain GDI without it.
pub fn gdiplus_start() {
    use windows_sys::Win32::Graphics::GdiPlus::{GdiplusStartup, GdiplusStartupInput};
    unsafe {
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        GdiplusStartup(&mut tok, &inp, ptr::null_mut());
    }
}

/// Fills `r` (right / bottom exclusive) in `c` at `a` of 255 (the wallpaper shows through: the desktop's names sit on a
/// picture, not on a surface); `rad` > 0 rounds the corners, anti-aliased.
pub(crate) unsafe fn fill_alpha(dc: HDC, r: RECT, c: u32, a: u8, rad: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let (wd, ht) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if wd <= 0.0 || ht <= 0.0 { return; }
    let rad = if rustshell_common::style::style().square() { 0 } else { rad };
    let mut g: *mut GpGraphics = ptr::null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+ (or a plain rectangle): a hatched brush would be worse than nothing, so a solid one at half strength
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(wd).min(ht));
    let mut path: *mut GpPath = ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y + ht - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + ht - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill((a as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// Fills `r` (right / bottom exclusive) in `c`; `rad` > 0 rounds the corners (rad = corner diameter), anti-aliased.
pub(crate) unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    let rad = if rustshell_common::style::style().square() { 0 } else { rad };
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let (wd, ht) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if wd <= 0.0 || ht <= 0.0 { return; }
    let mut g: *mut GpGraphics = ptr::null_mut();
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
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(wd).min(ht));
    let mut path: *mut GpPath = ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y + ht - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + ht - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

// ---------- anti-aliased shapes on a colour-keyed window ----------
//
// A colour-keyed window (LWA_COLORKEY) shows a pixel as it is or not at all, so a shape drawn straight into it can only
// be whole pixels: the rounded corner of a desktop box comes out as a staircase. Drawing it into a colour-keyed window
// with GDI+ does not help either -- a half-covered pixel blends towards the *key* colour, which for a dark corner on a
// light wallpaper reads as a thicker hard edge, not a softer one.
//
// A Layer rasterises the shapes into an ARGB bitmap first; when it is flushed, every partly covered pixel is mixed with
// the picture the shape will cover, read through `under`, and written opaque. The result is a real anti-aliased edge on
// the wallpaper, and the transparent rest still goes out as the key colour.

/// `PixelFormat32bppARGB` -- windows-sys does not carry the GDI+ pixel format constants.
const PIXFMT_ARGB: i32 = 0x0026_200A;

pub(crate) struct Layer {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bits: *mut u32,
    bmp: HBITMAP,
    mem: HDC,
    old: HGDIOBJ,
    img: *mut windows_sys::Win32::Graphics::GdiPlus::GpBitmap,
    g: *mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics,
}

impl Layer {
    /// An empty (fully transparent) layer `w` x `h` whose top-left corner lands at `x`, `y` of the target DC.
    pub(crate) unsafe fn new(x: i32, y: i32, w: i32, h: i32) -> Option<Layer> {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        if w <= 0 || h <= 0 { return None; }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down, so a row in memory is a row on screen
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let bmp = CreateDIBSection(ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() { return None; }
        let mut img: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(w, h, w * 4, PIXFMT_ARGB, bits as *const u8, &mut img) != 0 || img.is_null() {
            DeleteObject(bmp as _);
            return None;
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(img as *mut GpImage, &mut g) != 0 || g.is_null() {
            GdipDisposeImage(img as *mut GpImage);
            DeleteObject(bmp as _);
            return None;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): a 1 px line on an integer edge stays 1 px
        let mem_ = CreateCompatibleDC(ptr::null_mut());
        let old = SelectObject(mem_, bmp as _);
        Some(Layer { x, y, w, h, bits: bits as *mut u32, bmp, mem: mem_, old, img, g })
    }

    /// A filled rounded rectangle; `radius` is the corner radius, 0 = square.
    pub(crate) unsafe fn fill_round(&self, r: RECT, c: u32, radius: i32) {
        let path = self.path(r, radius);
        if path.is_null() { return; }
        self.fill_path(path, c);
    }

    /// The same shape at `alpha` (0..255): the pixels it covers come out partly transparent, and `commit` mixes them with
    /// what is under, so a plate can wear the bar's own strength over the wallpaper instead of a flat colour.
    pub(crate) unsafe fn fill_round_a(&self, r: RECT, c: u32, alpha: u8, radius: i32) {
        let path = self.path(r, radius);
        if path.is_null() { return; }
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let mut b: *mut GpSolidFill = ptr::null_mut();
        if GdipCreateSolidFill(argb(alpha, c), &mut b) != 0 || b.is_null() {
            GdipDeletePath(path);
            return;
        }
        GdipFillPath(self.g, b as *mut GpBrush, path);
        GdipDeleteBrush(b as *mut GpBrush);
        GdipDeletePath(path);
    }

    /// The same shape wearing a ramp across its width: `stops` are `(position 0..1, colour)` pairs, every colour at `alpha`.
    /// A plate that carries the 炫彩 underlay needs this — a horizontal GDI+ line brush interpolates the colours in the
    /// direction the rainbow runs, and a preset blend lets the ramp hold the rainbow's own curve instead of one straight
    /// fade between two ends. The stops are cut short of the plate's edges on purpose: the caller samples the rainbow where
    /// the plate actually stands, so a narrow plate shows a slice of it rather than a whole rainbow squeezed into its width.
    pub(crate) unsafe fn fill_round_ramp(&self, r: RECT, stops: &[(f32, u32)], alpha: u8, radius: i32) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let path = self.path(r, radius);
        if path.is_null() { return; }
        if stops.len() < 2 {
            if let Some(&(_, c)) = stops.first() {
                let b = self.brush_c(argb(alpha, c));
                if !b.is_null() {
                    GdipFillPath(self.g, b as *mut GpBrush, path);
                    GdipDeleteBrush(b as *mut GpBrush);
                }
            }
            GdipDeletePath(path);
            return;
        }
        let (l, t, rr, rb) = self.local(r);
        let rect = Rect { X: l, Y: t, Width: rr - l, Height: rb - t };
        let mut b: *mut GpLineGradient = ptr::null_mut();
        if GdipCreateLineBrushFromRectI(&rect, 0, 0, LinearGradientModeHorizontal, WrapModeTileFlipXY, &mut b) != 0 || b.is_null() {
            GdipDeletePath(path);
            return;
        }
        let cols: Vec<u32> = stops.iter().map(|&(_, c)| argb(alpha, c)).collect();
        let pos: Vec<f32> = stops.iter().map(|&(p, _)| p).collect();
        let st = GdipSetLinePresetBlend(b, cols.as_ptr(), pos.as_ptr(), cols.len() as i32);
        if st == 0 { GdipFillPath(self.g, b as *mut GpBrush, path); }
        GdipDeleteBrush(b as *mut GpBrush);
        GdipDeletePath(path);
    }

    /// The band between two rounded rectangles, filled once at `alpha`: the outer shape less the inner one, in one path
    /// with the alternate fill rule. A plate's shade has to go this way round — filled rings would land under the plate
    /// itself, and a plate that is see-through would take their tint across its whole face.
    pub(crate) unsafe fn fill_ring_a(&self, inner: RECT, outer: RECT, c: u32, alpha: u8, rin: i32, rout: i32) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let po = self.path(outer, rout);
        if po.is_null() { return; }
        let pi = self.path(inner, rin);
        if pi.is_null() {
            GdipDeletePath(po);
            return;
        }
        // `connect` 0: the inner shape stays a figure of its own, so the alternate rule leaves it hollow
        let mut ok = GdipAddPathPath(po, pi, 0) == 0;
        if ok { ok = GdipSetPathFillMode(po, FillModeAlternate) == 0; }
        GdipDeletePath(pi);
        if !ok {
            GdipDeletePath(po);
            return;
        }
        let mut b: *mut GpSolidFill = ptr::null_mut();
        if GdipCreateSolidFill(argb(alpha, c), &mut b) == 0 && !b.is_null() {
            GdipFillPath(self.g, b as *mut GpBrush, po);
            GdipDeleteBrush(b as *mut GpBrush);
        }
        GdipDeletePath(po);
    }

    /// A rounded rectangle outline `width` px wide, drawn inside `r`.
    pub(crate) unsafe fn stroke_round(&self, r: RECT, c: u32, radius: i32, width: i32) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let width = width.max(1);
        // the outline is centred on its path, and an integer coordinate is a pixel boundary, so the path goes half a
        // width in: a 1 px frame then lands on the one pixel row it means instead of fading over two half-lit ones
        let half = width as f32 / 2.0;
        let (l, t, rr, rb) = self.local(r);
        let path = self.path_f(
            l as f32 + half,
            t as f32 + half,
            (rr - l) as f32 - width as f32,
            (rb - t) as f32 - width as f32,
            (radius as f32 - half).max(0.0),
        );
        if path.is_null() { return; }
        let mut pen: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(argb(255, c), width as f32, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipDrawPath(self.g, pen, path);
            GdipDeletePen(pen);
        }
        GdipDeletePath(path);
    }

    /// A filled rectangle with square corners.
    pub(crate) unsafe fn fill_rect(&self, r: RECT, c: u32) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let b = self.brush(c);
        if b.is_null() { return; }
        let (l, t, rr, rb) = self.local(r);
        GdipFillRectangleI(self.g, b as *mut GpBrush, l, t, rr - l, rb - t);
        GdipDeleteBrush(b as *mut GpBrush);
    }

    /// A filled rectangle with a radius per corner, `[top-left, top-right, bottom-right, bottom-left]`: a piece that has
    /// to follow one rounded corner of a box (the resize grip) while its other corners stay square. Each radius is
    /// clamped only so that the two corners sharing an edge still leave a straight run between them — a patch is often
    /// smaller than the corner it copies (a 13 px grip on a 12 px radius), and clamping to half its own side would cut a
    /// shallower arc, which then pokes out past the box's own corner.
    pub(crate) unsafe fn fill_corners(&self, r: RECT, c: u32, radii: [i32; 4]) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let (l, t, rr, rb) = self.local(r);
        let (x, y, w, h) = (l as f32, t as f32, (rr - l) as f32, (rb - t) as f32);
        if w <= 0.0 || h <= 0.0 { return; }
        let [mut tl, mut tr, mut br, mut bl] = radii.map(|v| (v as f32).max(0.0));
        // a share of an edge: two corners on the same edge may use the whole edge between them, never more
        for _ in 0..2 {
            if tl + tr > w { let k = w / (tl + tr); tl *= k; tr *= k; }
            if tr + br > h { let k = h / (tr + br); tr *= k; br *= k; }
            if br + bl > w { let k = w / (br + bl); br *= k; bl *= k; }
            if bl + tl > h { let k = h / (bl + tl); bl *= k; tl *= k; }
        }
        let mut p: *mut GpPath = ptr::null_mut();
        if GdipCreatePath(FillModeAlternate, &mut p) != 0 || p.is_null() { return; }
        // clockwise from the top edge: a straight run between two corners is w - r1 - r2, and every arc is a quarter
        // circle of diameter 2r turned the way that corner turns
        GdipAddPathLine(p, x + tl, y, x + w - tr, y);
        if tr > 0.0 { GdipAddPathArc(p, x + w - tr * 2.0, y, tr * 2.0, tr * 2.0, 270.0, 90.0); }
        GdipAddPathLine(p, x + w, y + tr, x + w, y + h - br);
        if br > 0.0 { GdipAddPathArc(p, x + w - br * 2.0, y + h - br * 2.0, br * 2.0, br * 2.0, 0.0, 90.0); }
        GdipAddPathLine(p, x + w - br, y + h, x + bl, y + h);
        if bl > 0.0 { GdipAddPathArc(p, x, y + h - bl * 2.0, bl * 2.0, bl * 2.0, 90.0, 90.0); }
        GdipAddPathLine(p, x, y + h - bl, x, y + tl);
        if tl > 0.0 { GdipAddPathArc(p, x, y, tl * 2.0, tl * 2.0, 180.0, 90.0); }
        GdipClosePathFigure(p);
        self.fill_path(p, c);
    }

    unsafe fn brush(&self, c: u32) -> *mut windows_sys::Win32::Graphics::GdiPlus::GpSolidFill {
        self.brush_c(argb(255, c))
    }

    /// A solid brush for a colour that already carries its alpha (see `argb`), where `brush` is the opaque way in.
    unsafe fn brush_c(&self, v: u32) -> *mut windows_sys::Win32::Graphics::GdiPlus::GpSolidFill {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let mut b: *mut GpSolidFill = ptr::null_mut();
        if GdipCreateSolidFill(v, &mut b) != 0 { return ptr::null_mut(); }
        b
    }

    unsafe fn fill_path(&self, path: *mut windows_sys::Win32::Graphics::GdiPlus::GpPath, c: u32) {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let b = self.brush(c);
        if b.is_null() { return; }
        GdipFillPath(self.g, b as *mut GpBrush, path);
        GdipDeleteBrush(b as *mut GpBrush);
        GdipDeletePath(path);
    }

    fn local(&self, r: RECT) -> (i32, i32, i32, i32) {
        (r.left - self.x, r.top - self.y, r.right - self.x, r.bottom - self.y)
    }

    /// The rounded path of `r` in layer coordinates, radius in pixels; null when it has no area.
    unsafe fn path(&self, r: RECT, radius: i32) -> *mut windows_sys::Win32::Graphics::GdiPlus::GpPath {
        let (l, t, rr, rb) = self.local(r);
        self.path_f(l as f32, t as f32, (rr - l) as f32, (rb - t) as f32, radius as f32)
    }

    /// The rounded path of a float rectangle; a half pixel here is what puts a hairline on a pixel instead of between two.
    unsafe fn path_f(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> *mut windows_sys::Win32::Graphics::GdiPlus::GpPath {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        if w <= 0.0 || h <= 0.0 { return ptr::null_mut(); }
        let d = (radius * 2.0).min(w).min(h).max(0.0);
        let mut p: *mut GpPath = ptr::null_mut();
        if GdipCreatePath(FillModeAlternate, &mut p) != 0 || p.is_null() { return ptr::null_mut(); }
        if d > 0.0 {
            GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
        } else {
            GdipAddPathRectangle(p, x, y, w, h);
        }
        GdipClosePathFigure(p);
        p
    }

    /// Flushes the layer to `dc`: the key colour where nothing was drawn, and every partly covered pixel mixed with
    /// what `under` says is there (the wallpaper), so the edge ends in the picture rather than in the key colour.
    /// `under` is asked only about covered pixels, so the caller can sample a bitmap without paying for it per pixel.
    pub(crate) unsafe fn commit<F>(self, dc: HDC, key: u32, under: F)
    where F: Fn(i32, i32) -> Option<u32> {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        GdipDeleteGraphics(self.g);
        GdipDisposeImage(self.img as *mut GpImage);
        let k32 = argb(255, key);
        let n = (self.w * self.h) as usize;
        for i in 0..n {
            let p = *self.bits.add(i);
            let a = p >> 24;
            if a == 0 {
                *self.bits.add(i) = k32; // BitBlt takes the RGB only: the key has to be the pixels, not the alpha
                continue;
            }
            if a == 255 {
                *self.bits.add(i) = p | 0xFF00_0000;
                continue;
            }
            let u = under((i as i32 % self.w) + self.x, (i as i32 / self.w) + self.y).map_or(k32 & 0xFFFFFF, |c| c);
            let m = |s: u32, d: u32| ((s * a + d * (255 - a) + 127) / 255) & 255;
            let r = m((p >> 16) & 255, u & 255); // 0xAARRGGBB <-> COLORREF 0x00BBGGRR
            let gch = m((p >> 8) & 255, (u >> 8) & 255);
            let b = m(p & 255, (u >> 16) & 255);
            *self.bits.add(i) = 0xFF00_0000 | (r << 16) | (gch << 8) | b;
        }
        BitBlt(dc, self.x, self.y, self.w, self.h, self.mem, 0, 0, SRCCOPY);
        SelectObject(self.mem, self.old);
        DeleteDC(self.mem);
        DeleteObject(self.bmp as _);
    }
}

/// A COLORREF plus an alpha, in the ARGB order GDI+ takes.
pub(crate) fn argb(a: u8, c: u32) -> u32 {
    (a as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

pub(crate) unsafe fn text(dc: HDC, s: &str, mut r: RECT, c: u32, flags: u32) {
    SetTextColor(dc, c);
    DrawTextW(dc, w(s).as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

/// One line of a desktop icon's name: the light text with the soft shadow Windows puts under it. The shadow is the very
/// same line drawn once into a 32 bpp mask with the same font, colour and flags, blurred (two box passes over both axes,
/// which the eye reads as a gaussian), forced to black and alpha blended one pixel under where the name goes. A blur is
/// what Explorer's own shadow is, and it is the one shape that keeps its look from 8 pt to 16 pt alike — a handful of
/// offset copies starts to show as repeated letters once the glyphs grow. The name itself stays GDI, so the ClearType
/// antialiasing the list's font asks for reaches the screen. `c` is the text colour, a COLORREF.
pub(crate) unsafe fn name_text(dc: HDC, s: &str, r: RECT, c: u32) {
    // the glyph height the list was given is what the shadow is measured off, so it grows and softens with the font
    // Settings picks (a 16 pt name needs a wider halo than a 9 pt one); 13 px is the 10 pt default it was tuned on
    let mut lf: LOGFONTW = std::mem::zeroed();
    let obj = GetCurrentObject(dc, OBJ_FONT as u32);
    let h = if !obj.is_null() && GetObjectW(obj, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut _) != 0 && lf.lfHeight != 0 {
        lf.lfHeight.unsigned_abs() as f32
    } else {
        13.0
    };
    let st = (h * 0.09).max(0.8);
    if !soft_shadow(dc, s, r, st, (h / 13.0).clamp(0.75, 2.5)) {
        // no mask to be had: the hard copy the control used to ask comctl32 for
        let d = st.round().max(1.0) as i32;
        let mut sh = RECT { left: r.left + d, top: r.top + d, right: r.right + d, bottom: r.bottom + d };
        SetTextColor(dc, 0);
        DrawTextW(dc, w(s).as_ptr(), -1, &mut sh, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
    // the name on top of its own shadow, in the colour it was asked for
    let mut tr = r;
    SetTextColor(dc, c);
    DrawTextW(dc, w(s).as_ptr(), -1, &mut tr, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);
}

/// The soft shadow under a desktop icon — the same one the Dock puts under its icons (#dock): the icon's own alpha is
/// drawn into a 32 bpp mask, blurred, forced to black and alpha blended a couple of pixels below the icon, so it reads as
/// a lift off the wallpaper rather than a border around the picture. The mask of one icon is kept: a desktop repaint
/// draws every icon again, and blurring each one again would cost more than drawing the icon.
pub(crate) unsafe fn icon_shadow(dc: HDC, himl: isize, art: i32, iw: i32, ih: i32, x: i32, y: i32) -> bool {
    if himl == 0 || art < 0 || iw <= 0 || ih <= 0 {
        return false;
    }
    thread_local! {
        static MASKS: std::cell::RefCell<HashMap<(isize, i32, i32, i32), Vec<u32>>> = std::cell::RefCell::new(HashMap::new());
    }
    let r = sc(3).max(1); // the Dock's spread: three scaled pixels
    let dy = r + sc(1).max(1); // far enough below that the halo reads as a lift, not a ring around the picture
    let pad = r * 2; // room for the blur to spread into, or the halo is cut off at the edge of the icon
    let (bw, bh) = (iw + pad * 2, ih + pad * 2);
    let key = (himl, art, iw, ih);
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = bw;
    bi.bmiHeader.biHeight = -bh; // top down, so row 0 is the top the icon's rect counts from
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        return false;
    }
    let mdc = CreateCompatibleDC(dc);
    let old = SelectObject(mdc, bmp);
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (bw * bh) as usize);
    // Settings › Personalization › the shadow's density. The mask is kept without it, so turning the dial repaints at
    // once instead of blurring every icon again
    let strength = rustshell_common::style::icon_shadow_strength() as u32;
    if strength == 0 {
        SelectObject(mdc, old);
        DeleteDC(mdc);
        DeleteObject(bmp);
        return false;
    }
    let cached = MASKS.with_borrow(|m| m.get(&key).cloned());
    if let Some(c) = cached {
        for (d, s) in px.iter_mut().zip(c.iter()) {
            *d = (((*s >> 24) & 0xFF) * strength / 255) << 24; // made before, same icon and size: straight to the blend
        }
    } else {
        px.fill(0);
        let ic = ImageList_GetIcon(himl as _, art, ILD_TRANSPARENT as u32);
        if ic.is_null() {
            SelectObject(mdc, old);
            DeleteDC(mdc);
            DeleteObject(bmp);
            return false;
        }
        DrawIconEx(mdc, pad, pad, ic as HICON, iw, ih, 0, ptr::null_mut(), DI_NORMAL);
        DestroyIcon(ic);
        // the alpha a modern icon carries; a masked one leaves none, so its own brightness stands in for coverage
        for p in px.iter_mut() {
            let a = (*p >> 24) & 0xFF;
            *p = if a != 0 { a } else { (*p & 0xFF).max((*p >> 8) & 0xFF).max((*p >> 16) & 0xFF) } << 24;
        }
        blur_alpha(px, bw as usize, bh as usize, r);
        // the mask is kept at full coverage (the blur takes the peak back up to 255, as the Dock's does), and the density
        // Settings picks is laid on when it is blended — so turning the dial needs no new blur
        let peak = px.iter().map(|p| (*p >> 24) & 0xFF).max().unwrap_or(0).max(1);
        for p in px.iter_mut() {
            *p = (((*p >> 24) & 0xFF) * 255 / peak).min(255) << 24;
        }
        let mask = px.to_vec(); // at full coverage, whatever the dial says right now
        for p in px.iter_mut() {
            *p = (((*p >> 24) & 0xFF) * strength / 255) << 24;
        }
        MASKS.with_borrow_mut(|m| {
            if m.len() > 256 {
                m.clear(); // another icon size or DPI: the old masks are not worth keeping
            }
            m.insert(key, mask);
        });
    }
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    AlphaBlend(dc, x - pad, y - pad + dy, bw, bh, mdc, 0, 0, bw, bh, bf);
    SelectObject(mdc, old);
    DeleteDC(mdc);
    DeleteObject(bmp);
    true
}

/// The blur under one name, laid down before the name is drawn. False when Windows will not give a DIB section for the
/// mask, which leaves the caller its hard copy.
///
/// The mask is the same for the same name, size and font, and making it costs a DrawText and four passes of a box blur —
/// so it is kept: a desktop repaint draws every name again, and used to blur every one of them again.
unsafe fn soft_shadow(dc: HDC, s: &str, r: RECT, st: f32, k: f32) -> bool {
    let (wl, ht) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
    // room for the blur to spread into, or the halo would be cut off at the edge of the label
    let pad = (st * 2.5).ceil() as i32 + 2;
    let (bw, bh) = (wl + pad * 2, ht + pad * 2);
    // the font the name is drawn with is part of the mask: a name at another size has another halo
    let mut sig = 0u64;
    let f0 = GetCurrentObject(dc, OBJ_FONT as u32);
    if !f0.is_null() {
        let mut lf: LOGFONTW = std::mem::zeroed();
        if GetObjectW(f0, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut _) != 0 {
            let mut h = DefaultHasher::new();
            (lf.lfHeight, lf.lfWeight, lf.lfItalic, lf.lfFaceName).hash(&mut h);
            sig = h.finish();
        }
    }
    let key = (s.to_string(), wl, ht, sig);
    let cached = SHADOWS.with_borrow(|m| m.get(&key).cloned());
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = bw;
    bi.bmiHeader.biHeight = -bh; // top down, so row 0 is the top the label's rect counts from
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() { return false; }
    let mdc = CreateCompatibleDC(dc);
    let old = SelectObject(mdc, bmp);
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (bw * bh) as usize);
    if let Some(c) = cached {
        px.copy_from_slice(&c); // made before, same name and font: straight to the blend
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        AlphaBlend(dc, r.left - pad, r.top - pad + st.round() as i32, bw, bh, mdc, 0, 0, bw, bh, bf);
        SelectObject(mdc, old);
        DeleteDC(mdc);
        DeleteObject(bmp);
        return true;
    }
    px.fill(0);
    // the same font, colour and flags the name itself will be drawn with, so the mask lands exactly under it
    let f = GetCurrentObject(dc, OBJ_FONT as u32);
    let of = if f.is_null() { ptr::null_mut() } else { SelectObject(mdc, f) };
    SetBkMode(mdc, TRANSPARENT as i32);
    SetTextColor(mdc, 0x00FF_FFFF);
    let mut rc = RECT { left: pad, top: pad, right: pad + wl, bottom: pad + ht };
    DrawTextW(mdc, w(s).as_ptr(), -1, &mut rc, DT_CENTER | DT_SINGLELINE | DT_NOPREFIX);
    // GDI leaves the alpha byte of a DIB alone, so the coverage is read back out of the colour it did write
    for p in px.iter_mut() {
        let v = (*p & 0xFF).max((*p >> 8) & 0xFF).max((*p >> 16) & 0xFF);
        *p = v << 24;
    }
    blur_alpha(px, bw as usize, bh as usize, ((st * 1.3).round() as i32).clamp(1, 4));
    // the blur spreads every stroke over its neighbours, so the darkness comes back up afterwards: `232` is what reads
    // like Explorer's, a little less as the glyphs grow so that long names do not end up outlined
    let peak = px.iter().map(|p| (*p >> 24) & 0xFF).max().unwrap_or(0) as f32;
    let want = (232.0f32 / k.powf(0.20)).min(255.0);
    let gain = if peak > 1.0 { want / peak } else { 0.0 };
    for p in px.iter_mut() {
        let a = ((((*p >> 24) & 0xFF) as f32 * gain).min(255.0) / 255.0).powf(0.75);
        *p = ((a * 255.0) as u32) << 24;
    }
    // Windows puts the shadow just under the line rather than around it
    SHADOWS.with_borrow_mut(|m| {
        if m.len() > 128 { m.clear(); } // a renamed or resized desktop is a new key; the old ones are not worth keeping
        m.insert(key, px.to_vec());
    });
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    AlphaBlend(dc, r.left - pad, r.top - pad + st.round() as i32, bw, bh, mdc, 0, 0, bw, bh, bf);
    if !of.is_null() { SelectObject(mdc, of); }
    SelectObject(mdc, old);
    DeleteDC(mdc);
    DeleteObject(bmp);
    true
}

/// Two passes of a box blur over the alpha channel, horizontal then vertical each time: a gaussian as far as the eye is
/// concerned, and cheap enough to run for every name on the desktop on every paint.
fn blur_alpha(px: &mut [u32], w: usize, h: usize, rad: i32) {
    let r = rad.max(1) as isize;
    let mut a: Vec<u8> = px.iter().map(|p| (p >> 24) as u8).collect();
    let mut t = vec![0u8; a.len()];
    for _ in 0..2 {
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut n) = (0u32, 0u32);
                for d in -r..=r {
                    let xx = x as isize + d;
                    if xx >= 0 && (xx as usize) < w { sum += a[y * w + xx as usize] as u32; n += 1; }
                }
                t[y * w + x] = (sum / n.max(1)) as u8;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut n) = (0u32, 0u32);
                for d in -r..=r {
                    let yy = y as isize + d;
                    if yy >= 0 && (yy as usize) < h { sum += t[yy as usize * w + x] as u32; n += 1; }
                }
                a[y * w + x] = (sum / n.max(1)) as u8;
            }
        }
    }
    for (p, v) in px.iter_mut().zip(a.iter()) { *p = (*v as u32) << 24; }
}

/// A rounded highlight that eases in on hover and flashes in the accent colour on click; `base` is what it sits on.
unsafe fn glow(dc: HDC, key: i32, r: RECT, base: u32, to: u32, rad: i32, on: bool) {
    let (t, p) = (hv(key, on), press_t(key));
    if t > 0.01 || p > 0.0 { fill(dc, r, mix(mix(base, to, t), pal().accent, 0.45 * p), rad); }
}

unsafe fn paint_chrome(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    // everything painting needs from the window state, copied out so nothing is borrowed while drawing
    let snap = ST.with(|c| c.try_borrow().ok().map(|s| (s.tabs.iter().map(|p| label(p.as_path())).collect::<Vec<_>>(), s.active, s.hist.pos > 0, s.hist.pos + 1 < s.hist.v.len(), s.thumbs, s.edit, s.dir.clone())));
    let Some((labels, active, can_back, can_fwd, _thumbs, edit, dir)) = snap else { EndPaint(hwnd, &ps); return };
    BUSY.set(false);
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom));
    let old = SelectObject(dc, bmp);
    let bg = CreateSolidBrush(pal().bg);
    FillRect(dc, &cr, bg);
    DeleteObject(bg);
    rustshell_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let l = layout(cr.right, labels.len());
    let hot = HOT.get();
    let (f_txt, f_glyph, f_small) = (font(12, 400, ui_face()) as HFONT, font(16, 400, rustshell_common::style::icon_face()) as HFONT, font(11, 400, rustshell_common::style::icon_face()) as HFONT);
    let of = SelectObject(dc, f_txt);

    // tabs
    for (i, t) in l.tabs.iter().enumerate() {
        let on = i == active;
        let (th, ta) = (hv(TAB + i as i32, hot == TAB + i as i32 || hot == CLOSE + i as i32), hv(1000 + i as i32, on));
        let p = press_t(TAB + i as i32);
        fill(dc, *t, mix(mix(mix(pal().bg, pal().hover, th), pal().active, ta), pal().accent, 0.35 * p), sc(8));
        if ta > 0.01 { fill(dc, rc(t.left + (t.right - t.left) / 2 - sc(12), t.bottom - sc(3), t.left + (t.right - t.left) / 2 + sc(12), t.bottom), mix(pal().active, pal().accent, ta), sc(3)); }
        SelectObject(dc, f_txt);
        text(dc, &labels[i], rc(t.left + sc(14), t.top, t.right - sc(if labels.len() > 1 { 30 } else { 10 }), t.bottom), mix(pal().dim, pal().text, ta.max(th)), DT_LEFT);
        if labels.len() > 1 && (on || th > 0.05) {
            let c = l.close[i];
            glow(dc, CLOSE + i as i32, c, mix(pal().bg, pal().active, ta), pal().hover, sc(6), hot == CLOSE + i as i32);
            SelectObject(dc, f_small);
            text(dc, "\u{E711}", c, mix(pal().dim, pal().text, if hot == CLOSE + i as i32 { 1.0 } else { 0.4 }), DT_CENTER);
        }
    }
    glow(dc, PLUS, l.plus, pal().bg, pal().hover, sc(6), hot == PLUS);
    SelectObject(dc, f_small);
    text(dc, "\u{E710}", l.plus, pal().dim, DT_CENTER);

    // second band: the four navigation buttons
    SelectObject(dc, f_glyph);
    for (k, r, g, enabled) in [(BACK, l.back, "\u{E72B}", can_back), (FWD, l.fwd, "\u{E72A}", can_fwd), (UP, l.up, "\u{E74A}", true), (RELOAD, l.reload, "\u{E72C}", true)] {
        if enabled { glow(dc, k, r, pal().bg, pal().hover, sc(8), hot == k); }
        text(dc, g, r, if enabled { pal().text } else { off() }, DT_CENTER);
    }
    // the search box: a field of its own, magnifier on the left and, until something is typed, the hint Windows 11 shows
    let sf = hv(2100, hot == SEARCH);
    let editing = !edit.is_null() && GetFocus() == edit;
    let on_search = SEARCHING.with_borrow(|s| s.is_some());
    fill(dc, l.search, mix(pal().line, pal().accent, hv(2001, editing && on_search)), sc(6));
    fill(dc, rc(l.search.left + 1, l.search.top + 1, l.search.right - 1, l.search.bottom - 1), mix(pill(), pal().hover, sf), sc(5));
    SelectObject(dc, f_glyph);
    text(dc, "\u{E721}", rc(l.search.left + sc(4), l.search.top, l.search.left + sc(30), l.search.bottom), mix(pal().dim, pal().text, sf * 0.7), DT_CENTER);
    SelectObject(dc, f_txt);
    text(dc, t!("Поиск на этом компьютере", "Search This PC", ja: "PC 内を検索", pt: "Pesquisar neste computador", zh: "在此电脑中搜索"), rc(l.search.left + sc(32), l.search.top, l.search.right - sc(8), l.search.bottom), off(), DT_LEFT);

    // third band: new | clipboard | sort | view -- a glyph, the word and a chevron each, the groups split by rules
    let word = |dc: HDC, key: i32, r: RECT, glyph: &str, label: &str, on: bool| {
        // a switch that is on keeps a tinted plate, so the window's shape can be read off the button itself
        glow(dc, key, r, if on { mix(pal().bg, pal().hover, 0.55) } else { pal().bg }, pal().hover, sc(6), hot == key || on);
        SelectObject(dc, f_glyph);
        text(dc, glyph, rc(r.left + sc(2), r.top, r.left + sc(26), r.bottom), pal().text, DT_CENTER);
        SelectObject(dc, f_txt);
        // the chevron stands right after the word, not at the button's edge: the button keeps room for longer words
        let mut m: RECT = rc(0, 0, 0, 0);
        DrawTextW(dc, w(label).as_ptr(), -1, &mut m, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let lw = m.right.min(r.right - r.left - sc(32));
        text(dc, label, rc(r.left + sc(26), r.top, r.left + sc(28) + lw, r.bottom), pal().text, DT_LEFT);
        let cx = (r.left + sc(30) + lw).min(r.right - sc(16));
        SelectObject(dc, f_small);
        text(dc, "\u{E70D}", rc(cx, r.top, cx + sc(14), r.bottom), mix(pal().dim, pal().text, 0.35), DT_CENTER);
    };
    word(dc, NEWB, l.new, "\u{E710}", t!("Создать", "New", ja: "新規作成", pt: "Novo", zh: "新建"), false);
    word(dc, SORTB, l.sort, "\u{E8CB}", t!("Сортировка", "Sort", ja: "並べ替え", pt: "Classificar", zh: "排序"), false);
    word(dc, VIEWB, l.view, view_glyph(), t!("Вид", "View", ja: "表示", pt: "Exibir", zh: "查看"), false);
    if !super::pane_mode() {
        word(dc, PAIRB, l.pair, "\u{E7C4}", t!("Бок о бок", "Side by side", ja: "並べて表示", pt: "Lado a lado", zh: "并排对比"), super::pair_on());
    }
    for x in [l.new.right + sc(5), l.sort.left - sc(6)] {
        fill(dc, rc(x, sc(96), x + 1, sc(116)), mix(pal().line, pal().text, 0.18), 0);
    }
    SelectObject(dc, f_glyph);
    for (i, r) in l.cmds.iter().enumerate() {
        glow(dc, CMD + i as i32, *r, pal().bg, pal().hover, sc(8), hot == CMD + i as i32);
        text(dc, CMD_GLYPHS[i], *r, pal().text, DT_CENTER);
    }

    // address pill: accent outline while it is being edited
    let focused = !edit.is_null() && GetFocus() == edit;
    let f = hv(2000, focused);
    fill(dc, l.pill, mix(pal().line, pal().accent, f), sc(18));
    fill(dc, rc(l.pill.left + 1, l.pill.top + 1, l.pill.right - 1, l.pill.bottom - 1), pill(), sc(17));
    SelectObject(dc, f_glyph);
    let searching = SEARCHING.with_borrow(|s| s.clone());
    text(dc, if searching.is_some() { "\u{E721}" } else { "\u{E838}" }, rc(l.pill.left + sc(10), l.pill.top, l.pill.left + sc(38), l.pill.bottom), mix(pal().dim, pal().accent, f), DT_CENTER);
    // not being edited: the path as clickable parts, like Windows 11 Explorer ("C: > Users > me"); the edit box is hidden
    let mut crumbs = vec![];
    if !focused {
        let (x0, x1) = (l.pill.left + sc(40), l.pill.right - sc(12));
        let (t, b) = (l.pill.top + sc(5), l.pill.bottom - sc(5));
        if let Some(q) = &searching {
            SelectObject(dc, f_txt);
            text(dc, &format!("Results for \u{201C}{q}\u{201D}"), rc(x0 + sc(6), l.pill.top, x1, l.pill.bottom), pal().accent, DT_LEFT);
        } else {
            let parts = crumbs_of(&dir);
            let width = |s: &str| { let mut r = rc(0, 0, 0, 0); DrawTextW(dc, w(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX); r.right + sc(16) };
            let chev = sc(18);
            SelectObject(dc, f_txt);
            let ws: Vec<i32> = parts.iter().map(|p| width(&p.0)).collect();
            // too long: drop parts from the left; a "..." part then opens the last one dropped
            let mut first = 0;
            while first + 1 < parts.len() && ws[first..].iter().sum::<i32>() + chev * (parts.len() - first) as i32 + width("\u{2026}") > x1 - x0 { first += 1; }
            let mut shown: Vec<(String, PathBuf, i32)> = vec![];
            if first > 0 { shown.push(("\u{2026}".into(), parts[first - 1].1.clone(), width("\u{2026}"))); }
            shown.extend(parts[first..].iter().zip(&ws[first..]).map(|(p, &wd)| (p.0.clone(), p.1.clone(), wd)));
            let mut x = x0;
            let last = shown.len().saturating_sub(1);
            for (i, (label, path, wd)) in shown.into_iter().enumerate() {
                let r = rc(x, t, (x + wd).min(x1), b);
                glow(dc, CRUMB + i as i32, r, pill(), pal().hover, sc(8), hot == CRUMB + i as i32);
                SelectObject(dc, f_txt);
                text(dc, &label, r, if i == last { pal().text } else { mix(pal().dim, pal().text, if hot == CRUMB + i as i32 { 1.0 } else { 0.35 }) }, DT_CENTER);
                crumbs.push((r, path));
                x = r.right;
                if i < last {
                    SelectObject(dc, f_small);
                    text(dc, "\u{E76C}", rc(x, t, x + chev, b), mix(pal().dim, pill(), 0.3), DT_CENTER);
                    x += chev;
                }
            }
        }
    }
    CRUMBS.set(crumbs);

    fill(dc, rc(0, cr.bottom - 1, cr.right, cr.bottom), pal().line, 0); // hairline under the chrome
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_txt, f_glyph, f_small] { DeleteObject(f); }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() { SetTimer(hwnd, 4, 16, None); } else { KillTimer(hwnd, 4); }
    EndPaint(hwnd, &ps);
}

/// Item / selection counts and the sort order, along the bottom edge.
pub unsafe fn paint_status(h: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let strip = rc(0, cr.bottom - sc(STATUS_H), cr.right, cr.bottom);
    let bg = CreateSolidBrush(pal().bg);
    FillRect(dc, &strip, bg);
    DeleteObject(bg);
    rustshell_common::style::backdrop(dc, strip, sc(100) as f32 / 100.0);
    fill(dc, rc(0, strip.top, cr.right, strip.top + 1), pal().line, 0); // hairline above the status line
    let snap = if crate::thispc::is_showing() { Some((crate::thispc::count(), 0, 0u64)) } else { ST.with(|c| {
        c.try_borrow().ok().map(|s| {
            // selected count and the total size of the selected files
            let (mut n, mut bytes, mut i) = (0usize, 0u64, -1isize);
            loop {
                i = SendMessageW(s.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
                let Some(r) = usize::try_from(i).ok().and_then(|i| s.rows.get(i)) else { break };
                if r.hdr { continue; }
                n += 1;
                if !r.dir { bytes += r.size; }
            }
            (s.rows.iter().filter(|r| !r.hdr).count(), n, bytes)
        })
    })};
    if let Some((n, sel, bytes)) = snap {
        let selected = |s: usize| tf!("выбрано: {}", "{} selected", ja: "{} 個選択", pt: "{} selecionado(s)", zh: "已选择 {} 项", s);
        let left = match (sel, bytes) {
            (0, _) => items_text(n),
            (s, 0) => format!("{}  \u{00B7}  {}", items_text(n), selected(s)),
            (s, b) => format!("{}  \u{00B7}  {}  \u{00B7}  {}", items_text(n), selected(s), size_text(b)),
        };
        let left = crate::jobs::status_text().or_else(|| NOTE.with_borrow(|n| n.clone())).unwrap_or(left); // a copy, packing or unpacking, or a folder still being read
        let by = [
            t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称"),
            t!("Дата", "Date", ja: "日付", pt: "Data", zh: "日期"),
            t!("Тип", "Type", ja: "種類", pt: "Tipo", zh: "类型"),
            t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小"),
        ][SORT_COL.load(Relaxed).min(3)];
        let right = format!("{by} {}", if SORT_ASC.load(Relaxed) { "\u{2191}" } else { "\u{2193}" });
        let f = font(12, 400, ui_face()) as HFONT;
        let of = SelectObject(dc, f);
        SetBkMode(dc, TRANSPARENT as i32);
        text(dc, &left, rc(strip.left + sc(14), strip.top, strip.right / 2, strip.bottom), pal().dim, DT_LEFT);
        text(dc, &right, rc(strip.right / 2, strip.top, strip.right - sc(14), strip.bottom), pal().dim, DT_RIGHT);
        SelectObject(dc, of);
        DeleteObject(f);
    }
    EndPaint(h, &ps);
}

pub unsafe fn status_dirty(h: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let strip = rc(0, cr.bottom - sc(STATUS_H), cr.right, cr.bottom);
    InvalidateRect(h, &strip, 0);
}

// ---------- chrome window ----------

pub unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    let layout_now = || {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(h, &mut r);
        layout(r.right, ST.with(|c| c.try_borrow().map_or(1, |s| s.tabs.len())))
    };
    match m {
        WM_CREATE => { CHROMEWND.set(h as isize); }
        WM_PAINT => { crate::mark("chrome paint begin"); let r = paint_chrome(h); crate::mark("chrome paint end"); r },
        WM_ERASEBKGND => return 1,
        WM_SIZE => { place_edit(h); InvalidateRect(h, ptr::null(), 0); } // the pill and the tabs re-flow: repaint it all
        WM_TIMER if wp == 4 => { InvalidateRect(h, ptr::null(), 0); }
        WM_TIMER if wp == TIP_TIMER => {
            KillTimer(h, TIP_TIMER);
            let k = TIPKEY.get();
            if k != NONE { tip_show(h, k); } // the pointer rested on one button: name it
        }
        WM_MOUSEMOVE => {
            let k = match hit(&layout_now(), x, y) { NONE => crumb_at(x, y).map_or(NONE, |i| CRUMB + i as i32), k => k };
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if HOT.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
            // a toolbar icon: ask for its tip once the pointer has rested on it, as Explorer does
            if TIPKEY.replace(k) != k {
                tip_hide(h);
                KillTimer(h, TIP_TIMER);
                if tip_text(k).is_some() { SetTimer(h, TIP_TIMER, 450, None); }
            }
        }
        WM_MOUSELEAVE => {
            HOT.set(NONE);
            InvalidateRect(h, ptr::null(), 0);
            TIPKEY.set(NONE);
            KillTimer(h, TIP_TIMER);
            tip_hide(h);
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            KillTimer(h, TIP_TIMER);
            tip_hide(h); // a click means the tip has done its job
            let l = layout_now();
            let k = hit(&l, x, y);
            if k == NONE {
                if let Some(i) = crumb_at(x, y) {
                    PRESS.set((CRUMB + i as i32, now()));
                    PostMessageW(GetParent(h), WM_UI, 21, i as isize); // a path part: go there
                } else if inside(&l.pill, x, y) {
                    // the rest of the pill: type a path
                    let edit = ST.with(|c| c.try_borrow().map_or(ptr::null_mut(), |s| s.edit));
                    SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                }
                InvalidateRect(h, ptr::null(), 0);
                return 0;
            }
            PRESS.set((k, now()));
            InvalidateRect(h, ptr::null(), 0);
            let (act, idx) = match k {
                k if (CMD..CMD + 5).contains(&k) => (k as usize - CMD as usize + 10, 0), BACK => (4, 0), FWD => (5, 0), UP => (6, 0), RELOAD => (7, 0), SEARCH => (9, 0), NEWB => (15, 0), SORTB => (16, 0), VIEWB => (18, 0), PAIRB => (19, 0), PLUS => (3, 0),
                k if k >= CLOSE => (2, (k - CLOSE) as isize),
                k => (if m == WM_MBUTTONDOWN { 2 } else { 1 }, (k - TAB) as isize), // middle click on a tab closes it
            };
            PostMessageW(GetParent(h), WM_UI, act, idx);
        }
        WM_COMMAND if (wp >> 16) == 0x0100 || (wp >> 16) == 0x0200 => {
            // edit got / lost focus: shown only while typing (the path parts otherwise), outline colour
            ShowWindow(lp as HWND, if (wp >> 16) == 0x0100 { SW_SHOW } else { SW_HIDE });
            InvalidateRect(h, ptr::null(), 0);
        }
        WM_CTLCOLOREDIT => {
            // the address box: white text on the pill's colour
            let dc = wp as HDC;
            SetTextColor(dc, pal().text);
            SetBkColor(dc, pill());
            if BRUSH.get() == 0 { BRUSH.set(CreateSolidBrush(pill()) as isize); }
            return BRUSH.get();
        }
        WM_RBUTTONUP => {
            // right click on a pinned folder: unpin it
            if let Some(p) = nav_hit(y).and_then(nav_path).filter(|p| pins().contains(p)) {
                let menu = CreatePopupMenu();
                AppendMenuW(menu, MF_STRING, 1, w(t!("Открепить от быстрого доступа", "Unpin from Quick access", ja: "クイック アクセスからピン留めを解除", pt: "Desafixar do Acesso rápido", zh: "从快速访问取消固定")).as_ptr());
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
                DestroyMenu(menu);
                if id == 1 { toggle_pin(&p); }
            }
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    0
}


// ---------- navigation pane (left): quick access folders and the drives, like Explorer's ----------

pub const NAV_W: i32 = 232;
const NAV_ROW: i32 = 26; // one folder in the tree: Explorer's own rows are 22, these stay readable at 125 % and 150 %
const NAV_HEAD: i32 = 27;

// One row of the pane. `cap` = (free, total) bytes of a drive, `qa` = in Quick access (can be pinned / unpinned),
// `depth` = the tree level it is drawn at, `kid` = it holds sub-folders (it gets Explorer's arrow), `open` = its children
// are the rows right below it (a closed node's children are not in the list at all), `sep` = a hairline, not a row (it
// keeps the pinned folders of Quick access apart from the ones opened last).
struct NavItem { title: String, path: PathBuf, glyph: &'static str, cap: Option<(u64, u64)>, icon: i32, qa: bool, depth: i32, kid: bool, open: bool, sep: bool }

const NAV_DRIVE: i32 = 52; // a drive row also shows how full it is
const NAV_STEP: i32 = 14;  // the indent of one tree level
const NAV_DEEP: i32 = 5;   // levels deeper than this are drawn at the same x, so the titles keep a usable width
const NAV_ARROW: i32 = 18; // the width of the expand / collapse arrow in front of a row

/// The x a row of tree level `depth` starts at, in client pixels.
fn nav_ind(depth: i32) -> i32 { sc(depth.clamp(0, NAV_DEEP) * NAV_STEP) }

/// The row's own key in the open set: a folder's path in lower case, "qa" for the Quick access root.
fn nav_key(it: &NavItem) -> String {
    if it.path.as_os_str().is_empty() { "qa".to_string() } else { it.path.to_string_lossy().to_lowercase() }
}

thread_local! {
    static OPENED: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) }; // the tree nodes left open
    static PINSET: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };       // the pinned folders, as they were read for this pane
}

/// %APPDATA%\RustShell\rust-explorer-navopen.txt: one key per line. A file that was never written opens the two roots, the
/// way Explorer starts.
fn opened_file() -> Option<PathBuf> { env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RustShell").join("rust-explorer-navopen.txt")) }

fn opened() -> HashSet<String> {
    if let Some(o) = OPENED.with_borrow(|o| o.clone()) { return o; }
    let set: HashSet<String> = match opened_file().and_then(|f| fs::read_to_string(f).ok()) {
        Some(s) => s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(),
        None => ["qa".to_string(), THIS_PC.to_lowercase()].into_iter().collect(),
    };
    OPENED.set(Some(set.clone()));
    set
}

fn save_opened(op: &HashSet<String>) {
    OPENED.set(Some(op.clone()));
    let Some(f) = opened_file() else { return };
    if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
    let mut v: Vec<&String> = op.iter().collect();
    v.sort();
    let _ = fs::write(f, v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
}

/// True when the folder holds at least one sub-folder: the row then gets an arrow. The scan stops at the first hit (and
/// at 512 entries), so a huge folder costs no more than a small one.
fn has_sub(p: &Path) -> bool {
    let Ok(rd) = fs::read_dir(p) else { return false };
    for e in rd.flatten().take(512) {
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { return true; }
    }
    false
}

/// The one generic folder icon (asked once, no disk access): every row of the tree's deeper levels uses it, so expanding a
/// folder of three hundred sub-folders costs one icon lookup instead of three hundred.
unsafe fn folder_icon() -> i32 {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES};
    thread_local! { static I: Cell<i32> = const { Cell::new(-2) }; }
    let mut i = I.get();
    if i == -2 {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(w("folder").as_ptr(), FILE_ATTRIBUTE_DIRECTORY, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
        i = if ok != 0 { fi.iIcon } else { -1 };
        I.set(i);
    }
    i
}

/// The shell's own This PC icon (a monitor, the way Explorer draws the tree's root).
unsafe fn pc_icon() -> i32 {
    use windows_sys::Win32::UI::Shell::{SHGetStockIconInfo, SHSTOCKICONINFO, SHGSI_SYSICONINDEX, SIID_DESKTOPPC};
    thread_local! { static I: Cell<i32> = const { Cell::new(-2) }; }
    let mut i = I.get();
    if i == -2 {
        let mut si: SHSTOCKICONINFO = std::mem::zeroed();
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        i = if SHGetStockIconInfo(SIID_DESKTOPPC, SHGSI_SYSICONINDEX, &mut si) == 0 { si.iSysImageIndex } else { -1 };
        I.set(i);
    }
    i
}

/// The shell's own Network icon (two monitors and a wire, the way Explorer draws the tree's Network node).
unsafe fn net_icon() -> i32 {
    use windows_sys::Win32::UI::Shell::{SHGetStockIconInfo, SHSTOCKICONINFO, SHGSI_SYSICONINDEX, SIID_MYNETWORK};
    thread_local! { static I: Cell<i32> = const { Cell::new(-2) }; }
    let mut i = I.get();
    if i == -2 {
        let mut si: SHSTOCKICONINFO = std::mem::zeroed();
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        i = if SHGetStockIconInfo(SIID_MYNETWORK, SHGSI_SYSICONINDEX, &mut si) == 0 { si.iSysImageIndex } else { -1 };
        I.set(i);
    }
    i
}

/// The shell's own Control Panel icon, by its address: SHGetFileInfoW takes a path string, not a "::{...}" one, so the
/// address is parsed into a PIDL first and the icon asked for that. The index is in the same system image list as every
/// other row's. -1 = no icon (the row keeps its glyph).
unsafe fn cp_icon() -> i32 {
    thread_local! { static I: Cell<i32> = const { Cell::new(-2) }; }
    let mut i = I.get();
    if i == -2 {
        i = crate::sh::icon_of_parse(crate::CP);
        I.set(i);
    }
    i
}

/// The sub-folders of `p`, as rows one level deeper (sorted by name, files left out, at most 300 of them).
fn kids_of(p: &Path, depth: i32) -> Vec<NavItem> {
    let Ok(rd) = fs::read_dir(p) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()).collect();
    if v.len() > 300 { v.truncate(300); }
    v.sort_by_cached_key(|q| q.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
    let icon = unsafe { folder_icon() };
    v.into_iter().map(|q| {
        let title = q.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        NavItem { title, kid: has_sub(&q), path: q, glyph: "\u{E8B7}", cap: None, icon, qa: false, depth, open: false, sep: false }
    }).collect()
}

/// Drops the rows under a closed node: what is left is exactly what the tree shows.
fn prune(v: Vec<NavItem>) -> Vec<NavItem> {
    let mut out: Vec<NavItem> = Vec::with_capacity(v.len());
    let mut closed: Vec<i32> = Vec::new(); // the levels of the nodes left closed
    for it in v {
        while closed.last().is_some_and(|&d| it.depth <= d) { closed.pop(); }
        if !closed.is_empty() { continue; }
        if it.kid && !it.open { closed.push(it.depth); }
        out.push(it);
    }
    out
}

/// Reads the sub-folders of every node the user left open, level after level, so the tree comes back the way it was left.
fn expand_open(v: &mut Vec<NavItem>, op: &HashSet<String>) {
    let mut i = 0usize;
    while i < v.len() {
        if v[i].kid && !v[i].path.as_os_str().is_empty() && op.contains(&nav_key(&v[i])) {
            v[i].open = true;
            let has = v.get(i + 1).map_or(false, |n| n.depth == v[i].depth + 1);
            if !has {
                let mut kids = kids_of(&v[i].path, v[i].depth + 1);
                for k in kids.iter_mut() { k.open = k.kid && op.contains(&nav_key(k)); }
                v.splice(i + 1..i + 1, kids);
            }
        }
        i += 1;
    }
}

thread_local! {
    static SYSIL: Cell<isize> = const { Cell::new(0) }; // the shell's small (16 px) image list, shared by every row
    static NAVICON: RefCell<HashMap<PathBuf, i32>> = RefCell::new(HashMap::new()); // icon per pane folder: the pane is rebuilt on every navigation
}

/// The shell's own 16 px icon of a pane row — the folder's real icon (a blue Desktop, a Pictures frame, a hard disk),
/// not the grey glyph the pane used to draw. `SHGFI_USEFILEATTRIBUTES` is left out on purpose: guessing by attribute
/// would hand back one generic folder for all of them. -1 = no icon (a dead share, or a row that keeps its glyph).
unsafe fn nav_icon_index(p: &Path) -> i32 {
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX};
    if p.as_os_str().is_empty() { return -1; }
    if let Some(i) = NAVICON.with_borrow(|m| m.get(p).copied()) { return i; } // cached: SHGetFileInfo costs a few ms each
    let mut fi: SHFILEINFOW = std::mem::zeroed();
    let s = p.to_string_lossy();
    let ok = SHGetFileInfoW(w(&s).as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
    let idx = if ok != 0 { fi.iIcon } else { -1 };
    crate::icons::learn_path(idx, p, true); // every pane row is a folder: the macOS set learns the shell's folder index here
    if idx >= 0 { NAVICON.with_borrow_mut(|m| { m.insert(p.to_path_buf(), idx); }); }
    idx
}

/// The shell's small image list and the size of one picture in it (`ImageList_GetIconSize`, so a 125 % screen gets the
/// shell's own 20 px icons instead of a stretched 16 px one).
unsafe fn sys_list() -> (isize, i32, i32) {
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX};
    let mut il = SYSIL.get();
    if il == 0 {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) as isize;
        SYSIL.set(il);
    }
    let (mut iw, mut ih) = (sc(16), sc(16));
    if il != 0 { ImageList_GetIconSize(il as _, &mut iw, &mut ih); }
    (il, iw, ih)
}

fn nav_h(it: &NavItem) -> i32 {
    if it.sep { return sc(8); } // the hairline between the pinned folders and the rest
    sc(if it.path.as_os_str().is_empty() { NAV_HEAD } else if it.cap.is_some() { NAV_DRIVE } else { NAV_ROW })
}

thread_local! {
    static NAV: RefCell<Vec<NavItem>> = const { RefCell::new(Vec::new()) };
    static NAVWND: Cell<isize> = const { Cell::new(0) };
    static NAVHOT: Cell<i32> = const { Cell::new(-1) };
    static NAVW: Cell<i32> = const { Cell::new(0) };   // the width the right edge was dragged to (0 = not read yet)
    static NAVOFF: Cell<i32> = const { Cell::new(0) }; // how far the items are scrolled up, when they do not fit
}

// the narrowest and the widest the pane may be dragged to (logical pixels, scaled by the DPI)
const NAV_MIN: i32 = 168;
const NAV_MAX: i32 = 460;
const NAV_SB: i32 = 12;  // the scroll bar's width at the pane's right edge, when the items do not fit
const NAV_GRIP: i32 = 5; // the edge the pointer resizes the pane from

/// %APPDATA%\RustShell\rust-explorer-navwidth.txt: the pane's width, kept between runs like Explorer's.
fn navw_file() -> Option<PathBuf> { env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RustShell").join("rust-explorer-navwidth.txt")) }

/// The pane's width in logical pixels: the one it was dragged to, else the default.
pub fn nav_width() -> i32 {
    let kept = NAVW.get();
    if kept > 0 { return kept; }
    let w = navw_file().and_then(|f| fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(NAV_W).clamp(NAV_MIN, NAV_MAX);
    NAVW.set(w);
    w
}

/// Widens the pane to `px` client pixels (its right edge dragged) and relays the window out. Kept by `nav_keep_width`.
pub fn nav_set_width(h: HWND, px: i32) {
    let w = ((px as f32 / SCALE.get()).round() as i32).clamp(NAV_MIN, NAV_MAX);
    if NAVW.replace(w) == w { return; }
    unsafe {
        let p = GetParent(h);
        if p.is_null() { return; }
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(p, &mut cr);
        layout_children(cr.right, cr.bottom);
        InvalidateRect(p, ptr::null(), 0);
    }
}

/// Writes the pane's width down, so the next window opens with it.
pub fn nav_keep_width() {
    let Some(f) = navw_file() else { return };
    if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
    let _ = fs::write(f, nav_width().to_string());
}

/// The total height of the pane's items.
fn nav_content() -> i32 { NAV.with_borrow(|n| sc(8) + n.iter().map(nav_h).sum::<i32>() + sc(8)) }

/// How far the pane can scroll: 0 when every item fits.
fn nav_max_off(h: i32) -> i32 { (nav_content() - h).max(0) }

/// Scrolls the pane by `dy` pixels (wheel, keyboard), within its bounds.
fn nav_scroll(h: HWND, dy: i32) {
    let mut cr: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(h, &mut cr) };
    let v = (NAVOFF.get() + dy).clamp(0, nav_max_off(cr.bottom));
    if NAVOFF.replace(v) != v { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
}

/// The wheel over the pane (the wheel follows the focus, so the window relays it here).
pub fn nav_wheel(h: HWND, delta: i32) { nav_scroll(h, -(delta / 120) * sc(72)); }

/// The pane's scroll bar: (track, thumb). None while every item fits.
fn nav_sb(cr: RECT, content: i32, max: i32) -> Option<(RECT, RECT)> {
    if max <= 0 || cr.bottom <= sc(40) { return None; }
    let track = rc(cr.right - sc(NAV_SB), sc(4), cr.right - sc(NAV_SB) + sc(6), cr.bottom - sc(4));
    let span = (track.bottom - track.top).max(1);
    let th = ((span as f32 * cr.bottom as f32 / content.max(1) as f32) as i32).clamp(sc(28), span);
    let t = track.top + ((span - th) as f32 * NAVOFF.get() as f32 / max as f32) as i32;
    Some((track, rc(track.left, t, track.right, t + th)))
}

/// Folders the user pinned to Quick access: %APPDATA%\RustShell\rust-explorer-pins.txt, one path per line.
fn pins_file() -> Option<PathBuf> { env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RustShell").join("rust-explorer-pins.txt")) }

pub fn pins() -> Vec<PathBuf> {
    pins_file().and_then(|f| fs::read_to_string(f).ok()).map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect()).unwrap_or_default()
}

/// The seven folders opened last (newest first): %APPDATA%\RustShell\rust-explorer-recent.txt. A pinned folder is never
/// one of them: the seven places stay seven however many folders are pinned.
fn recent_file() -> Option<PathBuf> { env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RustShell").join("rust-explorer-recent.txt")) }

pub const RECENT_MAX: usize = 7;

pub fn recent() -> Vec<PathBuf> {
    let v: Vec<PathBuf> = recent_file().and_then(|f| fs::read_to_string(f).ok()).map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect()).unwrap_or_default();
    let pin = pins();
    let mut out: Vec<PathBuf> = Vec::new();
    for p in v { if pin.contains(&p) { continue; } if !out.contains(&p) { out.push(p); } if out.len() == RECENT_MAX { break; } }
    out
}

/// Moves `p` to the top of the recent list (at most RECENT_MAX kept); true when the list changed. A pinned folder is
/// skipped: it keeps its place above the hairline, and the seven recent places stay free for the folders opened last.
pub fn recent_push(p: &Path) -> bool {
    if p.as_os_str().is_empty() || !p.is_dir() { return false; }
    if pins().iter().any(|x| x == p) { return false; }
    let mut v = recent();
    if v.first().map_or(false, |x| x == p) { return false; }
    v.retain(|x| x != p);
    v.insert(0, p.to_path_buf());
    v.truncate(RECENT_MAX);
    if let Some(f) = recent_file() {
        if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(f, v.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"));
    }
    true
}

/// Drops `p` from the recent list (it was just pinned, so it would show twice).
fn recent_drop(p: &Path) {
    let v: Vec<PathBuf> = recent().into_iter().filter(|x| x != p).collect();
    if let Some(f) = recent_file() { let _ = fs::write(f, v.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")); }
}

/// Pins `p` (or unpins it when already pinned) and rebuilds the left pane.
pub fn toggle_pin(p: &Path) {
    let mut v = pins();
    if let Some(i) = v.iter().position(|x| x == p) { v.remove(i); } else { v.push(p.to_path_buf()); recent_drop(p); } // pinned: it leaves the recent list, like Explorer
    if let Some(f) = pins_file() {
        if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(f, v.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"));
    }
    let h = NAVWND.get() as HWND;
    if !h.is_null() { nav_init(h); nav_dirty(); }
}

/// Reads the drives again: one was plugged in or removed (#186).
pub fn nav_refresh() {
    let h = NAVWND.get() as HWND;
    if h.is_null() { return; }
    nav_init(h);
    nav_dirty();
    // The shell broadcasts a settings change once the profile and the drives have settled after login, which is minutes
    // after the window was laid out: laying the children out again here puts the pane back if that first layout, made
    // while the scaling was still the login screen's, left it 0 px wide (it did, one boot).
    let p = unsafe { GetParent(h) };
    if p.is_null() { return; }
    let mut cr: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(p, &mut cr) };
    unsafe { layout_children(cr.right, cr.bottom) };
}

pub fn nav_window() -> isize { NAVWND.get() }

/// The pane's item at height `y` and the folder it opens (for a drop onto it).
pub fn nav_at(y: i32) -> Option<(usize, PathBuf)> {
    nav_hit(y).and_then(|i| nav_path(i).filter(|p| !is_ns_row(p)).map(|p| (i, p)))
}

/// True for a row that is a shell namespace (This PC): its path is an address, not a folder to drop into.
fn is_ns_row(p: &Path) -> bool { p.to_string_lossy().starts_with("::") }

/// True when `x` (pane client pixels) is on the row's expand / collapse arrow.
fn nav_on_arrow(i: usize, x: i32) -> bool {
    NAV.with_borrow(|n| n.get(i).map_or(false, |it| it.kid && { let l = sc(8) + nav_ind(it.depth); x >= l && x < l + sc(NAV_ARROW) }))
}

/// Opens or closes the row: the pane is rebuilt with its children in or out of the list, and the choice is written down so
/// the next window opens the same way.
fn nav_toggle(h: HWND, i: usize) {
    let Some(key) = NAV.with_borrow(|n| n.get(i).map(nav_key)) else { return };
    let mut op = opened();
    if !op.remove(&key) { op.insert(key); }
    save_opened(&op);
    nav_init(h);
    unsafe { InvalidateRect(h, ptr::null(), 0) };
}

/// Lights the item a drag is over (-1: none).
pub fn nav_hot(i: i32) {
    if NAVHOT.replace(i) != i { nav_dirty(); }
}

/// Remembers the pane's window; its rows are built later (WM_NAVBUILD), so that the window can be on screen first.
pub fn nav_attach(h: HWND) { NAVWND.set(h as isize); }

pub fn nav_init(h: HWND) {
    crate::mark("nav build begin");
    NAVWND.set(h as isize);
    let home = PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default());
    let op = opened();
    let mut v: Vec<NavItem> = Vec::new();
    // the two roots of the tree, as Explorer has them: Quick access (the folders the user pinned, then the seven opened
    // last) and This PC (its seven folders, then the drives). Every row carries its level, so they nest.
    v.push(NavItem { title: t!("Быстрый доступ", "Quick access", ja: "クイック アクセス", pt: "Acesso rápido", zh: "快速访问").into(), path: PathBuf::new(), glyph: "\u{E734}", cap: None, icon: -1, qa: false, depth: 0, kid: true, open: false, sep: false });
    let home_kid = has_sub(&home);
    v.push(NavItem { title: t!("Главная", "Home", ja: "ホーム", pt: "Início", zh: "主页").into(), path: home.clone(), glyph: "\u{E80F}", cap: None, icon: -1, qa: true, depth: 1, kid: home_kid, open: false, sep: false });
    // like Explorer: the folders the user pinned first, then a hairline, then the seven folders opened last. A pinned
    // folder is no recent any more, so pinning never uses up one of those seven places.
    let pinned = pins();
    PINSET.with_borrow_mut(|v| *v = pinned.clone());
    let pin_rows: Vec<PathBuf> = pinned.iter().filter(|p| p.is_dir() && **p != home).cloned().collect();
    let rec_rows: Vec<PathBuf> = recent().into_iter().filter(|p| p.is_dir() && *p != home && !pinned.contains(p)).collect();
    for (k, p) in pin_rows.iter().chain(rec_rows.iter()).enumerate() {
        if k == pin_rows.len() && !pin_rows.is_empty() && !rec_rows.is_empty() {
            // the hairline between the pinned folders and the ones opened last
            v.push(NavItem { title: String::new(), path: PathBuf::new(), glyph: "", cap: None, icon: -1, qa: false, depth: 1, kid: false, open: false, sep: true });
        }
        let p = p.clone();
        let icon = unsafe { nav_icon_index(&p) };
        crate::mark(&format!("qa row {}", p.display()));
        // a pinned folder is marked at the right edge (paint_nav), so the fallback glyph stays the plain folder of any
        // other row and a pin never shows up twice
        let glyph = "\u{E8B7}";
        let title = p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        let kid = has_sub(&p);
        v.push(NavItem { title, path: p, glyph, cap: None, icon, qa: true, depth: 1, kid, open: false, sep: false });
    }
    crate::mark("quick access rows");
    // This PC: the shell namespace itself (its path is the namespace's address, so the row opens the page in the list)
    let pc = unsafe { pc_icon() };
    v.push(NavItem { title: t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑").into(), path: PathBuf::from(THIS_PC), glyph: "\u{E7F4}", cap: None, icon: pc, qa: false, depth: 0, kid: true, open: false, sep: false });
    // then the folders Explorer lists under This PC, above the drives: 3D objects, videos, pictures, documents, downloads, music, desktop
    unsafe {
        use windows::core::GUID;
        use windows::Win32::UI::Shell::{FOLDERID_Objects3D, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
        let known: [(GUID, &str); 7] = [
            (FOLDERID_Objects3D, t!("3D-объекты", "3D Objects", ja: "3D オブジェクト", pt: "Objetos 3D", zh: "3D 对象")),
            (FOLDERID_Videos, t!("Видео", "Videos", ja: "ビデオ", pt: "Vídeos", zh: "视频")),
            (FOLDERID_Pictures, t!("Изображения", "Pictures", ja: "ピクチャ", pt: "Imagens", zh: "图片")),
            (FOLDERID_Documents, t!("Документы", "Documents", ja: "ドキュメント", pt: "Documentos", zh: "文档")),
            (FOLDERID_Downloads, t!("Загрузки", "Downloads", ja: "ダウンロード", pt: "Transferências", zh: "下载")),
            (FOLDERID_Music, t!("Музыка", "Music", ja: "ミュージック", pt: "Música", zh: "音乐")),
            (FOLDERID_Desktop, t!("Рабочий стол", "Desktop", ja: "デスクトップ", pt: "Ambiente de trabalho", zh: "桌面")),
        ];
        for (id, title) in known {
            let Some(p) = crate::sh::known_dir(&id) else { continue };
            let icon = nav_icon_index(&p);
            let kid = has_sub(&p);
            crate::mark(&format!("known {}", p.display()));
            v.push(NavItem { title: title.into(), path: p, glyph: "\u{E8B7}", cap: None, icon, qa: false, depth: 1, kid, open: false, sep: false });
        }
    }
    crate::mark("known folders");
    unsafe {
        use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 { continue; }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            // fixed and removable disks only: asking a dead network share for its label would stall the window
            let ty = GetDriveTypeW(w(&root).as_ptr());
            if ty == 4 {
                // a mapped network drive: listed without label and size, they would stall the window while a share is down
                let icon = nav_icon_index(Path::new(&root));
                v.push(NavItem { title: tf!("Сетевой диск ({}:)", "Network Drive ({}:)", ja: "ネットワーク ドライブ ({}:)", pt: "Unidade de rede ({}:)", zh: "网络驱动器（{}:）", letter), path: PathBuf::from(root), glyph: "\u{E8CE}", cap: None, icon, qa: false, depth: 1, kid: false, open: false, sep: false });
                continue;
            }
            if !matches!(ty, 2 | 3) { continue; }
            let mut label = [0u16; 64];
            let ok = GetVolumeInformationW(w(&root).as_ptr(), label.as_mut_ptr(), 64, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), 0);
            let name = if ok != 0 { wstr(label.as_ptr()) } else { String::new() };
            let (mut free, mut total) = (0u64, 0u64);
            let cap = (GetDiskFreeSpaceExW(w(&root).as_ptr(), &mut free, &mut total, ptr::null_mut()) != 0 && total > 0).then_some((free, total));
            let base = if name.is_empty() { t!("Локальный диск", "Local Disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘") } else { &name };
            let icon = nav_icon_index(Path::new(&root));
            let kid = has_sub(Path::new(&root));
            v.push(NavItem { title: format!("{base} ({letter}:)"), path: PathBuf::from(root), glyph: "\u{EDA2}", cap, icon, qa: false, depth: 1, kid, open: false, sep: false });
        }
    }
    // Network: Explorer keeps it in this branch too, under the drives. Its devices are found by the shell (they come and
    // go), so the window lists them; the node itself is the way in.
    let icon = unsafe { net_icon() };
    v.push(NavItem { title: t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络").into(), path: PathBuf::from(crate::NET), glyph: "\u{E968}", cap: None, icon, qa: false, depth: 1, kid: false, open: false, sep: false });
    // Control Panel: the fourth shell namespace the desktop shows, kept in this branch right under Network. Its icon is the
    // panel's own (the shell resolves the "::{...}" address); a row of it opens the page in the list, like This PC's.
    let icon = unsafe { cp_icon() };
    v.push(NavItem { title: t!("Панель управления", "Control Panel", ja: "コントロール パネル", pt: "Painel de Controle", zh: "控制面板").into(), path: PathBuf::from(crate::CP), glyph: "\u{E713}", cap: None, icon, qa: false, depth: 1, kid: false, open: false, sep: false });
    if !crate::sh::portable_devices().is_empty() {
        let icon = unsafe { nav_icon_index(Path::new(crate::sh::PORTABLE)) };
        v.push(NavItem { title: crate::sh::PORTABLE.into(), path: PathBuf::from(crate::sh::PORTABLE), glyph: "\u{E8EA}", cap: None, icon, qa: false, depth: 1, kid: false, open: false, sep: false }); // cell phone glyph
    }
    crate::mark("network + control panel");
    // the arrow of every node follows what the user left open, then the closed ones keep their children out of the list,
    // then the open ones read their sub-folders back in
    for it in v.iter_mut() { it.open = it.kid && op.contains(&nav_key(it)); }
    let mut v = prune(v);
    crate::mark("pruned");
    expand_open(&mut v, &op);
    crate::mark("open nodes expanded");
    NAV.with_borrow_mut(|n| *n = v);
}

pub fn nav_wnd() -> HWND { NAVWND.get() as HWND }

pub fn nav_path(i: usize) -> Option<PathBuf> {
    NAV.with_borrow(|n| n.get(i).map(|x| x.path.clone()).filter(|p| !p.as_os_str().is_empty()))
}

/// The pane row `i` belongs to Quick access (a recent folder or a pinned one): its menu offers pin / unpin.
pub fn nav_qa(i: usize) -> bool { NAV.with_borrow(|n| n.get(i).map_or(false, |x| x.qa)) }

/// The Quick access row's own menu, like Explorer's: open, and pin / unpin it. Everything else keeps the shell menu.
pub unsafe fn nav_menu(h: HWND, i: usize) {
    let Some(p) = nav_path(i) else { return };
    let Some(title) = NAV.with_borrow(|n| n.get(i).map(|x| x.title.clone())) else { return };
    let pinned = pins().contains(&p);
    let m = CreatePopupMenu();
    if m.is_null() { return; }
    AppendMenuW(m, MF_STRING | MF_GRAYED | MF_DISABLED, 0, w(&title).as_ptr()); // the folder's name, greyed: Explorer's menu names it the same way
    AppendMenuW(m, MF_SEPARATOR, 0, ptr::null());
    let pin = if pinned {
        t!("Открепить от быстрого доступа", "Unpin from Quick access", ja: "クイック アクセスからピン留めを外す", pt: "Desafixar do Acesso rápido", zh: "从“快速访问”取消固定")
    } else {
        t!("Закрепить в быстром доступе", "Pin to Quick access", ja: "クイック アクセスにピン留めする", pt: "Fixar no Acesso rápido", zh: "固定到快速访问")
    };
    AppendMenuW(m, MF_STRING, 2, w(pin).as_ptr());
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, ptr::null());
    DestroyMenu(m);
    match id {
        1 => super::load(h, p), // double clicking the greyed name does nothing; kept for the keyboard
        2 => toggle_pin(&p),
        _ => {}
    }
}

pub fn nav_dirty() {
    let h = NAVWND.get() as HWND;
    if !h.is_null() { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
}

thread_local! { static CHROMEWND: Cell<isize> = const { Cell::new(0) }; } // the tab / toolbar / address window

/// Repaints the toolbar: the 并排对比 switch changed state (its tint has to follow).
pub fn chrome_dirty() {
    let h = CHROMEWND.get() as HWND;
    if !h.is_null() { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
}

// ---------- the Network band ----------

/// Explorer's 网络 ribbon: the 位置 and 网络 groups, drawn above the list while it shows Network (and only then).
pub const RIBBON_H: i32 = 96;
const RB_PROPS: i32 = 300;
const RB_OPEN: i32 = 301;
const RB_RDP: i32 = 302;
const RB_ADD: i32 = 303; // 添加设备和打印机: the button half of the split
const RB_ADD_MORE: i32 = 304; // its arrow: 查看打印机 / 查看设备网页
const RB_CENTER: i32 = 305;

thread_local! {
    static RIBBON: Cell<isize> = const { Cell::new(0) };
    static RHOT: Cell<i32> = const { Cell::new(NONE) };
}

struct Rb { id: i32, glyph: &'static str, lines: [&'static str; 2], group: usize, cmd: usize }

/// The band's buttons in Explorer's order, each one the window action (WM_UI) it posts.
fn rb_items() -> [Rb; 5] {
    [
        Rb { id: RB_PROPS, glyph: "\u{E8B7}", lines: [t!("Свойства", "Properties", ja: "プロパティ", pt: "Propriedades", zh: "属性"), ""], group: 0, cmd: 30 },
        Rb { id: RB_OPEN, glyph: "\u{E8E5}", lines: [t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开"), ""], group: 0, cmd: 31 },
        Rb { id: RB_RDP, glyph: "\u{E7F4}", lines: [t!("Подключиться через «Удалённый рабочий стол»", "Connect with Remote Desktop", ja: "リモート デスクトップ接続で接続", pt: "Conectar com Área de Trabalho Remota", zh: "使用“远程桌面连接”"), t!("к компьютеру сети", "to a network computer", ja: "ネットワーク コンピューターへ", pt: "a um computador da rede", zh: "进行连接")], group: 0, cmd: 32 },
        Rb { id: RB_ADD, glyph: "\u{E7F8}", lines: [t!("Добавить устройство", "Add a device", ja: "デバイスの追加", pt: "Adicionar dispositivo", zh: "添加设备"), t!("и принтер", "and printer", ja: "とプリンター", pt: "e impressora", zh: "和打印机")], group: 1, cmd: 33 },
        Rb { id: RB_CENTER, glyph: "\u{E774}", lines: [t!("Центр управления сетями", "Network and Sharing", ja: "ネットワークと共有", pt: "Central de Rede", zh: "网络和"), t!("и общим доступом", "Center", ja: "センター", pt: "e Compartilhamento", zh: "共享中心")], group: 1, cmd: 35 },
    ]
}

struct Band { cells: Vec<(i32, RECT)>, arrow: RECT, groups: Vec<(String, RECT)> }

/// Where the band's buttons sit in `cw` pixels: measured from their own labels, as the ribbon does.
fn band(cw: i32) -> Band {
    unsafe {
        let dc = GetDC(ptr::null_mut());
        let f = font(11, 400, ui_face()) as HFONT;
        let of = SelectObject(dc, f);
        let (top, bot) = (sc(6), sc(RIBBON_H) - sc(22));
        let mut cells: Vec<(i32, RECT)> = vec![];
        let mut arrow = rc(0, 0, 0, 0);
        let mut x = sc(12);
        for it in rb_items() {
            let widest = it.lines.iter().filter(|l| !l.is_empty()).map(|l| {
                let mut r = rc(0, 0, 0, 0);
                DrawTextW(dc, w(l).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                r.right
            }).max().unwrap_or(0);
            let mut wd = (widest + sc(24)).max(sc(72));
            if it.id == RB_ADD { wd += sc(18); }
            let cell = rc(x, top, (x + wd).min(cw - sc(8)), bot);
            if it.id == RB_ADD {
                arrow = rc(cell.right - sc(18), cell.top + sc(4), cell.right, cell.bottom);
                cells.push((RB_ADD, rc(cell.left, cell.top, cell.right - sc(18), cell.bottom)));
            } else {
                cells.push((it.id, cell));
            }
            x = cell.right;
        }
        SelectObject(dc, of);
        DeleteObject(f);
        ReleaseDC(ptr::null_mut(), dc);
        // the group names under their span
        let items = rb_items();
        let names = [t!("Расположение", "Location", ja: "場所", pt: "Local", zh: "位置"), t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络")];
        let mut groups = vec![];
        for (g, name) in names.iter().enumerate() {
            let (mut l, mut r) = (i32::MAX, 0);
            for ((_, rect), it) in cells.iter().zip(items.iter()) {
                if it.group != g { continue; }
                l = l.min(rect.left);
                r = r.max(rect.right);
            }
            if l <= r { groups.push((name.to_string(), rc(l, bot, r, bot + sc(20)))); }
        }
        Band { cells, arrow, groups }
    }
}

fn ribbon_hit(cw: i32, x: i32, y: i32) -> i32 {
    let b = band(cw);
    if inside(&b.arrow, x, y) { return RB_ADD_MORE; }
    for (id, r) in &b.cells { if inside(r, x, y) { return *id; } }
    NONE
}

/// Created hidden: `load` shows it only while the list shows Network.
pub fn ribbon_init(h: HWND) { RIBBON.set(h as isize); }

/// The band follows the view: on while the folder is Network, off everywhere else.
pub unsafe fn ribbon_show(on: bool) {
    let h = RIBBON.get() as HWND;
    if h.is_null() || (IsWindowVisible(h) != 0) == on { return; }
    ShowWindow(h, if on { SW_SHOW } else { SW_HIDE });
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(GetParent(h), &mut cr);
    layout_children(cr.right, cr.bottom);
    InvalidateRect(h, ptr::null(), 0);
}

/// The selection changed: 打开 / 远程桌面 light up or go grey with it.
pub fn ribbon_dirty() {
    let h = RIBBON.get() as HWND;
    if !h.is_null() { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
}

unsafe fn paint_ribbon(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom));
    let old = SelectObject(dc, bmp);
    let bg = CreateSolidBrush(pal().bg);
    FillRect(dc, &cr, bg);
    DeleteObject(bg);
    rustshell_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let b = band(cr.right);
    let hot = RHOT.get();
    let picked = !super::net_selected().is_empty(); // 打开 and 远程桌面 need a device; 属性 / 网络 never do
    let (f_txt, f_icon) = (font(11, 400, ui_face()) as HFONT, font(24, 400, rustshell_common::style::icon_face()) as HFONT);
    let of = SelectObject(dc, f_icon);
    for it in rb_items() {
        let Some((_, r)) = b.cells.iter().find(|(id, _)| *id == it.id) else { continue };
        let on = picked || (it.id != RB_OPEN && it.id != RB_RDP);
        glow(dc, it.id, rc(r.left + sc(2), r.top, r.right - sc(2), r.bottom), pal().bg, pal().hover, sc(6), hot == it.id && on);
        let col = if on { pal().text } else { off() };
        SelectObject(dc, f_icon);
        text(dc, it.glyph, rc(r.left, r.top + sc(4), r.right, r.top + sc(38)), col, DT_CENTER);
        SelectObject(dc, f_txt);
        let mut y = r.top + sc(38);
        let lines: Vec<&&str> = it.lines.iter().filter(|l| !l.is_empty()).collect();
        if lines.len() == 1 { y += sc(7); } // one name sits in the middle of the two-line slot, as the ribbon centres it
        for line in lines {
            text(dc, line, rc(r.left + sc(2), y, r.right - sc(2), y + sc(14)), col, DT_CENTER);
            y += sc(14);
        }
    }
    // the split's arrow, with the hairline that makes it a second button
    if b.arrow.right > b.arrow.left {
        glow(dc, RB_ADD_MORE, b.arrow, pal().bg, pal().hover, sc(6), hot == RB_ADD_MORE);
        fill(dc, rc(b.arrow.left, b.arrow.top + sc(8), b.arrow.left + 1, b.arrow.bottom - sc(8)), pal().line, 0);
        let fa = font(12, 400, rustshell_common::style::icon_face()) as HFONT;
        let ofa = SelectObject(dc, fa);
        text(dc, "\u{E70D}", b.arrow, pal().text, DT_CENTER);
        SelectObject(dc, ofa);
        DeleteObject(fa);
    }
    // group names, and a hairline between the groups
    SelectObject(dc, f_txt);
    for (i, (name, r)) in b.groups.iter().enumerate() {
        if i > 0 {
            let x = r.left - sc(8);
            fill(dc, rc(x, sc(10), x + 1, cr.bottom - sc(26)), pal().line, 0);
        }
        text(dc, name, *r, mix(pal().dim, pal().bg, 0.12), DT_CENTER);
    }
    fill(dc, rc(0, cr.bottom - 1, cr.right, cr.bottom), pal().line, 0); // the band ends here: the devices start below it
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_txt, f_icon] { DeleteObject(f); }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() { SetTimer(hwnd, 4, 16, None); } else { KillTimer(hwnd, 4); }
    EndPaint(hwnd, &ps);
}

pub unsafe extern "system" fn ribbon_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    let cw = || { let mut r: RECT = std::mem::zeroed(); GetClientRect(h, &mut r); r.right };
    match m {
        WM_PAINT => paint_ribbon(h),
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let k = ribbon_hit(cw(), x, y);
            if RHOT.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
        }
        WM_MOUSELEAVE => {
            RHOT.set(NONE);
            InvalidateRect(h, ptr::null(), 0);
        }
        WM_LBUTTONDOWN => {
            let k = ribbon_hit(cw(), x, y);
            if k != NONE {
                PRESS.set((k, now()));
                InvalidateRect(h, ptr::null(), 0);
            }
        }
        WM_LBUTTONUP => {
            let k = ribbon_hit(cw(), x, y);
            if k != NONE && PRESS.get().0 == k {
                let cmd = rb_items().iter().find(|i| i.id == k).map_or(34, |i| i.cmd); // the arrow: the two sub-entries
                PostMessageW(GetParent(h), WM_UI, cmd, 0);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

/// Trace of the pane's geometry (%TEMP%\rx-nav.log): one boot laid the window out before the shell had settled the
/// monitor's scaling, and the pane stayed 0 px wide until the window was resized by hand. A line per layout that
/// closed the pane, plus the width it was given back, keeps such a run readable afterwards.
pub fn nav_log(s: String) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-nav.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Chrome on top, the pane on the left (hidden when the window is narrow), the list takes the rest.
pub unsafe fn layout_children(cw: i32, ch: i32) {
    let (chrome, list) = ST.with(|c| c.try_borrow().map_or((ptr::null_mut(), ptr::null_mut()), |s| (s.tab, s.list)));
    let nav = NAVWND.get() as HWND;
    let rib = RIBBON.get() as HWND;
    let (top, status) = (sc(CHROME_H), sc(STATUS_H));
    // the paired window of the side-by-side view is the file area only: no tree at all, so the list starts at x 0
    let nw = if super::pane_mode() { 0 } else if cw > sc(760) { sc(nav_width()) } else { 0 };
    if nw == 0 && cw > 0 { nav_log(format!("layout: pane closed, cw={cw} ch={ch} scale={} nav_w={}", SCALE.get(), nav_width())); }
    let h = (ch - top - status).max(0);
    // the Network band takes its height from the list while it stands
    let rh = if !rib.is_null() && IsWindowVisible(rib) != 0 { sc(RIBBON_H) } else { 0 };
    MoveWindow(chrome, 0, 0, cw, top, 1);
    MoveWindow(nav, 0, top, nw, h, 1);
    if !rib.is_null() { MoveWindow(rib, nw, top, cw - nw, rh, 1); }
    MoveWindow(list, nw, top + rh, cw - nw, (h - rh).max(0), 1);
    fit_columns(list);
    crate::thispc::fit(list); // the This PC page, when it stands in for the list, takes its rectangle
}

/// Item under y (None over the gaps below the last one).
fn nav_hit(y: i32) -> Option<usize> {
    let y = y + NAVOFF.get(); // the items may be scrolled up
    let mut top = sc(8);
    NAV.with_borrow(|n| {
        for (i, it) in n.iter().enumerate() {
            let hgt = nav_h(it);
            if y >= top && y < top + hgt { return (!it.sep).then_some(i); }
            top += hgt;
        }
        None
    })
}

unsafe fn paint_nav(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    BUSY.set(false);
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right.max(1), cr.bottom.max(1)));
    let old = SelectObject(dc, bmp);
    let bg = CreateSolidBrush(pal().bg);
    FillRect(dc, &cr, bg);
    DeleteObject(bg);
    rustshell_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let (f_txt, f_head, f_glyph, f_small, f_chev) = (font(12, 400, ui_face()) as HFONT, font(12, 600, ui_face()) as HFONT, font(16, 400, rustshell_common::style::icon_face()) as HFONT, font(11, 400, ui_face()) as HFONT, font(11, 400, rustshell_common::style::icon_face()) as HFONT);
    let (il, iw, ih) = sys_list();
    let of = SelectObject(dc, f_txt);
    // where we are = the deepest item that contains the current folder
    let cur = ST.with(|c| c.try_borrow().ok().map(|s| s.dir.to_string_lossy().to_lowercase())).unwrap_or_default();
    let hot = NAVHOT.get();
    // the items may be taller than the pane: they scroll, and a thin bar at the right edge says where we are
    let max = nav_max_off(cr.bottom);
    let off = NAVOFF.get().clamp(0, max);
    if off != NAVOFF.get() { NAVOFF.set(off); }
    let sb = nav_sb(cr, nav_content(), max);
    let right = if sb.is_some() { cr.right - sc(NAV_SB) - sc(4) } else { cr.right - sc(8) };
    NAV.with_borrow(|n| {
        let here = n.iter().enumerate().filter(|(_, it)| !it.path.as_os_str().is_empty() && cur.starts_with(&it.path.to_string_lossy().to_lowercase())).max_by_key(|(_, it)| it.path.as_os_str().len()).map(|(i, _)| i);
        let mut y = sc(8) - off;
        for (i, it) in n.iter().enumerate() {
            let hgt = nav_h(it);
            if y + hgt <= 0 || y >= cr.bottom { y += hgt; continue; } // scrolled out of sight
            let ind = nav_ind(it.depth);
            let r = rc(sc(8), y, right, y + hgt);
            if it.sep {
                // the hairline that keeps the pinned folders of Quick access apart from the ones opened last
                fill(dc, rc(r.left + sc(6) + ind, y + hgt / 2, right, y + hgt / 2 + 1), mix(pal().bg, pal().line, 0.9), 0);
                y += hgt;
                continue;
            }
            let (th, ta) = (hv(5000 + i as i32, hot == i as i32), hv(6000 + i as i32, here == Some(i)));
            let p = press_t(5000 + i as i32);
            if th.max(ta) > 0.01 || p > 0.0 { fill(dc, r, mix(mix(mix(pal().bg, pal().hover, th), pal().active, ta), pal().accent, 0.3 * p), sc(10)); }
            if ta > 0.01 { fill(dc, rc(r.left, y + sc(10), r.left + sc(3), y + hgt - sc(10)), mix(pal().active, pal().accent, ta), sc(3)); }
            let line = rc(r.left, y, r.right, y + hgt.min(sc(NAV_ROW))); // the title line (a drive has its usage bar below it)
            // the tree: an arrow in front of every node that holds sub-folders, one step deeper per level, the way Explorer
            // nests them (pointing right while closed, down while open)
            let (ax, ix, tx) = (r.left + ind, r.left + ind + sc(NAV_ARROW), r.left + ind + sc(NAV_ARROW) + sc(26));
            if it.kid {
                SelectObject(dc, f_chev);
                text(dc, if it.open { "\u{E70D}" } else { "\u{E76C}" }, rc(ax, line.top, ax + sc(NAV_ARROW), line.bottom), mix(pal().dim, pal().text, 0.3 + ta.max(th) * 0.6), DT_CENTER);
                SelectObject(dc, f_txt);
            }
            // the row's picture: the shell's own coloured icon (Desktop's screen, Downloads' arrow, a disk), and the grey
            // glyph only where the shell has none (the roots) or cannot be asked (a share that is down)
            if it.icon >= 0 && il != 0 {
                ImageList_Draw(il as _, it.icon, dc, ix + (sc(26) - iw) / 2, line.top + (line.bottom - line.top - ih) / 2, ILD_TRANSPARENT);
            } else {
                SelectObject(dc, f_glyph);
                text(dc, it.glyph, rc(ix, line.top, ix + sc(26), line.bottom), mix(pal().dim, pal().accent, ta), DT_CENTER);
                SelectObject(dc, f_txt);
            }
            // a root ("快速访问", "此电脑") reads as a node, not as one of its folders: a bold title, no usage bar
            let root = it.depth == 0;
            // a pinned folder of Quick access carries its pin at the right edge, so a pinned one and one opened last
            // never read alike
            let pin = it.qa && !root && PINSET.with_borrow(|v| v.iter().any(|q| *q == it.path));
            let tr = if pin { r.right - sc(28) } else { r.right - sc(8) };
            if root { SelectObject(dc, f_head); }
            text(dc, &it.title, rc(tx, line.top, tr, line.bottom), mix(pal().dim, pal().text, ta.max(th)), DT_LEFT);
            if root { SelectObject(dc, f_txt); }
            if pin {
                SelectObject(dc, f_glyph);
                text(dc, "\u{E840}", rc(r.right - sc(28), line.top, r.right - sc(8), line.bottom), mix(pal().dim, pal().accent, 0.45 + ta.max(th) * 0.4), DT_CENTER);
                SelectObject(dc, f_txt);
            }
            if let Some((free, total)) = it.cap {
                // usage bar like Windows' "This PC": accent, red once the drive is more than 90 % full
                let used = 1.0 - free as f32 / total as f32;
                let bar = rc(tx, y + sc(30), r.right - sc(14), y + sc(34));
                fill(dc, bar, mix(pal().bg, pal().text, 0.12), sc(4));
                let fw = ((bar.right - bar.left) as f32 * used) as i32;
                fill(dc, rc(bar.left, bar.top, bar.left + fw.max(sc(4)), bar.bottom), if used > 0.9 { rustshell_common::style::BAD } else { pal().accent }, sc(4));
                SelectObject(dc, f_small);
                let gb = |b: u64| b as f64 / 1_073_741_824.0;
                // "67 GB 可用，共 280 GB", the same wording This PC's own page uses under its bars
                let ft = format!("{:.1}", gb(free));
                let tt = format!("{:.0}", gb(total));
                let cap = t!("{} ГБ свободно из {} ГБ", "{} GB free of {} GB", ja: "{} GB 中 {} GB 空き", pt: "{} GB livres de {} GB", zh: "{} GB 可用，共 {} GB").replacen("{}", &ft, 1).replacen("{}", &tt, 1);
                text(dc, &cap, rc(bar.left, bar.bottom + sc(1), r.right - sc(8), y + hgt - sc(2)), pal().dim, DT_LEFT);
            }
            y += hgt;
        }
    });
    // the scroll bar of the items, when they do not fit
    if let Some((track, thumb)) = sb {
        fill(dc, track, mix(pal().bg, pal().text, 0.12), sc(3));
        fill(dc, thumb, mix(pal().dim, pal().text, 0.55), sc(3));
    }
    fill(dc, rc(cr.right - 1, 0, cr.right, cr.bottom), pal().line, 0); // hairline between the pane and the list
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_txt, f_head, f_glyph, f_small, f_chev] { DeleteObject(f); }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() { SetTimer(hwnd, 4, 16, None); } else { KillTimer(hwnd, 4); }
    EndPaint(hwnd, &ps);
}

/// Scrolls the pane to where `y` sits on its bar (a click on it, or a drag of it).
unsafe fn nav_sb_goto(h: HWND, y: i32) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let max = nav_max_off(cr.bottom);
    let Some((track, thumb)) = nav_sb(cr, nav_content(), max) else { return };
    let th = (thumb.bottom - thumb.top).max(1);
    let span = (track.bottom - track.top - th).max(1);
    let f = ((y - track.top - th / 2) as f32 / span as f32).clamp(0.0, 1.0);
    let v = (f * max as f32) as i32;
    if NAVOFF.replace(v) != v { InvalidateRect(h, ptr::null(), 0); }
}

/// Keeps the mouse until the button comes up, handing every move to `step` (the pane's edge and bar drags).
unsafe fn nav_drag(h: HWND, parent_pt: bool, mut step: impl FnMut(i32, i32)) {
    SetCapture(h);
    loop {
        let mut msg: MSG = std::mem::zeroed();
        if GetMessageW(&mut msg, ptr::null_mut(), 0, 0) <= 0 { break; }
        if matches!(msg.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            if parent_pt { ScreenToClient(GetParent(h), &mut pt); } else { ScreenToClient(h, &mut pt); }
            step(pt.x, pt.y);
            if msg.message == WM_LBUTTONUP { break; }
        } else { TranslateMessage(&msg); DispatchMessageW(&msg); }
    }
    ReleaseCapture();
}

pub unsafe extern "system" fn nav_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xFFFF) as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    match m {
        WM_PAINT => { crate::mark("nav paint begin"); let r = paint_nav(h); crate::mark("nav paint end"); r },
        WM_ERASEBKGND => return 1,
        WM_TIMER if wp == 4 => { InvalidateRect(h, ptr::null(), 0); }
        WM_MOUSEWHEEL => { // the pane scrolled under the pointer (the wheel starts at the focused window, see main)
            let d = ((wp >> 16) & 0xFFFF) as i16 as i32;
            nav_scroll(h, -(d / 120) * sc(72));
        }
        WM_SETCURSOR => { // the right edge of the pane resizes it: the pointer says so
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(h, &mut pt);
            if pt.x >= cr.right - sc(NAV_GRIP) { SetCursor(LoadCursorW(0 as _, IDC_SIZEWE)); return 1; }
            return DefWindowProcW(h, m, wp, lp);
        }
        WM_MOUSEMOVE => {
            if x >= cr.right - sc(NAV_SB) { // over the scroll bar: no row is hovered
                if NAVHOT.replace(-1) != -1 { InvalidateRect(h, ptr::null(), 0); }
                return 0;
            }
            let k = nav_hit(y).map_or(-1, |i| i as i32);
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if NAVHOT.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
        }
        WM_MOUSELEAVE => { NAVHOT.set(-1); InvalidateRect(h, ptr::null(), 0); }
        WM_RBUTTONUP => {
            // the folder's shell menu; a tree root stands for a namespace address, not for a folder to manage
            if x < cr.right - sc(NAV_SB) {
                if let Some(i) = nav_hit(y).filter(|&i| nav_path(i).is_some_and(|p| !is_ns_row(&p))) { PostMessageW(GetParent(h), WM_UI, 22, i as isize); }
            }
        }
        WM_LBUTTONDOWN => {
            if x >= cr.right - sc(NAV_GRIP) {
                // the pane's right edge: drag it, and keep the width for the next window
                nav_drag(h, true, |px, _| nav_set_width(h, px));
                nav_keep_width();
                return 0;
            }
            if x >= cr.right - sc(NAV_SB) {
                // the bar: jump to the pointer, then follow it
                nav_sb_goto(h, y);
                nav_drag(h, false, |_, py| nav_sb_goto(h, py));
                return 0;
            }
            if let Some(i) = nav_hit(y) {
                // the arrow in front of a node opens or closes it; anywhere else on the row goes to the folder
                if nav_on_arrow(i, x) { nav_toggle(h, i); return 0; }
                PRESS.set((5000 + i as i32, now()));
                InvalidateRect(h, ptr::null(), 0);
                if nav_path(i).is_some() { PostMessageW(GetParent(h), WM_UI, 20, i as isize); }
            }
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    0
}
