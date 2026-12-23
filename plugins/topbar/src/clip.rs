// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! PrtSc and Win+Shift+S: the snipper, as Windows 11 has it. The desktop is copied once, shown dimmed on a full-screen
//! window, and what the user picks stays bright: a dragged rectangle, the window under the pointer, a freehand loop, or the
//! whole screen. A small toolbar on the pointer's monitor carries the four modes, a delay and a close button. The picked
//! pixels go to the clipboard and to Pictures\Screenshots (like PrtSc does); Esc or the right button cancels. It has its
//! own thread and message loop, so a busy bar cannot stall it.
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use rustshell_common::style::{mix, on_accent, pal};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcessId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// The file name of the last saved region, for the bar's notice (taken by `clip_notice`).
pub static DONE: Mutex<Option<String>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// The four ways of picking a region, in toolbar order.
const M_RECT: usize = 0;
const M_WIN: usize = 1;
const M_FULL: usize = 2;
const M_FREE: usize = 3;
const NBTN: usize = 6; // the four modes, the delay, the close button
const DELAYS: [u32; 4] = [0, 3, 5, 10];

struct St {
    orig: HBITMAP,
    dim: HBITMAP,
    w: i32,
    h: i32,
    vx: i32,
    vy: i32,
    tx: i32, // the toolbar's top-left, on the monitor the pointer was on when the snip started
    ty: i32,
    from: Option<(i32, i32)>,
    to: (i32, i32),
}

struct Ui {
    mode: usize,
    delay: usize,
    free: Vec<(i32, i32)>,
    hot: i32,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
    static UI: RefCell<Ui> = const { RefCell::new(Ui { mode: M_RECT, delay: 0, free: Vec::new(), hot: -1 }) };
}

/// The rectangle between two corners, whichever way it was dragged.
fn rect(a: (i32, i32), b: (i32, i32)) -> RECT {
    RECT { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
}

fn sel() -> Option<RECT> {
    ST.with_borrow(|s| s.as_ref().and_then(|s| s.from.map(|f| rect(f, s.to))))
}

pub fn start() {
    if BUSY.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        unsafe { run() };
        BUSY.store(false, Relaxed);
    });
}

unsafe fn run() {
    // physical pixels on every monitor: with system awareness a secondary monitor at another scale is cut short (#77)
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
    let (vx, vy, w, h) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    if w <= 0 || h <= 0 {
        return;
    }
    let scr = GetDC(null_mut());
    let (mem, dd, one) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let (orig, dim, black) = (CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, 1, 1));
    let (o1, o2, o3) = (SelectObject(mem, orig), SelectObject(dd, dim), SelectObject(one, black));
    BitBlt(mem, 0, 0, w, h, scr, vx, vy, SRCCOPY | 0x4000_0000); // CAPTUREBLT: layered windows too
    BitBlt(dd, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    PatBlt(one, 0, 0, 1, 1, BLACKNESS);
    AlphaBlend(dd, 0, 0, w, h, one, 0, 0, 1, 1, BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 110, AlphaFormat: 0 });
    SelectObject(mem, o1);
    SelectObject(dd, o2);
    SelectObject(one, o3);
    for d in [mem, dd, one] {
        DeleteDC(d);
    }
    DeleteObject(black);
    ReleaseDC(null_mut(), scr);
    // the toolbar sits at the top of the monitor the pointer is on, as the system snipper's does
    let mut mp: POINT = std::mem::zeroed();
    GetCursorPos(&mut mp);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromPoint(mp, MONITOR_DEFAULTTONEAREST), &mut mi);
    let tw = super::sc(38) * NBTN as i32 + super::sc(2) * (NBTN as i32 - 1) + super::sc(6) * 2;
    let (tx, ty) = ((mi.rcMonitor.left + (mi.rcMonitor.right - mi.rcMonitor.left - tw) / 2 - vx).clamp(0, (w - tw).max(0)), (mi.rcMonitor.top + super::sc(14) - vy).clamp(0, (h - super::sc(46)).max(0)));
    ST.set(Some(St { orig, dim, w, h, vx, vy, tx, ty, from: None, to: (0, 0) }));
    UI.with_borrow_mut(|u| {
        u.mode = M_RECT;
        u.delay = 0;
        u.free.clear();
        u.hot = -1;
    });

    let (cls, hi) = (super::wide("RustShellClip"), GetModuleHandleW(null()));
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = hi;
    wc.hCursor = LoadCursorW(null_mut(), IDC_CROSS);
    wc.lpszClassName = cls.as_ptr();
    RegisterClassW(&wc); // 0 when it exists already (a second clip): fine
    let hw = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, cls.as_ptr(), null(), WS_POPUP | WS_VISIBLE, vx, vy, w, h, null_mut(), null_mut(), hi, null());
    if !hw.is_null() {
        super::force_fg(hw);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    DeleteObject(orig);
    DeleteObject(dim);
    ST.set(None);
}

// ---------- the toolbar ----------

/// The pill and the six buttons in it, in client coordinates, on the monitor the pointer is on (1920 px and 4K screens side
/// by side: the bar is at the bottom of one of them, the toolbar belongs where the user is looking).
fn tools(st: &St) -> (RECT, [RECT; NBTN]) {
    let (u, ph, pad, gap) = (super::sc(38), super::sc(46), super::sc(6), super::sc(2));
    let tw = u * NBTN as i32 + gap * (NBTN as i32 - 1) + pad * 2;
    let (x, y) = (st.tx, st.ty);
    let pill = RECT { left: x, top: y, right: x + tw, bottom: y + ph };
    let mut rs = [RECT { left: 0, top: 0, right: 0, bottom: 0 }; NBTN];
    for (i, r) in rs.iter_mut().enumerate() {
        let l = x + pad + i as i32 * (u + gap);
        let t = y + (ph - u) / 2;
        *r = RECT { left: l, top: t, right: l + u, bottom: t + u };
    }
    (pill, rs)
}

/// The button under a client point, if any.
fn tool_at(st: &St, pt: (i32, i32)) -> Option<usize> {
    let (pill, rs) = tools(st);
    if pt.0 < pill.left || pt.0 >= pill.right || pt.1 < pill.top || pt.1 >= pill.bottom {
        return None;
    }
    rs.iter().position(|r| pt.0 >= r.left && pt.0 < r.right && pt.1 >= r.top && pt.1 < r.bottom)
}

unsafe fn stroke(dc: HDC, c: u32, w: i32) -> (HPEN, HGDIOBJ, HGDIOBJ) {
    let pen = CreatePen(PS_SOLID, w.max(1), c);
    let op = SelectObject(dc, pen);
    let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
    (pen, op, ob)
}

unsafe fn unstroke(dc: HDC, s: (HPEN, HGDIOBJ, HGDIOBJ)) {
    SelectObject(dc, s.1);
    SelectObject(dc, s.2);
    DeleteObject(s.0);
}

/// One icon per mode, drawn the size of the button: a frame, two windows, a monitor, a freehand loop.
unsafe fn mode_icon(dc: HDC, kind: usize, r: RECT, c: u32) {
    let s = stroke(dc, c, super::sc(2));
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (a, b) = (super::sc(8), super::sc(6));
    match kind {
        M_RECT => {
            Rectangle(dc, cx - a, cy - b, cx + a, cy + b);
        }
        M_WIN => {
            // the window behind, then the one in front (open, so it reads as layered)
            let (d, e) = (super::sc(4), super::sc(3));
            Rectangle(dc, cx - a + d, cy - b - e, cx + a, cy + b - e);
            Polyline(dc, [POINT { x: cx - a, y: cy - b + e }, POINT { x: cx + a - d, y: cy - b + e }, POINT { x: cx + a - d, y: cy + b }, POINT { x: cx - a, y: cy + b }, POINT { x: cx - a, y: cy - b + e }].as_ptr(), 5);
        }
        M_FULL => {
            Rectangle(dc, cx - a, cy - b, cx + a, cy + b);
            MoveToEx(dc, cx - a + super::sc(3), cy - b + super::sc(3), null_mut());
            LineTo(dc, cx + a - super::sc(3), cy - b + super::sc(3)); // the screen's own top bar
        }
        _ => {
            Polyline(dc, [POINT { x: cx - a, y: cy + b - super::sc(2) }, POINT { x: cx - super::sc(2), y: cy - b }, POINT { x: cx + super::sc(2), y: cy + b }, POINT { x: cx + a, y: cy - b + super::sc(2) }].as_ptr(), 4);
        }
    }
    unstroke(dc, s);
}

unsafe fn close_icon(dc: HDC, r: RECT, c: u32) {
    let s = stroke(dc, c, super::sc(2));
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let d = super::sc(6);
    for (a, b) in [((cx - d, cy - d), (cx + d, cy + d)), ((cx - d, cy + d), (cx + d, cy - d))] {
        MoveToEx(dc, a.0, a.1, null_mut());
        LineTo(dc, b.0, b.1);
    }
    unstroke(dc, s);
}

/// The band the toolbar and its tooltip occupy: repainting the hover state repaints both.
fn hud(st: &St) -> RECT {
    let (pill, _) = tools(st);
    let p = super::sc(2);
    RECT { left: pill.left - p, top: pill.top - p, right: pill.right + p, bottom: pill.bottom + super::sc(50) }
}

/// What a hovered button does, said under the toolbar: the icons alone do not explain themselves.
unsafe fn paint_hint(dc: HDC, st: &St, i: usize) {
    let (pill, rs) = tools(st);
    let d = DELAYS[UI.with_borrow(|u| u.delay)];
    let txt = match i {
        0 => "矩形区域：拖动框选".to_string(),
        1 => "窗口：点一个窗口".to_string(),
        2 => "全屏：全部显示器".to_string(),
        3 => "自由形状：按住手绘".to_string(),
        4 => if d == 0 { "延迟 0 秒 · 点击切换".to_string() } else { format!("延迟 {d} 秒 · 点击切换") },
        _ => "关闭（Esc / 右键）".to_string(),
    };
    let f = CreateFontW(-super::sc(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, super::wide(super::ui_face()).as_ptr());
    let of = SelectObject(dc, f);
    let w = super::wide(&txt);
    // the box is built from the font's own extents, so what is measured is exactly what is drawn
    let mut sz: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, w.as_ptr(), (w.len() - 1) as i32, &mut sz);
    let (padx, pady) = (super::sc(10), super::sc(5));
    let (bw, bh) = (sz.cx + padx * 2, sz.cy + pady * 2);
    let c = (rs[i].left + rs[i].right) / 2;
    let l = (c - bw / 2).clamp(super::sc(4), (st.w - bw - super::sc(4)).max(super::sc(4)));
    let t = pill.bottom + super::sc(6);
    let r = RECT { left: l, top: t, right: l + bw, bottom: t + bh };
    super::fill(dc, r, pal().bg, super::sc(6));
    let s = stroke(dc, pal().line, super::sc(1));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, super::sc(6), super::sc(6));
    unstroke(dc, s);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, pal().text);
    TextOutW(dc, r.left + padx, r.top + pady, w.as_ptr(), (w.len() - 1) as i32);
    SelectObject(dc, of);
    DeleteObject(f);
}

unsafe fn paint_tools(dc: HDC, st: &St) {
    let (pill, rs) = tools(st);
    super::fill(dc, pill, pal().bg, super::sc(10));
    let b = stroke(dc, pal().line, super::sc(1));
    RoundRect(dc, pill.left, pill.top, pill.right, pill.bottom, super::sc(10), super::sc(10));
    unstroke(dc, b);
    let (mode, delay, hot) = UI.with_borrow(|u| (u.mode, u.delay, u.hot));
    for (i, r) in rs.iter().enumerate() {
        let active = i == mode;
        if active {
            super::fill(dc, *r, mix(pal().bg, pal().accent, 0.85), super::sc(7));
        } else if hot == i as i32 {
            super::fill(dc, *r, pal().hover, super::sc(7));
        }
        let c = if active { on_accent() } else { pal().text };
        if i == 4 {
            // the delay: how long the snip waits after the region is picked
            let f = CreateFontW(-super::sc(13), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, super::wide(super::ui_face()).as_ptr());
            let of = SelectObject(dc, f);
            let d = DELAYS[delay];
            super::text(dc, if d == 0 { "0s".to_string() } else { format!("{d}s") }.as_str(), *r, c, DT_CENTER);
            SelectObject(dc, of);
            DeleteObject(f);
        } else if i == 5 {
            close_icon(dc, *r, c);
        } else {
            mode_icon(dc, i, *r, c);
        }
    }
    if hot >= 0 && (hot as usize) < NBTN {
        paint_hint(dc, st, hot as usize);
    }
}

// ---------- picking ----------

/// The desktop and the shell surfaces: not windows to snip.
unsafe fn desk_window(h: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return false;
    }
    let c = String::from_utf16_lossy(&buf[..n as usize]);
    matches!(c.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "SysListView32" | "RustShellDesk" | "topbar")
}

/// The window under the pointer, in client coordinates: what the window mode brightens before a click takes it.
///
/// `WindowFromPoint` cannot answer this: the overlay is topmost and covers the desktop, so the point belongs to the
/// overlay itself. Walking down the z-order from the overlay (`GW_HWNDNEXT` = 2) hands back the first real window under
/// it instead, which is what the pointer visually points at.
unsafe fn win_under(hw: HWND, pt: (i32, i32), st: &St) -> Option<RECT> {
    let p = POINT { x: pt.0 + st.vx, y: pt.1 + st.vy };
    let mut h = hw;
    loop {
        h = GetWindow(h, 2); // the window below the previous one in the z-order
        if h.is_null() {
            return None;
        }
        if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            continue;
        }
        // root windows only: a child is part of its window
        if GetAncestor(h, GA_ROOT) != h {
            continue;
        }
        // the desktop, the bar, the dock, our own windows: nothing to snip, as in Windows 11
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == GetCurrentProcessId() || desk_window(h) {
            continue;
        }
        // click-through surfaces are not there for the eye either
        if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 {
            continue;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut r) == 0 {
            continue;
        }
        if r.right - r.left < 2 || r.bottom - r.top < 2 {
            continue;
        }
        if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom {
            continue;
        }
        // the frame rectangle hides the resize border Windows draws outside the visible window: take the border off, so
        // the bright part and the saved picture start where the eye says the window starts
        if GetWindowLongW(h, GWL_STYLE) as u32 & WS_MAXIMIZE == 0 {
            let fx = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            let fy = GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            if r.right - r.left > fx * 2 + 8 && r.bottom - r.top > fy + 8 {
                r.left += fx;
                r.right -= fx;
                r.bottom -= fy;
            }
        }
        return Some(RECT {
            left: (r.left - st.vx).clamp(0, st.w),
            top: (r.top - st.vy).clamp(0, st.h),
            right: (r.right - st.vx).clamp(0, st.w),
            bottom: (r.bottom - st.vy).clamp(0, st.h),
        });
    }
}

unsafe fn paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hw, &mut ps);
    let p = ps.rcPaint;
    let mem = CreateCompatibleDC(hdc);
    let st = ST.with_borrow(|s| s.as_ref().map(|s| (s.dim, s.orig)));
    let (dim, orig) = st.unwrap_or((null_mut(), null_mut()));
    let old = SelectObject(mem, dim);
    BitBlt(hdc, p.left, p.top, p.right - p.left, p.bottom - p.top, mem, p.left, p.top, SRCCOPY);
    if let Some(r) = sel() {
        // the bright part: the selection within the dirty area
        let (l, t, rr, b) = (r.left.max(p.left), r.top.max(p.top), r.right.min(p.right), r.bottom.min(p.bottom));
        SelectObject(mem, orig);
        if rr > l && b > t {
            BitBlt(hdc, l, t, rr - l, b - t, mem, l, t, SRCCOPY);
        }
        // a 2px ring outside the selection, so a white window still shows an edge against the dimmed screen
        let white = GetStockObject(WHITE_BRUSH) as HBRUSH;
        FrameRect(hdc, &RECT { left: r.left - 2, top: r.top - 2, right: r.right + 2, bottom: r.bottom + 2 }, white);
        FrameRect(hdc, &RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, white);
    }
    SelectObject(mem, old);
    DeleteDC(mem);
    // a freehand loop in progress: its trail, drawn over the dimmed copy
    if UI.with_borrow(|u| u.mode) == M_FREE {
        let pts: Vec<POINT> = UI.with_borrow(|u| u.free.iter().map(|p| POINT { x: p.0, y: p.1 }).collect());
        if pts.len() > 1 {
            let s = stroke(hdc, pal().accent, super::sc(2));
            Polyline(hdc, pts.as_ptr(), pts.len() as i32);
            unstroke(hdc, s);
        }
    }
    if let Some(st) = ST.with_borrow(|s| s.as_ref().map(|s| (s.w, s.h))) {
        let _ = st;
    }
    ST.with_borrow(|s| {
        if let Some(s) = s.as_ref() {
            paint_tools(hdc, s);
        }
    });
    EndPaint(hw, &ps);
}

/// Repaint what the selection covered before and covers now.
unsafe fn dirty(hw: HWND, before: Option<RECT>) {
    let now = sel();
    let r = match (before, now) {
        (Some(a), Some(b)) => RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) },
        (Some(a), None) | (None, Some(a)) => a,
        _ => return,
    };
    InvalidateRect(hw, &RECT { left: r.left - 3, top: r.top - 3, right: r.right + 3, bottom: r.bottom + 3 }, 0);
}

/// A fresh grab of a screen rectangle (the delay mode: the snip is taken after the wait, not from the copy).
unsafe fn grab(r: RECT) -> Option<HBITMAP> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 1 || h < 1 {
        return None;
    }
    let scr = GetDC(null_mut());
    let mem = CreateCompatibleDC(scr);
    let bmp = CreateCompatibleBitmap(scr, w, h);
    let old = SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, w, h, scr, r.left, r.top, SRCCOPY | 0x4000_0000);
    SelectObject(mem, old);
    DeleteDC(mem);
    ReleaseDC(null_mut(), scr);
    Some(bmp)
}

/// The freehand loop, cut out of the copy: a polygon region clips the pixels, everything outside it stays white.
unsafe fn free_bitmap(orig: HBITMAP, pts: &[(i32, i32)]) -> Option<HBITMAP> {
    if pts.len() < 3 {
        return None;
    }
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for p in pts {
        l = l.min(p.0);
        t = t.min(p.1);
        r = r.max(p.0);
        b = b.max(p.1);
    }
    let (w, h) = (r - l, b - t);
    if w < 3 || h < 3 {
        return None;
    }
    let po: Vec<POINT> = pts.iter().map(|p| POINT { x: p.0 - l, y: p.1 - t }).collect();
    let rgn = CreatePolygonRgn(po.as_ptr(), po.len() as i32, WINDING);
    if rgn.is_null() {
        return None;
    }
    let scr = GetDC(null_mut());
    let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let out = CreateCompatibleBitmap(scr, w, h);
    let (o1, o2) = (SelectObject(src, orig), SelectObject(dst, out));
    PatBlt(dst, 0, 0, w, h, WHITENESS);
    ExtSelectClipRgn(dst, rgn, RGN_COPY);
    BitBlt(dst, 0, 0, w, h, src, l, t, SRCCOPY);
    ExtSelectClipRgn(dst, null_mut(), RGN_COPY);
    SelectObject(src, o1);
    SelectObject(dst, o2);
    DeleteDC(src);
    DeleteDC(dst);
    ReleaseDC(null_mut(), scr);
    DeleteObject(rgn);
    Some(out)
}

/// Hands the pixels on: the overlay goes first (the delay waits on the live desktop), then the file and the clipboard.
unsafe fn deliver(hw: HWND, bmp: HBITMAP, again: Option<RECT>) {
    let delay = DELAYS[UI.with_borrow(|u| u.delay)];
    DestroyWindow_(hw);
    let bmp = match (delay, again) {
        (d, Some(r)) if d > 0 => {
            std::thread::sleep(Duration::from_secs(d as u64));
            grab(r).unwrap_or(bmp)
        }
        _ => bmp,
    };
    if let Some(name) = super::save_bitmap(bmp) {
        if let Ok(mut d) = DONE.lock() {
            *d = Some(name);
        }
        PostMessageW(super::BAR.load(Relaxed) as HWND, super::SNIP, 2, 0);
    }
}

/// Cuts the selected region out of the desktop copy and hands it on.
unsafe fn finish(hw: HWND) {
    let (mode, free) = UI.with_borrow(|u| (u.mode, u.free.clone()));
    if mode == M_FREE {
        match free_bitmap(ST.with_borrow(|s| s.as_ref().map(|s| s.orig)).unwrap_or(null_mut()), &free) {
            Some(bmp) => deliver(hw, bmp, None), // no delay: a lasso cannot be redrawn from the live screen
            None => DestroyWindow_(hw),
        }
        return;
    }
    let (r, orig, vx, vy) = match (sel(), ST.with_borrow(|s| s.as_ref().map(|s| (s.orig, s.vx, s.vy)))) {
        (Some(r), Some(o)) => (r, o.0, o.1, o.2),
        _ => return DestroyWindow_(hw),
    };
    let (rw, rh) = (r.right - r.left, r.bottom - r.top);
    if rw < 3 || rh < 3 {
        return DestroyWindow_(hw); // a click, not a drag
    }
    let scr = GetDC(null_mut());
    let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let piece = CreateCompatibleBitmap(scr, rw, rh);
    let (o1, o2) = (SelectObject(src, orig), SelectObject(dst, piece));
    BitBlt(dst, 0, 0, rw, rh, src, r.left, r.top, SRCCOPY);
    SelectObject(src, o1);
    SelectObject(dst, o2);
    DeleteDC(src);
    DeleteDC(dst);
    ReleaseDC(null_mut(), scr);
    let again = RECT { left: r.left + vx, top: r.top + vy, right: r.right + vx, bottom: r.bottom + vy };
    deliver(hw, piece, Some(again));
}

#[allow(non_snake_case)]
unsafe fn DestroyWindow_(hw: HWND) {
    DestroyWindow(hw);
}

/// Switches what a pick means: the whole screen is bright in full-screen mode, nothing is picked in the window mode until
/// the pointer names a window, and a lasso starts empty.
unsafe fn set_mode(hw: HWND, mode: usize) {
    UI.with_borrow_mut(|u| {
        u.mode = mode;
        u.free.clear();
    });
    ST.with_borrow_mut(|s| {
        if let Some(s) = s {
            match mode {
                M_FULL => {
                    s.from = Some((0, 0));
                    s.to = (s.w, s.h);
                }
                _ => s.from = None,
            }
        }
    });
    InvalidateRect(hw, null(), 0);
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pt = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_MOUSEMOVE => {
            let mode = UI.with_borrow(|u| u.mode);
            // the toolbar's hover state, whatever the mode
            if let Some(i) = ST.with_borrow(|s| s.as_ref().and_then(|s| tool_at(s, pt))) {
                if UI.with_borrow_mut(|u| std::mem::replace(&mut u.hot, i as i32)) != i as i32 {
                    ST.with_borrow(|s| {
                        if let Some(s) = s {
                            InvalidateRect(hw, &hud(s), 0);
                        }
                    });
                }
            } else if UI.with_borrow_mut(|u| std::mem::replace(&mut u.hot, -1)) != -1 {
                ST.with_borrow(|s| {
                    if let Some(s) = s {
                        InvalidateRect(hw, &hud(s), 0);
                    }
                });
            }
            // the window mode follows the pointer before anything is pressed: the frame says what the click will take
            if mode == M_WIN {
                let hit = ST.with_borrow(|s| s.as_ref().and_then(|s| win_under(hw, pt, s)));
                let now = hit.map(|r| ((r.left, r.top), (r.right, r.bottom)));
                let before = sel();
                let changed = ST.with_borrow_mut(|s| {
                    let s = match s.as_mut() {
                        Some(s) => s,
                        None => return false,
                    };
                    let was = (s.from, s.to);
                    match now {
                        Some((f, t)) => {
                            s.from = Some(f);
                            s.to = t;
                        }
                        None => s.from = None,
                    }
                    was != (s.from, s.to)
                });
                if changed {
                    dirty(hw, before);
                }
            }
            if wp & 1 == 0 {
                return 0; // MK_LBUTTON
            }
            match mode {
                M_RECT => {
                    if sel().is_some() {
                        let before = sel();
                        ST.with_borrow_mut(|s| {
                            if let Some(s) = s {
                                s.to = (pt.0.clamp(0, s.w), pt.1.clamp(0, s.h));
                            }
                        });
                        dirty(hw, before);
                    }
                }
                M_FREE => {
                    let add = UI.with_borrow(|u| u.free.last().is_none_or(|l| (l.0 - pt.0).abs() + (l.1 - pt.1).abs() > super::sc(2)));
                    if add {
                        let last = UI.with_borrow(|u| u.free.last().copied());
                        UI.with_borrow_mut(|u| u.free.push(pt));
                        // only the stretch just drawn needs a repaint
                        if let Some(l) = last {
                            let r = RECT { left: l.0.min(pt.0) - 4, top: l.1.min(pt.1) - 4, right: l.0.max(pt.0) + 4, bottom: l.1.max(pt.1) + 4 };
                            InvalidateRect(hw, &r, 0);
                        }
                    }
                }
                M_WIN => {} // already follows the pointer, pressed or not
                _ => {}
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(i) = ST.with_borrow(|s| s.as_ref().and_then(|s| tool_at(s, pt))) {
                match i {
                    0..=3 => set_mode(hw, i),
                    4 => {
                        UI.with_borrow_mut(|u| u.delay = (u.delay + 1) % DELAYS.len());
                        ST.with_borrow(|s| {
                            if let Some(s) = s {
                                let (_, rs) = tools(s);
                                InvalidateRect(hw, &rs[4], 0);
                            }
                        });
                    }
                    _ => DestroyWindow_(hw),
                }
                return 0;
            }
            match UI.with_borrow(|u| u.mode) {
                M_FULL => finish(hw), // the whole screen is already the selection
                M_WIN => {
                    // takes the window under the pointer
                    let hit = ST.with_borrow(|s| s.as_ref().and_then(|s| win_under(hw, pt, s)));
                    if let Some(r) = hit {
                        ST.with_borrow_mut(|s| {
                            if let Some(s) = s {
                                s.from = Some((r.left, r.top));
                                s.to = (r.right, r.bottom);
                            }
                        });
                        finish(hw);
                    }
                }
                M_FREE => {
                    UI.with_borrow_mut(|u| {
                        u.free.clear();
                        u.free.push(pt);
                    });
                    SetCapture(hw);
                }
                _ => {
                    ST.with_borrow_mut(|s| {
                        if let Some(s) = s {
                            s.from = Some(pt);
                            s.to = pt;
                        }
                    });
                    SetCapture(hw);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            match UI.with_borrow(|u| u.mode) {
                M_RECT | M_FREE => {
                    finish(hw);
                    0
                }
                _ => 0,
            }
        }
        WM_RBUTTONDOWN => {
            DestroyWindow_(hw);
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            DestroyWindow_(hw);
            0
        }
        WM_KEYDOWN if wp == VK_RETURN as usize => {
            if sel().is_some() {
                finish(hw);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}
