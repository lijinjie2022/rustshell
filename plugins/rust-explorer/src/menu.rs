//! The folder's own menu, painted in the window's palette (glyph, label, check mark, submenus) instead of the grey system one.
//! Each owner-drawn item starts with an MSAAMENUINFO, so screen readers still read its label.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::ui::{fill, font, pal, sc, text, ui_face};
use rustshell_common::style;
use std::cell::RefCell;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::{Controls::*, WindowsAndMessaging::*}};

#[repr(C)]
struct Entry {
    msaa_sig: u32, // MSAAMENUINFO: signature, length, text
    msaa_len: u32,
    msaa_text: *const u16,
    label: Vec<u16>,
    glyph: &'static str,
    checked: bool,
    off: bool, // greyed out: the command has no target right now
    sep: bool,
    sub: bool,
}

/// The corner diameter of the card a popup is cut to; the window region behind it uses the same diameter, so its own
/// staircase lands on the pixels the card's fade already drops to nothing.
const CARD: i32 = 20;

thread_local! {
    static ITEMS: RefCell<Vec<Box<Entry>>> = const { RefCell::new(Vec::new()) }; // alive while the menu is open
    static ROUNDED: std::cell::Cell<(isize, i32, i32)> = const { std::cell::Cell::new((0, 0, 0)) }; // last popup cut and hooked
    static HOOKS: RefCell<Vec<(isize, isize)>> = const { RefCell::new(Vec::new()) }; // popup windows we hooked, with the proc each had
    static SHOT: RefCell<Option<rustshell_common::style::Shot>> = const { RefCell::new(None) }; // what was behind the menu when it opened
}

/// The corners of a popup, blended into what the screen showed behind it before it opened: the region can only cut whole
/// pixels, so this pass is what turns the cut into a smooth arc. The window DC, not the client one, because the frame pixel
/// is part of the card.
unsafe fn paint_corners(h: HWND) {
    let shot = SHOT.with_borrow(|s| s.as_ref().map(|s| s as *const rustshell_common::style::Shot));
    let Some(shot) = shot else { return };
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut r) == 0 {
        return;
    }
    let wdc = GetWindowDC(h);
    if wdc.is_null() {
        return;
    }
    let rc = RECT { left: 0, top: 0, right: r.right - r.left, bottom: r.bottom - r.top };
    let rad = if style::style().square() { 0 } else { sc(CARD) };
    if rad > 0 {
        style::aa_corners(wdc, rc, rad, pal().bg, &*shot, (r.left, r.top));
    }
    ReleaseDC(h, wdc);
}

/// The popup's own proc, kept so the system still does the layout, the keyboard and the item drawing: it only drops the
/// grey 1px ring the system wraps a menu in, and adds the corner fade after each paint.
unsafe extern "system" fn popup_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = HOOKS.with_borrow(|v| v.iter().rev().find(|(w, _)| *w == h as isize).map(|(_, p)| *p));
    let Some(old) = old else { return DefWindowProcW(h, msg, wp, lp) };
    let prev: WNDPROC = std::mem::transmute::<isize, WNDPROC>(old);
    match msg {
        WM_NCPAINT => {
            // the card is one colour from edge to edge: the ring the system draws around a menu goes, the frame is filled
            // in that colour (the client area is left to the items, so a frame repaint cannot blink them)
            let wdc = GetWindowDC(h);
            if !wdc.is_null() {
                let (mut wr, mut cr, mut o): (RECT, RECT, POINT) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
                GetWindowRect(h, &mut wr);
                GetClientRect(h, &mut cr);
                ClientToScreen(h, &mut o);
                let (bx, by) = (o.x - wr.left, o.y - wr.top);
                ExcludeClipRect(wdc, bx, by, bx + cr.right, by + cr.bottom);
                let brush = CreateSolidBrush(pal().bg);
                FillRect(wdc, &RECT { left: 0, top: 0, right: wr.right - wr.left, bottom: wr.bottom - wr.top }, brush);
                DeleteObject(brush as _);
                ReleaseDC(h, wdc);
            }
            0
        }
        WM_PAINT => {
            let r = CallWindowProcW(prev, h, msg, wp, lp);
            paint_corners(h);
            r
        }
        WM_NCDESTROY => {
            HOOKS.with_borrow_mut(|v| v.retain(|(w, _)| *w != h as isize));
            CallWindowProcW(prev, h, msg, wp, lp)
        }
        _ => CallWindowProcW(prev, h, msg, wp, lp),
    }
}

/// The macOS look draws its popups as rounded cards — the topbar's flyouts give their windows the same shape — and the
/// window a system popup lives in belongs to `TrackPopupMenu`, so it is found among this thread's windows by its class and
/// cut, hooked and corner-blended once per size. A submenu is a window of the same class and is found the first time it
/// draws. Any other look keeps the square system card.
unsafe fn round_popup() {
    if !style::style().mac_like() {
        return; // the macOS shape draws round cards in both of its palettes; every other look keeps the square system one
    }
    unsafe extern "system" fn visit(h: HWND, _l: LPARAM) -> i32 {
        unsafe {
            let mut buf = [0u16; 32];
            let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 || String::from_utf16_lossy(&buf[..n as usize]) != "#32768" {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(h, &mut r) == 0 {
                return 1;
            }
            let (w, ht) = (r.right - r.left, r.bottom - r.top);
            if ROUNDED.get() == (h as isize, w, ht) {
                return 1; // this size is already round: a hover repaint asks again for every row
            }
            let m = sc(2);
            let d = if style::style().square() { 0 } else { sc(CARD) + 2 * m };
            // concentric with the arc and a hair wider, so the pixels carrying the fade are never cut away
            let rgn = if d > 0 { CreateRoundRectRgn(-m, -m, w + m + 1, ht + m + 1, d, d) } else { std::ptr::null_mut() };
            if !rgn.is_null() {
                SetWindowRgn(h, rgn, 1); // the window owns the region from here
            }
            if !HOOKS.with_borrow(|v| v.iter().any(|(w, _)| *w == h as isize)) {
                let old = SetWindowLongPtrW(h, GWLP_WNDPROC, popup_proc as isize);
                HOOKS.with_borrow_mut(|v| v.push((h as isize, old)));
            }
            ROUNDED.set((h as isize, w, ht));
            1
        }
    }
    EnumThreadWindows(windows_sys::Win32::System::Threading::GetCurrentThreadId(), Some(visit), 0);
}

unsafe fn insert(m: HMENU, id: usize, label: &str, glyph: &'static str, checked: bool, off: bool, sep: bool, sub: HMENU) {
    let label: Vec<u16> = label.encode_utf16().chain([0]).collect();
    let mut e = Box::new(Entry { msaa_sig: 0xAA0D_F00D, msaa_len: label.len() as u32 - 1, msaa_text: std::ptr::null(), label, glyph, checked, off, sep, sub: !sub.is_null() });
    e.msaa_text = e.label.as_ptr();
    let mut mi: MENUITEMINFOW = std::mem::zeroed();
    mi.cbSize = size_of::<MENUITEMINFOW>() as u32;
    mi.fMask = MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE | if sub.is_null() { 0 } else { MIIM_SUBMENU };
    mi.fType = MFT_OWNERDRAW | if sep { MFT_SEPARATOR } else { 0 };
    mi.fState = (if checked { MFS_CHECKED } else { 0 }) | (if off { MFS_DISABLED } else { 0 });
    mi.wID = id as u32;
    mi.hSubMenu = sub;
    mi.dwItemData = &*e as *const Entry as usize;
    InsertMenuItemW(m, GetMenuItemCount(m) as u32, 1, &mi);
    ITEMS.with_borrow_mut(|v| v.push(e));
}

pub unsafe fn item(m: HMENU, id: usize, glyph: &'static str, label: &str, checked: bool) {
    insert(m, id, label, glyph, checked, false, false, std::ptr::null_mut());
}

/// An item that is greyed out because the command has nothing to act on right now.
pub unsafe fn item_off(m: HMENU, id: usize, glyph: &'static str, label: &str) {
    insert(m, id, label, glyph, false, true, false, std::ptr::null_mut());
}

pub unsafe fn sep(m: HMENU) {
    insert(m, 0, "", "", false, false, true, std::ptr::null_mut());
}

pub unsafe fn submenu(m: HMENU, glyph: &'static str, label: &str, sub: HMENU) {
    insert(m, 0, label, glyph, false, false, false, sub);
}

/// Shows the menu at the pointer and returns the picked id (0: none). Destroys the menu.
pub unsafe fn track(h: HWND, m: HMENU) -> i32 {
    let bg = CreateSolidBrush(pal().bg);
    let mut info: MENUINFO = std::mem::zeroed();
    info.cbSize = size_of::<MENUINFO>() as u32;
    info.fMask = MIM_BACKGROUND | MIM_APPLYTOSUBMENUS;
    info.hbrBack = bg;
    SetMenuInfo(m, &info);
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    // what is behind the menu right now is what its corners fade into, and the menu is not up yet
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    if GetMonitorInfoW(mon, &mut mi) != 0 {
        SHOT.with_borrow_mut(|s| *s = style::Shot::take(mi.rcMonitor));
    }
    // A popup tracked for a window that is not in front comes up as a dead 100×100 ghost: the menu needs the front
    // first, and the null post afterwards lets the click that opened it go (the two rules TrackPopupMenu asks for).
    SetForegroundWindow(h);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, std::ptr::null());
    PostMessageW(h, WM_NULL, 0, 0);
    DestroyMenu(m);
    DeleteObject(bg as _);
    ITEMS.with_borrow_mut(|v| v.clear());
    SHOT.with_borrow_mut(|s| *s = None); // the popups are gone: nothing is left to blend corners for
    HOOKS.with_borrow_mut(|v| v.clear());
    id
}

/// The entry behind a menu message's item data, if it is one of ours (the shell's context menu draws its own).
fn ours<'a>(ctl: u32, data: usize) -> Option<&'a Entry> {
    if ctl != ODT_MENU {
        return None;
    }
    let p = ITEMS.with_borrow(|v| v.iter().map(|e| &**e as *const Entry).find(|&p| p as usize == data))?;
    Some(unsafe { &*p }) // boxed: stays put until `track` clears the list, after the menu is gone
}

/// The hue of an item's glyph. Explorer's menus are not grey line art but coloured icons, and next to the real
/// pictures in the list the grey ones read as disabled. Glyphs are shared between items (one eye, one grid), so the
/// colour is keyed by glyph: a folder is amber everywhere, a refresh is green everywhere. 0 = the palette's dim grey.
fn tint(glyph: &str) -> u32 {
    const BLUE: u32 = 0x00D0_6F_2F; // #2F6FD0: the shell's "command" blue, dark enough to read on a light menu
    const AMBER: u32 = 0x001E_7F_C7; // #C77F1E: folders, filed items
    const GREEN: u32 = 0x0044_8B_2E; // #2E8B44: refresh
    const SKY: u32 = 0x00A6_7F_1C; // #1C7FA6: grouping, preview
    const SLATE: u32 = 0x0060_54_4A; // #4A5460: a console window
    const VIOLET: u32 = 0x00C9_45_6A; // #6A45C9: disk usage
    const RED: u32 = 0x003A_3A_D9; // #D93A3A: removing something
    match glyph {
        "\u{E8F4}" => AMBER,                                   // new folder
        "\u{E8A5}" => BLUE,                                    // new text file
        "\u{E77F}" => BLUE,                                    // paste
        "\u{E756}" => SLATE,                                   // command prompt
        "\u{E890}" | "\u{E8A9}" => BLUE,                        // view, and the grids in it
        "\u{E8CB}" | "\u{E8D2}" | "\u{E787}" | "\u{E9D9}" | "\u{E7C3}" | "\u{E80A}" => BLUE, // sort by, arrange
        "\u{E74A}" | "\u{E74B}" => BLUE,                        // ascending, descending
        "\u{E8B7}" => AMBER,                                    // folders first
        "\u{E91B}" => SKY,                                      // preview on hover
        "\u{E7B3}" => AMBER,                                    // hidden items
        "\u{E81C}" => SKY,                                      // group by date
        "\u{E72C}" => GREEN,                                    // refresh
        "\u{EDA2}" => VIOLET,                                   // disk usage
        "\u{E946}" => BLUE,                                     // properties
        "\u{E8AC}" | "\u{E710}" => BLUE,                        // rename, add program
        "\u{E74D}" => RED,                                      // remove a group
        _ => 0,
    }
}

/// WM_MEASUREITEM / WM_DRAWITEM for our items; false: not ours.
pub unsafe fn message(h: HWND, msg: u32, lp: LPARAM) -> bool {
    round_popup(); // the card the items are laid in has to be round before the first row is painted
    if msg == WM_MEASUREITEM {
        let mi = &mut *(lp as *mut MEASUREITEMSTRUCT);
        let Some(e) = ours(mi.CtlType, mi.itemData) else { return false };
        if e.sep {
            (mi.itemWidth, mi.itemHeight) = (0, sc(7) as u32);
            return true;
        }
        let dc = GetDC(h);
        let f = font(14, 400, ui_face()) as HFONT;
        let old = SelectObject(dc, f as _);
        let mut size: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, e.label.as_ptr(), e.msaa_len as i32, &mut size);
        SelectObject(dc, old);
        DeleteObject(f as _);
        ReleaseDC(h, dc);
        (mi.itemWidth, mi.itemHeight) = ((size.cx + sc(76)) as u32, sc(29) as u32);
        return true;
    }
    let di = &*(lp as *const DRAWITEMSTRUCT);
    let Some(e) = ours(di.CtlType, di.itemData) else { return false };
    let (dc, r) = (di.hDC, di.rcItem);
    fill(dc, r, pal().bg, 0);
    if e.sep {
        let y = (r.top + r.bottom) / 2;
        fill(dc, RECT { left: r.left + sc(12), top: y, right: r.right - sc(12), bottom: y + 1 }, pal().line, 0);
        return true;
    }
    if di.itemState & ODS_SELECTED != 0 {
        // the row under the pointer wears the shell's own chip (`style::hover_chip`): a lozenge tinted with the accent inside a
        // hairline of it, the shape and the colour a selected desktop box has, so a menu row and a box read as one family
        let chip = RECT { left: r.left + sc(4), top: r.top + sc(1), right: r.right - sc(4), bottom: r.bottom - sc(1) };
        rustshell_common::style::hover_chip(dc, chip);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let (f_txt, f_glyph) = (font(14, 400, ui_face()) as HFONT, font(15, 600, rustshell_common::style::icon_face()) as HFONT);
    let old = SelectObject(dc, f_glyph as _);
    let hue = if e.off { pal().dim } else { tint(e.glyph) };
    text(dc, e.glyph, RECT { left: r.left + sc(12), right: r.left + sc(36), ..r }, if hue == 0 { pal().dim } else { hue }, DT_CENTER);
    let right = RECT { left: r.right - sc(32), right: r.right - sc(8), ..r };
    if e.checked {
        text(dc, "\u{E73E}", right, pal().accent, DT_CENTER);
    }
    if e.sub {
        text(dc, "\u{E76C}", right, pal().dim, DT_CENTER);
    }
    SelectObject(dc, f_txt as _);
    let label = String::from_utf16_lossy(&e.label[..e.msaa_len as usize]);
    text(dc, &label, RECT { left: r.left + sc(44), right: r.right - sc(30), ..r }, if e.off { pal().dim } else { pal().text }, DT_LEFT);
    SelectObject(dc, old);
    DeleteObject(f_txt as _);
    DeleteObject(f_glyph as _);
    if e.sub {
        ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom); // keeps the system from painting its own arrow over ours
    }
    true
}
