//! topbar: the app menu. A maximized window hands its title bar and its menu bar over to this bar: the window slides up
//! behind the bar by exactly its caption-and-menu height, so its client area starts right under the bar and not a pixel is
//! lost, while the bar shows the window's own buttons, its title and its menus. Only a window with a real Win32 menu takes
//! part; one that draws its own frame (a store app, an Electron shell) keeps it, and nothing changes for it.
//!
//! A maximized window cannot be moved: the system puts it back on its monitor the moment anything tries. So the window is
//! first made an ordinary window again -- its maximized style bit is cleared, which leaves its restored size alone -- and
//! only then placed. Giving it back puts the bit back and maximizes it, and everything is as it was.
use super::*;
use std::cell::Cell;
use windows::Win32::UI::Accessibility::IAccessible;

/// The window buttons at the head of the row, right of the title, in the order Windows puts them there.
pub(crate) const CLOSE: i32 = -80;
pub(crate) const MINI: i32 = -81;
pub(crate) const ZOOM: i32 = -82;

/// The button at position `k` of the row, left to right: minimize, zoom, close, the way a Windows caption has them.
fn id_at(k: i32) -> i32 {
    match k {
        0 => MINI,
        1 => ZOOM,
        _ => CLOSE,
    }
}

/// The position of a window button across the row, for a tip under it: none for anything that is not one.
pub(crate) fn pos_of(id: i32) -> Option<i32> {
    match id {
        MINI => Some(0),
        ZOOM => Some(1),
        CLOSE => Some(2),
        _ => None,
    }
}

/// A window that has handed its bar over, and what the bar shows for it.
#[derive(Clone)]
struct Held {
    win: HWND,
    off: i32,    // what sits above the client area of a taken window: its menu row, wherever the app keeps it
    menu: *mut core::ffi::c_void, // the menu the window came with, taken off while the bar answers for it and put back when it is let go
    style: i32,  // the window style it had while maximized, to give back
    max: RECT,   // the rect it had while maximized, to give back
    back: RECT,  // where it goes when the green button gives it its own bar back: the size it had before maximizing
    want: RECT,  // the rect it was placed at
    title: String,
    title_w: i32,
    items: Vec<(String, i32, i32)>, // a menu title, where it starts inside the row and the room it takes
    strip: isize,    // the window whose accessibility object answers for the app's own menu row, 0 for a Win32 menu
    path: Vec<i32>,  // child numbers that reach that row inside the object, empty when the object is the row itself
    strip_x: i32,    // where that row sat inside its window before the bar lined it up, to give it back
    strip0: i32,     // where the row's first title sits inside the row itself
    row_x: i32,      // where the row's first title sits inside the window, for a row that cannot be moved
    anchor: bool,    // the row is painted inside the app's own window and stays where the app put it
    keep: bool,      // the window keeps its own caption and its own menu row: the bar carries the title and the buttons alone
}

thread_local! {
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(Vec::new()) };
    static CUR: Cell<isize> = const { Cell::new(0) }; // the window whose bar the row shows
    static SHUN: Cell<isize> = const { Cell::new(0) }; // a window that took itself back, left alone while it stays in front
    static SHUN_ZOOM: Cell<bool> = const { Cell::new(false) }; // whether it was maximized when it was left alone
}

fn dot() -> i32 {
    sc(11)
}
fn gap() -> i32 {
    sc(8)
}
fn pad() -> i32 {
    sc(5)
}
/// The air between the last menu title and the rule that keeps it away from the window's title.
const SEP_AIR: i32 = 5;
/// The air between that rule and the window's title: the title is a name of its own, not another label of the row before it.
const TITLE_AIR: i32 = 8;

/// How much room the rule and its two sides take between the menu row and the window's title. The layout keeps the bar's own
/// buttons clear of all three (see `main::layout`), and `head_need` counts it, so a wide title gets a wider bar instead of a
/// title squeezed up against the menu row.
pub(crate) fn head_lead() -> i32 {
    sc(SEP_AIR) + sc(1).max(1) + sc(TITLE_AIR)
}

/// The window the row belongs to: the one in front, if it is one that handed its bar over.
fn cur() -> Option<Held> {
    let w = CUR.get();
    if w == 0 {
        return None;
    }
    HELD.with_borrow(|v| v.iter().find(|h| h.win as isize == w).cloned())
}

/// Whether a window is handed over right now: the row then shows its titles instead of the bar's own menus.
pub(crate) fn active() -> bool {
    cur().is_some()
}

/// Whether this window has handed its bar over: it covers the screen, though the system no longer calls it maximized.
pub(crate) fn holds(win: HWND) -> bool {
    let w = win as isize;
    HELD.with_borrow(|v| v.iter().any(|h| h.win as isize == w))
}

/// The row's width: its menus only, 0 while no window is handed over. The title and the window buttons of a handed-over
/// window stand in the middle of the bar instead, as a Mac puts them, so the layout keeps room for the menus alone.
pub(crate) fn width() -> i32 {
    cur().map_or(0, |h| h.items.last().map_or(pad() * 2, |i| i.1 + i.2 + if h.anchor { 0 } else { pad() }))
}

/// Whether the row is one the app paints inside its own window: it cannot be moved, so the bar shows it where the app has
/// it and keeps clear of it instead of pulling it over to its own titles.
pub(crate) fn anchored() -> bool {
    cur().is_some_and(|h| h.anchor)
}

/// Where an anchored row's first title stands on the bar, in bar px: the window moves (the bar lifts it by its caption), so
/// the place is read from the window every time.
pub(crate) fn row_left() -> i32 {
    let Some(h) = cur() else { return 0 };
    if !h.anchor {
        return 0;
    }
    unsafe {
        let mut wr: RECT = zeroed();
        if GetWindowRect(h.win, &mut wr) == 0 {
            return pad();
        }
        (wr.left - bar_x_w().0 + h.row_x).max(0)
    }
}

/// The bar's width in logical px, which is where the middle of it is.
unsafe fn bar_w() -> i32 {
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return 0;
    }
    let mut r: RECT = zeroed();
    GetClientRect(bar, &mut r);
    r.right
}

/// The three window buttons and the air between them, end to end.
fn dots_w() -> i32 {
    3 * dot() + 2 * gap()
}

/// How far the block a handed-over window stands in the middle of the bar reaches *left* from that middle: its three buttons
/// reach half their width past it, and the title runs from there towards the bar's own menus, behind the rule that keeps the
/// two apart. 0 while no window is handed over. The bar's layout reads this, so its own buttons keep clear of that block (see
/// `main::layout`), and the bar grows for it instead of letting anything stand on the window's buttons or its title (see
/// `main::want_w`).
pub(crate) fn head_need() -> i32 {
    cur().map_or(0, |h| dots_w() / 2 + sc(12) + sc(1) + sc(12) + head_lead() + h.title_w)
}

/// Where its three buttons start: in the middle of the bar, so nothing else on the row can ever land on them — the title
/// then stands to their left, between them and the bar's own menus.
unsafe fn dots_x(_h: &Held) -> i32 {
    ((bar_w() - dots_w()) / 2).max(pad())
}

/// The thin rule between the title and its buttons: a title standing at a window's own corners would otherwise read as one
/// more label of the buttons that follow it.
unsafe fn rule_x(h: &Held) -> i32 {
    dots_x(h) - sc(12)
}

/// Where the window's title starts: its last letter ends at the rule, so a long title grows away from the buttons, towards
/// the bar's own menus, instead of pushing the buttons off the middle.
unsafe fn title_x(h: &Held) -> i32 {
    (rule_x(h) - sc(12) - h.title_w).max(pad())
}

/// The middle of the button at position `k` (0 = minimize, 1 = zoom, 2 = close) across the bar, for a tip under it.
pub(crate) fn dot_cx(k: i32) -> i32 {
    cur().map_or(0, |h| unsafe { dots_x(&h) } + dot() / 2 + k * (dot() + gap()))
}

/// The id under `x` across the bar: the window's three buttons, wherever the title puts them. The space between two
/// buttons is split between them, so a button answers over its own disc rather than over the gap on its right.
pub(crate) fn hit_buttons(x: i32) -> Option<i32> {
    let h = cur()?;
    let x0 = unsafe { dots_x(&h) };
    let half = gap() / 2;
    for k in 0..3 {
        let left = x0 + k * (dot() + gap()) - half;
        if x >= left && x < left + dot() + 2 * half {
            return Some(id_at(k as i32));
        }
    }
    None
}

/// The id under `rel` (x inside the row): `menubar::MENU0 + i` for a menu, None over the title or the buttons, which are
/// not part of the row.
pub(crate) fn hit(rel: i32) -> Option<i32> {
    let h = cur()?;
    for (i, (_, x, w)) in h.items.iter().enumerate() {
        if rel >= *x && rel < x + w {
            return Some(menubar::MENU0 + i as i32);
        }
    }
    None
}

/// Draws the row: the window's menus where the bar keeps its own, its title in the middle of the bar and its three buttons
/// right beside the title. False when nothing is handed over, and the bar draws its usual File / Edit row instead.
pub(crate) unsafe fn paint(dc: HDC, left: i32, top: i32, bot: i32, hot: i32) -> bool {
    let Some(h) = cur() else { return false };
    let (title, items, tw) = (h.title.clone(), h.items.clone(), h.title_w);
    let of = SelectObject(dc, menubar::title_font()); // the size the bar's own menu titles wear, not the roomier UI face a button takes
    let mid = (top + bot) / 2;
    // the menus, where the bar keeps its own: right after Start
    for (i, (t, ix, w)) in items.iter().enumerate() {
        let x = left + ix;
        let r = RECT { left: x, top: top + sc(2), right: x + w, bottom: bot - sc(2) };
        let on = hot == menubar::MENU0 + i as i32;
        let th = hv(menubar::MENU0 + i as i32, on);
        if th > 0.01 {
            fill(dc, r, mix(pal().bg, pal().text, 0.10 * th), sc(6));
        }
        text(dc, t, r, if on { pal().text } else { mix(pal().text, pal().dim, 0.12) }, DT_CENTER);
    }
    // the title, right up against its rule: it ends where the buttons begin, and a title too long for the room left of them
    // is cut with an ellipsis rather than run over them. The room it has begins after the rule that follows the menu row, so
    // the menus, however wide they are, never reach it and never cover it.
    let menus_end = items.last().map_or(0, |(_, ix, w)| left + ix + w);
    let mut title_floor = 0;
    if menus_end > 0 && tw > 0 {
        let sx = menus_end + sc(SEP_AIR);
        let one = sc(1).max(1);
        fill(dc, RECT { left: sx, top: mid - sc(7), right: sx + one, bottom: mid + sc(7) }, mix(pal().text, pal().bg, 0.62), 0);
        title_floor = sx + one + sc(TITLE_AIR);
    }
    if tw > 0 {
        let tx = title_x(&h).max(title_floor);
        let right = (rule_x(&h) - sc(12)).max(tx + sc(2));
        text(dc, &title, RECT { left: tx, top, right, bottom: bot }, mix(pal().text, pal().dim, 0.45), DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }
    // the rule that keeps the title apart from its buttons
    let rx = rule_x(&h);
    fill(dc, RECT { left: rx, top: mid - sc(7), right: rx + sc(1).max(1), bottom: mid + sc(7) }, mix(pal().text, pal().bg, 0.62), 0);
    // its buttons, past the rule, in the order a Windows caption has them (COLORREF: minimize, zoom, close)
    for (k, col) in [0x002EBCFEu32, 0x0040C828, 0x00575FFF].into_iter().enumerate() {
        let cx = dots_x(&h) + dot() / 2 + k as i32 * (dot() + gap());
        let c = if hot == id_at(k as i32) { mix(col, 0xFFFFFF, 0.35) } else { col };
        fill(dc, RECT { left: cx - dot() / 2, top: mid - dot() / 2, right: cx + dot() / 2, bottom: mid + dot() / 2 }, c, dot() / 2);
    }
    SelectObject(dc, of);
    true
}

/// Answers a click on the row: the window buttons act on the window, a menu title drops that menu under the bar.
pub(crate) unsafe fn activate(id: i32) {
    let Some(h) = cur() else { return };
    let win = h.win;
    match id {
        CLOSE => drop(PostMessageW(win, WM_SYSCOMMAND, SC_CLOSE as usize, 0)),
        // a minimized window has to be one the shell can bring back: its own bar is returned first, then it goes down the
        // way any other maximized window does, and the row comes back with it
        MINI => {
            let w = win as isize;
            HELD.with_borrow_mut(|v| v.retain(|x| x.win as isize != w));
            CUR.set(0);
            if h.style as u32 & WS_MAXIMIZE == 0 {
                // a window the bar laid onto the screen keeps that size as its restore rectangle, and would come back out of
                // the dock covering the screen again: its own caption comes back first, and a plausible window is written
                // down as it goes down, in one call, so it is never seen taking the screen for a frame
                give_style(&h);
                minimize_into(win, &h.back);
            } else {
                give_back(&h);
                drop(ShowWindow(win, SW_MINIMIZE));
            }
        }
        // the green button leaves the takeover and puts the window back to the size it was before it was maximized, an
        // ordinary window with its own bar; it stays that way while it is the one in front
        ZOOM => {
            let w = win as isize;
            HELD.with_borrow_mut(|v| v.retain(|x| x.win as isize != w));
            CUR.set(0);
            give_windowed(&h);
            SHUN.set(w);
            // read after the window is back: this is the state the user asked for, not a new maximize request
            SHUN_ZOOM.set(IsZoomed(win) != 0);
        }
        id => {
            let i = (id - menubar::MENU0).max(0);
            // a row the app draws itself opens its own menu: its popup is drawn where the app believes its title is
            if h.strip != 0 {
                row_menu(&h, i);
                return;
            }
            // while the bar answers for the window the menu is off the window and kept in `h`, so read it from there
            let hm = if h.menu.is_null() { GetMenu(win) } else { h.menu };
            if hm.is_null() {
                return;
            }
            let sub = GetSubMenu(hm, i);
            if sub.is_null() {
                return;
            }
            // the app's menu is drawn as the bar's own menus are drawn, and the choice goes back to the app as a command:
            // a menu of another process cannot be tracked from here, the menu belongs to the thread that made it
            let (items, cmds) = menu_of(sub, 0);
            if items.is_empty() {
                return;
            }
            let bar = BAR.load(Relaxed) as HWND;
            let x = bar_x_w().0 + bar_layout(bar).menu.0 + offset_of(i);
            fly::menu_at(x, None, items, move |k| {
                if let Some(&cmd) = cmds.get(k) {
                    if cmd != 0 {
                        drop(PostMessageW(win, WM_COMMAND, cmd as usize, 0));
                    }
                }
            });
        }
    }
}

/// A double click on an empty stretch of the bar: the window this bar answers for goes down from the screen or back up onto
/// it, the way a double click on its title bar does. A window the bar has taken has no title bar of its own left -- that is
/// the whole point of the takeover -- so the gesture lives up here. False when there is nothing to act on.
pub(crate) unsafe fn toggle_zoom() -> bool {
    if !menubar::wanted() {
        return false;
    }
    // the window whose title the bar carries right now: it is the one the user is working in, whatever else holds the focus
    // for a moment (a hidden helper window of a chat app does, for one)
    let row = HELD.with_borrow(|v| v.iter().find(|h| h.win as isize == CUR.get() && IsWindow(h.win) != 0).cloned());
    if let Some(h) = row {
        let w = h.win as isize;
        HELD.with_borrow_mut(|v| v.retain(|x| x.win as isize != w));
        CUR.set(0);
        give_windowed(&h); // the size it had before it was maximized, the way the green button puts it
        SHUN.set(w);
        SHUN_ZOOM.set(IsZoomed(h.win) != 0); // read after the window is back: this is what the user asked for
        return true;
    }
    let win = front();
    if win.is_null() || own_window(win) || IsWindowVisible(win) == 0 || IsIconic(win) != 0 {
        return false;
    }
    if IsZoomed(win) != 0 {
        drop(ShowWindow(win, SW_RESTORE));
    } else {
        drop(ShowWindow(win, SW_MAXIMIZE));
    }
    follow(); // a window that filled the screen hands its title over at once, not on the next tick
    true
}

/// Where the menu `i` starts inside the row, in logical px: the menus of the app, which the row holds alone.
fn offset_of(i: i32) -> i32 {
    cur().and_then(|h| h.items.get(i.max(0) as usize).map(|x| x.1)).unwrap_or(pad())
}

// An item's own picture stays with the app that made it: the bitmap a menu hands out for an item is a GDI object of the app's
// own process, and no process can read another one's -- `GetObjectType` answers 0 on such a handle from here and `GetObjectW`
// nothing, so its pixels cannot be copied for this bar to draw. (Windows draws those pictures itself, inside the app's
// process, which is why the app's own menu shows them.) So an item of a taken menu is drawn with its text alone; an app that
// draws its own menu row keeps that row, pictures and all.

/// A menu of the app as the bar's own rows: one item per command, its accelerator at the right end, a tick where the app
/// ticks one. A nested menu becomes a caption and its commands follow, so nothing an app offers is out of reach.
unsafe fn menu_of(sub: HMENU, depth: i32) -> (Vec<fly::MItem>, Vec<u32>) {
    let mut items = Vec::new();
    let mut cmds = Vec::new();
    for k in 0..GetMenuItemCount(sub).max(0) {
        let mut mi: MENUITEMINFOW = zeroed();
        mi.cbSize = size_of::<MENUITEMINFOW>() as u32;
        mi.fMask = MIIM_STRING | MIIM_ID | MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU;
        let mut buf = [0u16; 256];
        mi.dwTypeData = buf.as_mut_ptr();
        mi.cch = 256;
        if GetMenuItemInfoW(sub, k as u32, 1, &mut mi) == 0 {
            continue;
        }
        if mi.fType & MFT_SEPARATOR != 0 {
            items.push(fly::MItem::new("").sep());
            cmds.push(0);
            continue;
        }
        let text = String::from_utf16_lossy(&buf[..(mi.cch as usize).min(256)]);
        // an item keeps the letter its accelerator names ("撤销(U)"): Windows draws that suffix in the row, so a menu
        // that stands in for the app's own menu shows it too - only the mnemonic's & goes, since this shell draws its
        // menu text with DT_NOPREFIX and would otherwise print the ampersand. A title the bar shows on its own is
        // stripped of the suffix entirely.
        let (label, accel) = match text.split_once('\t') {
            Some((l, a)) => (l.replace('&', ""), a.trim().to_string()),
            None => (text.replace('&', ""), String::new()),
        };
        if !mi.hSubMenu.is_null() && depth < 2 {
            items.push(fly::MItem::head(plain(&label)));
            cmds.push(0);
            let (sub_items, sub_cmds) = menu_of(mi.hSubMenu, depth + 1);
            items.extend(sub_items);
            cmds.extend(sub_cmds);
            continue;
        }
        let mut it = fly::MItem::new(label);
        if !accel.is_empty() {
            it = it.hint(accel);
        }
        if mi.fState & MFS_CHECKED != 0 {
            it = it.on(true);
        }
        let off = mi.fState & (MFS_DISABLED | MFS_GRAYED) != 0;
        items.push(it);
        cmds.push(if off { 0 } else { mi.wID });
    }
    (items, cmds)
}

/// Follows the window in front: takes its bar over while it is maximized, and keeps it placed while it stays in front. The
/// bar is redrawn when this leaves it showing another row than the one it drew last.
pub(crate) unsafe fn follow() {
    let before = shape();
    follow_front();
    if shape() != before {
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
    }
    align_strip();
    // picking up after a restart is not urgent, and walking the whole desktop every frame would not be free
    static mut TICK: u32 = 0;
    TICK = TICK.wrapping_add(1);
    if TICK % 10 == 1 {
        adopt_orphans();
    }
}

thread_local! {
    static ORPHANS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn orphan_cb(w: HWND, _: isize) -> i32 {
    ORPHANS.with_borrow_mut(|v| v.push(w));
    1
}

/// Windows this bar had lifted and then lost track of -- the bar was restarted, or a second take failed -- are taken again
/// when there is only one of them, which is how the user left the bar; with several, the one in front is left to the usual
/// path and the rest are put back among ordinary windows. A window the bar lifted has its frame hanging above the screen and
/// its client area at or above the bar; one a user merely dragged past the top edge is narrower than the screen and keeps
/// itself. A rectangle left over from another screen layout is put back on this screen, where the usual path can take it
/// again, rather than left hanging with nothing on the bar to answer for it.
unsafe fn adopt_orphans() {
    ORPHANS.with_borrow_mut(|v| v.clear());
    drop(EnumWindows(Some(orphan_cb), 0));
    let all = ORPHANS.with_borrow_mut(std::mem::take);
    let mut found: Vec<(HWND, MONITORINFO)> = Vec::new();
    for w in all {
        if holds(w) || IsWindowVisible(w) == 0 || IsIconic(w) != 0 {
            continue;
        }
        let mut r: RECT = zeroed();
        let mut pt = POINT { x: 0, y: 0 };
        if GetWindowRect(w, &mut r) == 0 || ClientToScreen(w, &mut pt) == 0 {
            continue;
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            continue;
        }
        let wide = r.right - r.left >= (mi.rcWork.right - mi.rcWork.left) * 9 / 10;
        if !wide || r.top >= mi.rcMonitor.top || r.top >= pt.y || pt.y > bar_h() + sc(4) {
            continue;
        }
        found.push((w, mi));
    }
    let keep = if found.len() == 1 { found[0].0 } else { null_mut() };
    for (w, mi) in found {
        // the one where the user was working: the row comes back as it was, and nothing on screen moves
        if w == keep {
            if let Some(h) = take(w) {
                HELD.with_borrow_mut(|v| v.push(h));
                CUR.set(w as isize);
                continue;
            }
        }
        SetWindowPos(w, null_mut(), mi.rcWork.left, mi.rcWork.top, mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}

/// A window that is part of this shell or of the desktop rather than of an app taking part in the app menu.
fn shell_class(w: HWND) -> bool {
    let mut cls = [0u16; 64];
    let n = unsafe { GetClassNameW(w, cls.as_mut_ptr(), 64) }.max(0) as usize;
    matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "topbar" | "topbar_dock")
}

/// The one app whose own menu row the bar draws itself: the plain editor's menu is a small Win32 menu of text items, and the
/// bar answers it with WM_COMMAND, so it fits on the bar as the app draws it. Every other window keeps its own row under the
/// bar instead - a row rebuilt here would lose whatever the app draws with it (toolkits put pictures and their own spacing in
/// it, and a toolkit that paints the row inside its own frame loses it for good the moment the frame changes).
fn is_notepad(win: HWND) -> bool {
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(win, &mut pid) } == 0 || pid == 0 {
        return false;
    }
    rustshell_common::proc::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("notepad.exe"))
}

/// What the bar shows of an app: which window has the row, how many are held, and the title of the one in front.
fn shape() -> i64 {
    let w = CUR.get() as i64;
    let n = HELD.with_borrow(|v| v.len()) as i64;
    let t = cur().map_or(0, |h| h.title.len().min(63)) as i64;
    (w << 12) | (n << 6) | t
}

/// Whether a window has been maximized since the bar left it alone: either the system's own maximize bit went on, or it has
/// grown onto exactly the work area, which is the shape this shell leaves a window maximized through its own box in.
unsafe fn asked_again(win: HWND) -> bool {
    if (IsZoomed(win) != 0) != SHUN_ZOOM.get() {
        return true;
    }
    if IsZoomed(win) != 0 {
        return false;
    }
    let mut wr: RECT = zeroed();
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetWindowRect(win, &mut wr) != 0 && GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 && covers_work_area(win, &wr, &mi)
}

/// Whether a window covers the whole work area of its monitor, its own frame included: either laid out onto it exactly (how
/// this shell lays a window out when it is maximized through its own maximize box) or grown over it by the app itself, which
/// some windows do. Either way its caption ends up behind the bar, so either way the bar takes it.
///
/// "Covers" allows a window to fall a little short of the work area, because an app that laid itself out onto the screen it
/// found at start - the work area as it was before this bar claimed its edge, a screen remembered from a maximized session,
/// a window that reserves a strip of its own - comes up a bar's height short of it and would otherwise sit with its caption
/// and its menu row behind the bar, neither taken nor uncovered. Anything within one bar of every edge is such a window; a
/// window merely large stops well short and is left alone.
pub(crate) unsafe fn covers_work_area(win: HWND, wr: &RECT, mi: &MONITORINFO) -> bool {
    let style = GetWindowLongW(win, GWL_STYLE) as u32;
    if style & (WS_CAPTION | WS_THICKFRAME) != WS_CAPTION | WS_THICKFRAME {
        return false;
    }
    // a frame wider than this on any side is a window that merely happens to be large, not one that filled the screen
    let frame = sc(48);
    // ...nor, while its caption sits behind the bar, one that stops a bar's height short of an edge. A window inside the work
    // area that merely stops short is one the user placed there, and the slack it gets stays what it was.
    let behind = wr.top < mi.rcWork.top || wr.left < mi.rcWork.left;
    let short = if behind { sc(64) } else { sc(8) };
    wr.left <= mi.rcWork.left + short
        && wr.left >= mi.rcWork.left - frame
        && wr.top <= mi.rcWork.top + short
        && wr.top >= mi.rcWork.top - frame
        && wr.right >= mi.rcWork.right - short
        && wr.right <= mi.rcWork.right + frame
        && wr.bottom >= mi.rcWork.bottom - short
        && wr.bottom <= mi.rcWork.bottom + frame
}

struct Here {
    mon: isize,
    hit: HWND,
}

/// Stops at the first ordinary window of this screen in the stack, which is the one this screen's bar is for.
unsafe extern "system" fn here_cb(w: HWND, p: isize) -> i32 {
    let s = &mut *(p as *mut Here);
    if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || shell_class(w) {
        return 1;
    }
    let style = GetWindowLongW(w, GWL_STYLE) as u32;
    let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
    // a window this bar took has no caption of its own any more, and is still the very window this screen is showing
    if (style & WS_CAPTION != WS_CAPTION && !holds(w)) || ex & WS_EX_TOOLWINDOW != 0 && ex & WS_EX_APPWINDOW == 0 {
        return 1;
    }
    if MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) as isize != s.mon {
        return 1;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(w, &mut r) == 0 || r.right - r.left < sc(200) || r.bottom - r.top < sc(120) {
        return 1;
    }
    s.hit = w;
    0
}

/// The window this bar answers for: the one in front, unless that one stands on another screen -- a chat window on a second
/// monitor, say -- and then the one in front of this screen, so a window filling this desk never leaves the bar blank and the
/// dock standing while the user works here.
pub(crate) unsafe fn front() -> HWND {
    let fg = GetForegroundWindow();
    let bar = BAR.load(Relaxed) as HWND;
    let mon = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
    if fg.is_null() || fg == bar || mon.is_null() || MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == mon {
        return fg;
    }
    let mut s = Here { mon: mon as isize, hit: null_mut() };
    drop(EnumWindows(Some(here_cb), &mut s as *mut _ as isize));
    if s.hit.is_null() {
        fg
    } else {
        s.hit
    }
}

unsafe fn follow_front() {
    if !menubar::wanted() {
        give_all_back();
        return;
    }
    // a maximized window may keep the screen whole, with its own caption where Windows put it: then nothing is taken over at
    // all, and the bar steps aside for it while it is in front (see `Style::max_hide`)
    if i18n::style::max_hide_now() {
        give_all_back();
        return;
    }
    // a window that moved itself -- it was restored, dragged or laid out anew -- takes its bar back and is left alone
    let mut lost = Vec::new();
    let mut moved = Vec::new();
    let mut again = Vec::new();
    HELD.with_borrow_mut(|v| {
        v.retain(|h| {
            if IsWindow(h.win) == 0 {
                return false;
            }
            if !ours(h.win) {
                // carried to another screen: this bar answers for its own screen only, and what it holds there it must let go
                // of -- take it over again on every tick and an app that lays itself out on each move (an IDE) never settles
                moved.push(h.clone());
                return false;
            }
            if IsZoomed(h.win) != 0 {
                again.push(h.clone()); // maximized again: the one in front is taken anew below
                return true;
            }
            // a window the app put down itself is left alone until it comes back: laying out a minimized window only
            // spoils the rectangle it would be restored to
            if IsIconic(h.win) != 0 {
                return true;
            }
            let mut r: RECT = zeroed();
            GetWindowRect(h.win, &mut r);
            if r.left == h.want.left && r.top == h.want.top && r.right - r.left == h.want.right - h.want.left && r.bottom - r.top == h.want.bottom - h.want.top {
                return true;
            }
            lost.push(h.clone());
            false
        })
    });

    for h in moved {
        give_back_here(&h);
        if CUR.get() == h.win as isize {
            CUR.set(0);
        }
    }
    for h in lost {
        give_back(&h);
        let w = h.win as isize;
        SHUN.set(w);
        SHUN_ZOOM.set(h.style as u32 & WS_MAXIMIZE != 0);
        if CUR.get() == w {
            CUR.set(0);
        }
    }
    let fg = front();
    if fg.is_null() {
        CUR.set(0);
        return;
    }
    if own_window(fg) {
        return; // one of the bar's own menus or tips holds the focus for a moment: the row stays as it is
    }
    // A window the bar holds that was maximized again while another window stood in front would stay maximized over the bar
    // with no caption of its own - the bar is see-through, so nothing would be hiding that title bar but the bar would be
    // under the window's own frame. It is put back under the bar where the bar keeps it; only the window in front is taken
    // over anew, which is what the other branch below does.
    for h in again {
        if h.win == fg || IsWindow(h.win) == 0 {
            continue;
        }
        if IsZoomed(h.win) != 0 {
            SetWindowLongW(h.win, GWL_STYLE, h.style & !(WS_MAXIMIZE as i32) & !(WS_CAPTION as i32));
            SetWindowPos(h.win, null_mut(), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
        }
        place(h.win, &h.want);
    }
    let fw = fg as isize;
    if SHUN.get() != 0 && SHUN.get() != fw {
        SHUN.set(0); // the window that asked to be left alone is no longer the one in front
    }
    if SHUN.get() == fw && asked_again(fg) {
        SHUN.set(0); // it asked to be maximized again since: what comes now is a new request, not the one declined
    }
    if holds(fg) {
        // the app may have laid itself out again: put it back, and take it anew if it maximized itself
        let again = HELD.with_borrow(|v| v.iter().find(|h| h.win as isize == fw).cloned());
        if let Some(h) = again {
            if IsZoomed(fg) != 0 {

                HELD.with_borrow_mut(|v| v.retain(|x| x.win as isize != fw));
                // a window that maximized itself is taken from the top; if that does not work out its own bar comes back,
                // since nothing else would ever put it down again
                match take(fg) {
                    Some(n) => HELD.with_borrow_mut(|v| v.push(n)),
                    None => give_back(&h),
                }
            } else {
                // the app may have put its caption back while laying itself out (some do on every frame change): off again
                // before the window is put in place, otherwise it shows through the bar as a second title bar. A window that
                // keeps its own frame keeps its caption too: it is the one thing its own menu row holds on to.
                if !h.keep && GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION != 0 {
                    SetWindowLongW(fg, GWL_STYLE, h.style & !(WS_MAXIMIZE as i32) & !(WS_CAPTION as i32));
                    SetWindowPos(fg, null_mut(), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
                }
                // ...and the same for a menu this bar holds: put back on the window while it laid itself out, it would show
                // through the bar as a second row of titles under the ones the bar draws
                if !h.menu.is_null() && !GetMenu(fg).is_null() {
                    SetMenu(fg, null_mut());
                }
                place(fg, &h.want);
            }
        }
        CUR.set(fw);
        return;
    }
    CUR.set(0);
    if fw == SHUN.get() || fg == BAR.load(Relaxed) as HWND {
        return;
    }
    if let Some(h) = take(fg) {
        HELD.with_borrow_mut(|v| v.push(h));
        CUR.set(fw);
    }
}

/// Whether the window in front has just been maximized and has not handed its bar over yet: the bar then looks again at
/// once instead of waiting for its next tick, so the app is not left sitting there with two title bars for a moment.
pub(crate) unsafe fn waiting() -> bool {
    if !menubar::wanted() || i18n::style::max_hide_now() {
        return false; // a maximized window keeps its own caption (see `Style::max_hide`): there is nothing to take over
    }
    let fg = GetForegroundWindow();
    if fg.is_null() || fg == BAR.load(Relaxed) as HWND || own_window(fg) || holds(fg) || !ours(fg) {
        return false; // a window on another screen: this bar has nothing to take from it
    }
    grown(fg)
}

/// Whether this bar answers for `win` at all: the window stands on the bar's own screen. A window maximized on another
/// screen keeps the caption it has there, so nothing is going to be taken over for it.
unsafe fn ours(win: HWND) -> bool {
    let bar = BAR.load(Relaxed) as HWND;
    if win.is_null() || bar.is_null() {
        return false;
    }
    MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST)
}

/// Whether this very window has just been maximized: the cheapest possible answer for a window event, which carries one
/// window at a time and must not read the whole row for it.
pub(crate) unsafe fn growing(win: HWND) -> bool {
    // `ours` first: the caller locks the window on a true answer, and a window on another screen is never taken over. Locking
    // it stops it drawing until the lock is lifted, and an app that lays itself out again on every move (an IDE with a dozen
    // forms, say) then spends the whole relayout with its painting suppressed: it flickers and stops answering the eye.
    if win.is_null() || !menubar::wanted() || i18n::style::max_hide_now() || GetForegroundWindow() != win || holds(win) || !ours(win) {
        return false;
    }
    grown(win)
}

unsafe fn grown(win: HWND) -> bool {
    if IsZoomed(win) != 0 {
        return true;
    }
    let mut wr: RECT = zeroed();
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetWindowRect(win, &mut wr) != 0 && GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 && covers_work_area(win, &wr, &mi)
}

/// Whether a window belongs to this very process: the bar's own popups must not count as "another app came to the front".
unsafe fn own_window(w: HWND) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    pid != 0 && pid == std::process::id()
}

/// Gives every window its bar back, for when the bar itself no longer shows app menus.
pub(crate) unsafe fn give_all_back() {

    let all = HELD.with_borrow_mut(std::mem::take);
    for h in all {
        give_back(&h);
    }
    CUR.set(0);
}

/// Gives a window its caption and its frame back where it stands, without moving it to the rectangle it was taken at: what a
/// window needs when it has been carried to another screen. Maximized, it goes back to being maximized on the screen it is
/// on; one the shell had laid onto a work area keeps the shape it has.
unsafe fn give_back_here(h: &Held) {
    if IsWindow(h.win) == 0 {
        return;
    }
    strip_home(h);
    SetWindowLongW(h.win, GWL_STYLE, h.style);
    if h.style as u32 & WS_MAXIMIZE != 0 {
        drop(ShowWindow(h.win, SW_MAXIMIZE));
    } else {
        SetWindowPos(h.win, null_mut(), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
    }
}

/// Gives one window its caption and its menu back, maximized as it was.
unsafe fn give_back(h: &Held) {
    if IsWindow(h.win) == 0 {
        return;
    }

    strip_home(h);
    SetWindowLongW(h.win, GWL_STYLE, h.style);
    let w = h.max.right - h.max.left;
    let ht = h.max.bottom - h.max.top;
    SetWindowPos(h.win, null_mut(), h.max.left, h.max.top, w, ht, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    // a window that was maximized goes back to being maximized; one the shell had already laid onto the work area stays
    // an ordinary window of exactly that size, which is the shape it had before the bar took it
    if h.style as u32 & WS_MAXIMIZE != 0 {
        drop(ShowWindow(h.win, SW_MAXIMIZE));
    }
}

/// Gives one window its caption back without moving it: what a window needs before it is written down and sent to the dock,
/// so that its frame is never drawn covering the screen on the way there.
unsafe fn give_style(h: &Held) {
    if IsWindow(h.win) != 0 {
        strip_home(h);
        SetWindowLongW(h.win, GWL_STYLE, h.style);
    }
}

/// A screen rectangle as a placement keeps it: the restore rectangle is counted from the work area corner, so with a bar
/// across the top of the screen every rectangle written down is one bar's height above the frame it stands for.
fn as_placement(r: &RECT, mi: &MONITORINFO) -> RECT {
    RECT { left: r.left - mi.rcWork.left, top: r.top - mi.rcWork.top, right: r.right - mi.rcWork.left, bottom: r.bottom - mi.rcWork.top }
}

/// A rectangle read out of a placement as the frame it stands for: the other way round, the same corner counted from the
/// screen's own origin. An app's restore rectangle read as a frame puts the window one bar's height too high.
fn from_placement(r: &RECT, mi: &MONITORINFO) -> RECT {
    RECT { left: r.left + mi.rcWork.left, top: r.top + mi.rcWork.top, right: r.right + mi.rcWork.left, bottom: r.bottom + mi.rcWork.top }
}

/// The work area of the window's screen: where a placement counts its rectangles from.
unsafe fn work_of(win: HWND) -> Option<MONITORINFO> {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    (GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi) != 0).then_some(mi)
}

/// Sends a window down to the dock with `back` written down as the rectangle it comes back to: one call, so the rectangle is
/// never seen being taken on.
unsafe fn minimize_into(win: HWND, back: &RECT) {
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(win, &mut wp) != 0 {
        wp.rcNormalPosition = match work_of(win) {
            Some(mi) => as_placement(back, &mi),
            None => *back,
        };
        wp.showCmd = 2; // SW_SHOWMINIMIZED: the rectangle is written down and the window goes down in the same move
        wp.flags |= 4; // WPF_ASYNCWINDOWPLACEMENT: a busy app must not stall the bar
        if SetWindowPlacement(win, &wp) != 0 {
            return;
        }
    }
    drop(ShowWindow(win, SW_MINIMIZE));
}

/// Gives one window its caption back as an ordinary window, at the size it had before it was maximized: what the green
/// button promises, so that leaving the takeover is visible rather than another way of covering the screen.
unsafe fn give_windowed(h: &Held) {
    if IsWindow(h.win) == 0 {
        return;
    }
    let (w, ht) = (h.back.right - h.back.left, h.back.bottom - h.back.top);
    strip_home(h);
    SetWindowLongW(h.win, GWL_STYLE, h.style & !(WS_MAXIMIZE as i32));
    SetWindowPos(h.win, null_mut(), h.back.left, h.back.top, w, ht, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    // written down as well: an app that lays itself out from its placement would otherwise keep the maximized size, and the
    // next restore of the window would put it back over the screen. Only for a window this bar took out of the maximized
    // state -- one that drew its own full screen never had a size of its own to write down, and setting a placement on it
    // is a move it did not ask for
    if h.style as u32 & WS_MAXIMIZE == 0 {
        return;
    }
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if GetWindowPlacement(h.win, &mut wp) != 0 {
        wp.rcNormalPosition = match work_of(h.win) {
            Some(mi) => as_placement(&h.back, &mi),
            None => h.back,
        };
        wp.showCmd = 8; // SW_SHOWNA: the rectangle is written down, the window is not activated
        wp.flags |= 4; // WPF_ASYNCWINDOWPLACEMENT: a busy app must not stall the bar
        let _ = SetWindowPlacement(h.win, &wp);
    }
}

/// The rectangle a window goes back to when the green button gives it its own bar: the size it had before it was
/// maximized, kept on the screen and clear of the bar. Apps leave this empty or repeat the maximized rectangle in it, so
/// a plausible window of that monitor stands in then.
fn back_rect(n: &RECT, mi: &MONITORINFO) -> RECT {
    let n = *n;
    let (nw, nh) = (n.right - n.left, n.bottom - n.top);
    let (aw, ah) = (mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top);
    if nw < sc(160) || nh < sc(100) || nw >= aw || nh >= ah - sc(20) {
        let (w, h) = (aw * 3 / 5, ah * 3 / 5);
        let (cx, cy) = ((mi.rcWork.left + mi.rcWork.right) / 2, (mi.rcWork.top + mi.rcWork.bottom) / 2);
        return RECT { left: cx - w / 2, top: cy - h / 2, right: cx + w / 2, bottom: cy + h / 2 };
    }
    let (w, h) = (nw, nh);
    // its own rectangle, but below the bar and on this screen
    let left = n.left.clamp(mi.rcWork.left, (mi.rcWork.right - w).max(mi.rcWork.left));
    let top = n.top.clamp(bar_h(), (mi.rcMonitor.bottom - h).max(bar_h()));
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Moves a window to `want`: its caption and menu then sit behind this bar, and its client area starts under it.
unsafe fn place(win: HWND, want: &RECT) {
    let (w, h) = (want.right - want.left, want.bottom - want.top);
    let mut r: RECT = zeroed();
    GetWindowRect(win, &mut r);
    if (r.left, r.top, r.right - r.left, r.bottom - r.top) == (want.left, want.top, w, h) {
        return;
    }
    SetWindowPos(win, null_mut(), want.left, want.top, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
    GetWindowRect(win, &mut r);
    // a window whose frame has just changed its look still reports the size it had: it is given the size once more
    if (r.right - r.left, r.bottom - r.top) != (w, h) {
        SetWindowPos(win, null_mut(), 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOMOVE);
        GetWindowRect(win, &mut r);
        if (r.left, r.top) != (want.left, want.top) {
            SetWindowPos(win, null_mut(), want.left, want.top, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOSIZE);
        }
    }
}

/// Takes the bar of a maximized window: its caption is taken off and it becomes an ordinary window whose client area starts
/// right under this bar, with only what cannot come off - a menu row - parked out of sight behind it, and what the bar draws
/// for the window is read off the window itself.
unsafe fn take(win: HWND) -> Option<Held> {
    if win.is_null() || IsWindowVisible(win) == 0 || IsIconic(win) != 0 {
        return None;
    }
    // how much of the window sits above its client area: the caption and the menu, nothing else
    let mut wr: RECT = zeroed();
    let mut pt = POINT { x: 0, y: 0 };
    GetWindowRect(win, &mut wr);
    ClientToScreen(win, &mut pt);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let known = GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi) != 0;
    // this bar stands on one screen and answers for what that screen shows: a window maximized on another one keeps the
    // caption it has there, since nothing here could put it back together with its own bar
    let here = MonitorFromWindow(BAR.load(Relaxed) as HWND, MONITOR_DEFAULTTONEAREST);
    if known && !here.is_null() && MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST) != here {
        return None;
    }
    let style = GetWindowLongW(win, GWL_STYLE);
    let zoomed = IsZoomed(win) != 0;
    if zoomed && known && (wr.left > mi.rcWork.left || wr.top > mi.rcWork.top || wr.right < mi.rcWork.right || wr.bottom < mi.rcWork.bottom) {
        return None; // the bit is on but the window has not grown yet: read it off again when it has
    }
    // a window this bar lifted and then lost track of (the bar itself was restarted) is taken as it stands
    let lifted = !zoomed && known && wr.top < mi.rcMonitor.top && style as u32 & WS_MAXIMIZE == 0;
    // a window this shell maximized onto the work area wears its own frame at exactly that size, and is taken too:
    // its caption is hidden behind the bar the same way, so maximizing behaves one way whichever path led there
    let full = !zoomed && known && covers_work_area(win, &wr, &mi);
    if !zoomed && !lifted && !full {
        return None;
    }
    if shell_class(win) {
        return None;
    }
    let hm = GetMenu(win);
    // how much of the window sits above its client area: the caption and the menu, nothing else
    let mut off = pt.y - wr.top;
    if off <= 2 || off > sc(120) {
        return None;
    }
    // a window with no Win32 menu of its own takes part all the same, as long as a plain caption is all that sits above its
    // client area: its title moves onto the bar and the bar shows no menus of its own for it (the shell's file manager is one)
    let bare = hm.is_null() || GetMenuItemCount(hm) <= 0;
    // ...unless the app draws a menu row of its own inside its client area, in a child window of its own or painted into
    // the window itself: that row is read through accessibility and its menus are opened by the app itself, which is what
    // a toolkit app has instead of a Win32 menu
    let mut client: RECT = zeroed();
    GetClientRect(win, &mut client);
    let row = if bare { row_of(win, pt.y, client.right) } else { None };
    if bare && row.is_none() && (style as u32 & WS_CAPTION == 0 || off < sc(24) || off > sc(40)) {
        return None;
    }
    // A toolkit that paints its menu row above its client area, as part of its own frame and right under its caption - LCL,
    // the toolkit the Lazarus IDE is built on, does - loses that row the moment the frame changes: it goes with the caption
    // and the app never puts it back, not when the caption returns and not on any later relayout. Windows like that keep
    // their own title bar and their own menu row, and this bar only stands them under itself: taking the row away would
    // leave the app with no menus at all, which is worse than a second title line on screen.
    let own_frame = bare && row.is_some() && off > bar_h();
    let row_h = row.as_ref().map_or(0, |f| f.h);
    let (top0, hide0) = (wr.top, off + row_h);
    let maximized = wr; // the rectangle the window wears while it is maximized: what it is put back to
    // the window is taken up to the edges of this screen and no further: a rectangle that reaches past them is stale, and
    // taking it at its word would leave a window taller than the desk, with nothing on the bar to answer for it
    let (wl, wright, wb) = if known {
        (
            wr.left.max(mi.rcWork.left - sc(16)),
            wr.right.min(mi.rcWork.right + sc(16)),
            wr.bottom.min(mi.rcWork.bottom + sc(16)),
        )
    } else {
        (wr.left, wr.right, wr.bottom)
    };
    // Only the plain editor's menu is drawn here: its Win32 row is text alone, so a row of the bar's own matches it item for
    // item and every command still goes back to the app as WM_COMMAND. Every other window keeps its own menu row - it stands
    // on the screen right under the bar, exactly where the app put it, so nothing of it is out of reach and every menu opens
    // the way its app opens it, pictures and accelerators and all.
    let ink = !bare && is_notepad(win);
    let dc = CreateCompatibleDC(null_mut());
    let f = menubar::title_font(); // measured with the face the row is drawn with, or the menus and the title come out short
    let of = SelectObject(dc, f);
    let mut items = Vec::new();
    if ink {
        let mut x = pad();
        for i in 0..GetMenuItemCount(hm) {
            let mut b = [0u16; 128];
            let len = GetMenuStringW(hm, i as u32, b.as_mut_ptr(), 128, MF_BYPOSITION).max(0) as usize;
            let s = plain(&String::from_utf16_lossy(&b[..len.min(128)]));
            if s.is_empty() {
                continue;
            }
            let w = text_size(dc, f, &s).0 + 2 * sc(menubar::PAD);
            items.push((s, x, w));
            x += w;
        }
    }
    let mut tb = [0u16; 320];
    let tn = GetWindowTextW(win, tb.as_mut_ptr(), 320).max(0) as usize;
    let title = String::from_utf16_lossy(&tb[..tn.min(320)]);
    let title_w = if title.is_empty() { 0 } else { text_size(dc, f, &title).0.min(sc(240)) };
    SelectObject(dc, of);
    DeleteDC(dc);
    // a rectangle left over from a screen layout that no longer exists: the window goes back onto this screen first, and is
    // taken again from there, instead of being lifted to a place where its caption was never on screen to begin with. Every
    // check that can still turn the window down has to be made before it is touched at all, or it is left without its caption
    // and with nothing on the bar answering for it.
    if lifted && known && top0 + hide0 < mi.rcMonitor.top {
        return None;
    }
    let style_last = style;
    // what the window would be restored to once the maximize bit is gone: clearing the bit makes Windows forget it, and a
    // window with an empty restore rectangle cannot be brought back by anything that restores rather than maximizes it
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    let placed = GetWindowPlacement(win, &mut wp) != 0;
    // a maximized window is made an ordinary one of the same size first: the bit comes off and the rectangle it is restored
    // to is written down in one go, and nothing of what it passes through in between is drawn. Only then can its frame be
    // read: one that still wears the bit lays itself out anew on every frame change, so what is measured off it is a leftover
    // of that and not the height of its caption and menus.
    if zoomed {
        let _ = LockWindowUpdate(win);
        SetWindowLongW(win, GWL_STYLE, style_last & !(WS_MAXIMIZE as i32));
        // The placement is only written when the window has no restore rectangle of its own. Writing it is not free: the
        // placement carries the restore rectangle and `showCmd` puts the window back at that rectangle, so a window that is
        // maximized is put back to its ordinary size for a moment in the middle of the takeover. An app that keeps a
        // maximized state of its own - the Lazarus IDE does - reads that as its restore, lays itself out again and maximizes
        // itself back, and the window ends up at its own maximized rectangle where this bar cannot follow it: it is let go
        // and asked again, which is what looked like a title bar that merges only some of the time. Everywhere else Windows
        // keeps the restore rectangle it already has, and the one read above is what the green button goes back to anyway.
        if placed {
            let (nw, nh) = (wp.rcNormalPosition.right - wp.rcNormalPosition.left, wp.rcNormalPosition.bottom - wp.rcNormalPosition.top);
            if nw < sc(160) || nh < sc(100) {
                // a window of its own, on the screen and clear of the bar, written the way a placement counts it
                let own = RECT { left: wr.left + sc(60), top: wr.top + sc(60), right: wr.right - sc(60), bottom: wr.bottom - sc(60) };
                wp.rcNormalPosition = as_placement(&own, &mi);
                wp.showCmd = 8; // SW_SHOWNA: the rectangle is written down, the window is not activated
                wp.flags |= 4; // WPF_ASYNCWINDOWPLACEMENT: a busy app must not stall the bar
                let _ = SetWindowPlacement(win, &wp);
            }
        }
    }
    // an app that keeps its menu row in its own frame keeps it here too: neither its caption nor its row comes off, nothing
    // of the window goes behind the bar, and the bar carries its title and its buttons alone. The window is stood under the
    // bar instead, so its caption and its own row stand on the screen where the user can see them and use them.
    // the macOS look keeps its bar a floating pill: the window it takes over stands right at the screen's top edge and the
    // pill slides away over it (it comes back when the pointer touches the top), so nothing is laid under a bar strip
    let lift = if i18n::style::style().mac_like() && !vert() { 0 } else { bar_h() };
    if own_frame {
        let want = if known {
            RECT { left: mi.rcWork.left, top: lift, right: mi.rcWork.right, bottom: mi.rcWork.bottom }
        } else {
            RECT { left: wl, top: lift, right: wright, bottom: wb }
        };
        let max = if lifted { RECT { left: wl, top: top0 + hide0, right: wright, bottom: wb } } else { maximized };
        place(win, &want);
        if zoomed {
            LockWindowUpdate(null_mut());
            RedrawWindow(win, null(), null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME);
        }
        let back = if lifted { max } else { back_rect(&from_placement(&wp.rcNormalPosition, &mi), &mi) };
        return Some(Held {
            win,
            off,
            menu: null_mut(),
            style: style_last,
            max,
            back,
            want,
            title,
            title_w,
            items: Vec::new(),
            strip: 0,
            path: Vec::new(),
            strip_x: 0,
            strip0: 0,
            row_x: 0,
            anchor: false,
            keep: true,
        });
    }
    // The editor's menu comes off: the bar draws that row itself, and one left standing behind a see-through bar shows
    // through as a second row under the one the bar draws. It is put back the moment the window gets its own bar back.
    // Every other window keeps its menu: nothing here draws it, so nothing may take it away.
    if ink && !hm.is_null() {
        SetMenu(win, null_mut());
    }
    // the caption comes off for real instead of only being parked behind the bar: the bar is see-through, and a caption that
    // is merely covered shows through it as a second title bar under the one the bar draws. What still sits above the client
    // area afterwards is the app's own menu row, which stands on the screen under the bar; the style the window came with is
    // kept in Held and goes back the moment the window is let go.
    if GetWindowLongW(win, GWL_STYLE) as u32 & WS_CAPTION != 0 {
        SetWindowLongW(win, GWL_STYLE, GetWindowLongW(win, GWL_STYLE) & !(WS_CAPTION as i32));
        SetWindowPos(win, null_mut(), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
        // the app may have laid itself out again the moment its frame changed: what is left above the client area is read off
        // the window as it stands now. `pt` still holds a screen point from before, so a fresh client origin is taken --
        // handing an already converted point back to ClientToScreen adds the origin a second time.
        GetWindowRect(win, &mut wr);
        let mut at = POINT { x: 0, y: 0 };
        ClientToScreen(win, &mut at);
        off = (at.y - wr.top).max(0);
    }
    // what the bar hides of the window: its menu, and nothing else. The editor's copy goes behind the bar, since the bar
    // shows the same row itself; every other window stands at the top of the work area with its own row showing under the bar
    let hide = if lift == 0 {
        0 // the pill floats over the window: its own row stands at the top edge where the user can see it
    } else if ink {
        off + row_h
    } else {
        0
    };
    let want = RECT { left: wl, top: lift - hide, right: wright, bottom: wb };
    // where it was before the bar took it: the rectangle it was maximized at, or, for a window a bar that is gone lifted,
    // the place it stood at before that
    let max = if lifted { RECT { left: wl, top: top0 + hide0, right: wright, bottom: wb } } else { maximized };
    place(win, &want);
    if zoomed {
        LockWindowUpdate(null_mut());
        RedrawWindow(win, null(), null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME);
    }
    // where the green button puts it: the size the window had before it was maximized, which an app that never came out of
    // the maximized state leaves behind as either nothing or the maximized rectangle itself
    let back = if lifted { max } else { back_rect(&from_placement(&wp.rcNormalPosition, &mi), &mi) };
    // No row of the app is lined up or moved: it keeps the place its own window gives it. The fields stay at zero, which is
    // what every path that would touch a row checks first.
    let (strip, path, strip_x, strip0, row_x, anchor) = (0isize, Vec::new(), 0, 0, 0, false);
    Some(Held {
        win,
        off,
        // the editor's menu is held here, since the bar answers it (see follow_front); every other window keeps its own
        menu: if ink { hm } else { null_mut() },
        style: style_last,
        max,
        back,
        want,
        title,
        title_w,
        items,
        strip,
        path,
        strip_x,
        strip0,
        row_x,
        anchor,
        keep: false,
    })
}

// ---------- menus an app draws inside its own client area ----------
// Notepad has a Win32 menu (`GetMenu`), which is drawn here and answered with WM_COMMAND. Toolkit apps - WinForms, Tk,
// wxWidgets - draw their menu row as an ordinary child window instead: nothing but a second bar under this one. That row
// answers accessibility, so its titles can be read and its menus opened without a single click of our own.

/// The accessibility object of a window, for its own client part.
unsafe fn acc_of(win: HWND) -> Option<windows::Win32::UI::Accessibility::IAccessible> {
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
    use windows::core::Interface;
    let mut acc: Option<IAccessible> = None;
    // OBJID_CLIENT: the window's own client part, which is where a self-drawn menu row keeps its titles
    AccessibleObjectFromWindow(windows::Win32::Foundation::HWND(win as _), 0xFFFFFFFC, &IAccessible::IID, &mut acc as *mut _ as *mut _).ok()?;
    acc
}

/// A child of an accessibility object, the way MSAA numbers them: 0 is the window itself, its children start at 1.
fn acc_child(id: i32) -> windows::Win32::System::Variant::VARIANT {
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    let mut v = VARIANT::default();
    unsafe {
        let a = &mut *v.Anonymous.Anonymous;
        a.vt = VT_I4;
        a.Anonymous.lVal = id;
    }
    v
}

/// The number a VARIANT holds, when it holds one: accessibility answers roles and states as plain integers.
fn var_int(v: &windows::Win32::System::Variant::VARIANT) -> Option<i32> {
    use windows::Win32::System::Variant::VT_I4;
    unsafe {
        let a = &*v.Anonymous.Anonymous;
        (a.vt == VT_I4).then(|| a.Anonymous.lVal)
    }
}

/// A menu row found inside a window: what answers for it, how to reach it inside that object, its height, where its first
/// title stands on the screen, where the row window starts, and its titles with their own lefts and room inside the row.
struct Found {
    owner: HWND,   // the window whose accessibility object answers for the row
    path: Vec<i32>, // child numbers from that object down to the row: empty when the object is the row itself
    h: i32,        // the row's height
    x: i32,        // screen x of the row's first title
    origin: i32,   // screen x where the row window itself starts, which is where the first title starts too
    items: Vec<(String, i32, i32)>, // title, left inside the row, room it takes
}

/// A child of an accessibility object as an object of its own: a row that is painted inside a window, not given a window of
/// its own, is reached this way.
unsafe fn acc_kid(acc: &windows::Win32::UI::Accessibility::IAccessible, id: i32) -> Option<windows::Win32::UI::Accessibility::IAccessible> {
    use windows::core::Interface;
    let d = acc.get_accChild(&acc_child(id)).ok()?;
    d.cast().ok()
}

/// The titles of a menu row, read through accessibility: text, screen place and room. A toolbar at the top of a client area
/// is a child of the same shape, so only ROLE_SYSTEM_MENUITEM children count and a row of them makes a menu.
unsafe fn titles_of(acc: &windows::Win32::UI::Accessibility::IAccessible) -> Option<Vec<(String, i32, i32, i32, i32)>> {
    // ROLE_SYSTEM_MENUITEM: only a row of menu titles counts.
    const MENUITEM: i32 = 12;
    let n = acc.accChildCount().ok()?;
    let mut raw: Vec<(String, i32, i32, i32, i32)> = Vec::new();
    for i in 1..=n.min(200) {
        let child = acc_child(i);
        let Ok(role) = acc.get_accRole(&child) else { continue };
        if var_int(&role) != Some(MENUITEM) {
            continue;
        }
        let Ok(name) = acc.get_accName(&child) else { continue };
        let text = plain(&name.to_string());
        if text.is_empty() {
            continue;
        }
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        if acc.accLocation(&mut x, &mut y, &mut w, &mut h, &child).is_err() || w <= 0 || h <= 0 {
            continue;
        }
        raw.push((text, x, y, w, h));
    }
    (raw.len() >= 2).then_some(raw)
}

/// The row a set of titles makes, when they stand in one line just under the top of a client area and span a fair part of
/// it: that is what a main menu looks like, whatever drew it, and it is the only shape the bar ever takes for one.
fn row_there(owner: HWND, path: Vec<i32>, t: &[(String, i32, i32, i32, i32)], client_top: i32, client_w: i32) -> Option<Found> {
    let (y, h) = (t[0].2, t[0].4);
    if t.iter().any(|i| (i.2 - y).abs() > sc(4) || (i.4 - h).abs() > sc(4)) {
        return None;
    }
    if y < client_top - sc(2) || y > client_top + sc(48) {
        return None;
    }
    let x0 = t[0].1;
    let items = t.iter().map(|(n, x, .., w, _)| (n.clone(), x - x0, *w)).collect();
    Some(Found { owner, path, h, x: x0, origin: x0, items })
}

/// The app's own menu row when it sits in a child window of its client area: that window is the row, and being a window it
/// can be moved, so the bar lines it up with its own titles and every popup opens right under the title that was clicked.
unsafe fn child_row(win: HWND, client_top: i32, client_w: i32) -> Option<Found> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_CHILD, GW_HWNDNEXT};
    let mut child = GetWindow(win, GW_CHILD);
    while !child.is_null() {
        let mut r: RECT = zeroed();
        if IsWindowVisible(child) != 0 && GetWindowRect(child, &mut r) != 0 {
            let (h, w) = (r.bottom - r.top, r.right - r.left);
            if (r.top - client_top).abs() <= 1 && h >= sc(16) && h <= sc(44) && w >= client_w * 3 / 5 {
                if let Some(acc) = acc_of(child) {
                    if let Some(t) = titles_of(&acc) {
                        if let Some(mut f) = row_there(child, Vec::new(), &t, client_top, client_w) {
                            f.origin = r.left;
                            return Some(f);
                        }
                    }
                }
            }
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    None
}

/// The place an accessibility object takes on the screen, for the object itself rather than for one of its children.
unsafe fn self_rect(acc: &IAccessible) -> Option<(i32, i32, i32, i32)> {
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    acc.accLocation(&mut x, &mut y, &mut w, &mut h, &acc_child(0)).ok()?;
    (w > 0 && h > 0).then_some((x, y, w, h))
}

/// A menu bar found in an accessibility tree: the object itself may hold the titles, or the bar may stand a level or two
/// down as an object of its own (ROLE_SYSTEM_MENUBAR), inside the panes and documents a shell wraps it in. This is how a row
/// that the app paints inside its own window, with no window of its own to grab, is reached.
unsafe fn bar_in(acc: &IAccessible, owner: HWND, client_top: i32, client_w: i32, depth: i32, path: &mut Vec<i32>, left: &mut i32) -> Option<Found> {
    // ROLE_SYSTEM_MENUBAR for the bar itself; panes, documents and groupings for the wrappers a shell puts around it
    const MENUBAR: i32 = 10;
    if *left <= 0 {
        return None;
    }
    *left -= 1;
    // only an object that stands in the top strip of the client area and is no taller than a row can hold the titles: this
    // keeps a shell's whole document - a tree of hundreds of objects - from ever being read for nothing
    let narrow = self_rect(acc).is_none_or(|(_, y, _, h)| y <= client_top + sc(48) && y + h >= client_top - sc(2) && h <= sc(120));
    if narrow {
        if let Some(t) = titles_of(acc) {
            if let Some(f) = row_there(owner, path.clone(), &t, client_top, client_w) {
                return Some(f);
            }
        }
    }
    if depth <= 0 {
        return None;
    }
    let n = acc.accChildCount().ok()?;
    for i in 1..=n.min(60) {
        let child = acc_child(i);
        let role = acc.get_accRole(&child).ok().and_then(|r| var_int(&r));
        let bar = role == Some(MENUBAR);
        if !bar && !matches!(role, Some(16 | 15 | 20)) {
            continue;
        }
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        if !bar && (acc.accLocation(&mut x, &mut y, &mut w, &mut h, &child).is_err() || y > client_top + sc(48) || y + h < client_top) {
            continue;
        }
        let Some(kid) = acc_kid(acc, i) else { continue };
        path.push(i);
        let hit = bar_in(&kid, owner, client_top, client_w, depth - 1, path, left);
        path.pop();
        if hit.is_some() {
            return hit;
        }
        if *left <= 0 {
            return None;
        }
    }
    None
}

/// The app's own menu row, wherever it keeps it: in a child window of its own, or painted inside the window - or inside a
/// child window that fills the client area, which is where a Chromium shell keeps everything it draws.
unsafe fn row_of(win: HWND, client_top: i32, client_w: i32) -> Option<Found> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_CHILD, GW_HWNDNEXT};
    if let Some(f) = child_row(win, client_top, client_w) {
        return Some(f);
    }
    let mut bases: Vec<HWND> = vec![win];
    let mut child = GetWindow(win, GW_CHILD);
    while !child.is_null() {
        let mut r: RECT = zeroed();
        if IsWindowVisible(child) != 0 && GetWindowRect(child, &mut r) != 0 && (r.right - r.left) >= client_w * 4 / 5 && (r.top - client_top).abs() <= sc(4) {
            bases.push(child);
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    for base in bases {
        let Some(acc) = acc_of(base) else { continue };
        let mut left = 240; // how many objects the search may look at: a shell's tree is deep, and its bar is near the top
        if let Some(f) = bar_in(&acc, base, client_top, client_w, 3, &mut Vec::new(), &mut left) {
            return Some(f);
        }
    }
    None
}

/// Opens the menu `i` of a row the app draws itself, by asking that row to do its own default action: the popup is drawn by
/// the app, at the place the app believes its title is - which is why a row that can be moved is lined up with the bar's
/// titles, and one that cannot is shown where the app keeps it.
unsafe fn row_menu(h: &Held, i: i32) {
    let owner = h.strip as HWND;
    if IsWindow(owner) == 0 {
        return;
    }
    let Some(mut acc) = acc_of(owner) else { return };
    for &c in &h.path {
        let Some(kid) = acc_kid(&acc, c) else { return };
        acc = kid;
    }
    let _ = acc.accDoDefaultAction(&acc_child(i + 1));
}

/// Lines the app's own row up with the bar's titles, so a menu opens right under the title that was clicked instead of a
/// hundred px to its left. Run every tick: an app that lays itself out again puts its row back where it thinks it belongs.
unsafe fn align_strip() {
    let Some(h) = cur() else { return };
    if h.strip == 0 {
        return;
    }
    let strip = h.strip as HWND;
    if IsWindow(strip) == 0 {
        return;
    }
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    let row = bar_x_w().0 + bar_layout(bar).menu.0;
    let Some((_, ix, _)) = h.items.first() else { return };
    let want = row + ix - h.strip0;
    let mut r: RECT = zeroed();
    GetWindowRect(strip, &mut r);
    if r.left != want {
        SetWindowPos(strip, null_mut(), want, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

/// Puts the app's own row back where the app had it, for when the window gets its own bar back: a row left shifted would
/// sit crooked inside a window the bar no longer answers for.
unsafe fn strip_home(h: &Held) {
    // the app's menu goes back on first: the bar took it off so that a see-through bar does not show the app's own row
    // through itself a second time, and a window without it answers no menu at all
    if !h.menu.is_null() && IsWindow(h.win) != 0 && GetMenu(h.win).is_null() {
        SetMenu(h.win, h.menu);
    }
    if h.strip == 0 || h.anchor || IsWindow(h.win) == 0 {
        return;
    }
    let strip = h.strip as HWND;
    if IsWindow(strip) == 0 {
        return;
    }
    let mut wr: RECT = zeroed();
    let mut sr: RECT = zeroed();
    if GetWindowRect(h.win, &mut wr) == 0 || GetWindowRect(strip, &mut sr) == 0 {
        return;
    }
    let want = wr.left + h.strip_x;
    if sr.left != want {
        SetWindowPos(strip, null_mut(), want, sr.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

/// A menu title without its Windows accelerator mark: "文件(&F)" is a title, "&File" is one too, and the bar shows "文件".
fn plain(s: &str) -> String {    let head = match s.find('(') {
        Some(i) if s[i..].starts_with("(&") => &s[..i],
        _ => s,
    };
    head.replace('&', "").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_accelerator_mark_does_not_reach_the_bar() {
        assert_eq!(plain("文件(&F)"), "文件");
        assert_eq!(plain("&Edit"), "Edit");
        assert_eq!(plain("View"), "View");
        assert_eq!(plain(""), "");
    }
}
