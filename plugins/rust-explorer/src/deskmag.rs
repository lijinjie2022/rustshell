// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Desktop icons answer the pointer like the dock's: the icon under it grows to twice its size, lifted out of its cell, and
//! its name goes up above it. The list view paints its own icons at one fixed size, so the enlarged copy is a see-through
//! layered window of ours, kept just above the desktop and below every normal window; the row's own icon is put aside while
//! the copy is up, so an icon with a hole in it (a ring, a wheel) does not show the small one through the hole.
//!
//! The copy is cut out of the largest frame the shell holds and scaled here rather than by scaling the whole frame: some
//! applications ship a 256 px frame with the drawing in a corner and empty pixels around it.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::Cell, ptr};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::*,
};

const STEPS: i32 = 5; // like the dock: five frames to the full size, about 60 ms
const TICK: usize = 0x4D41; // the list's timer id
const TICK_MS: u32 = 12;
const SUB: usize = 2; // subclass id on the desktop list
const TIP_GAP: i32 = 6;
const SRC_SIDE: i32 = 256; // the largest frame the shell's image lists hold

thread_local! {
    static MAG: Cell<isize> = const { Cell::new(0) }; // the transparent window the big icon is painted into
    static TIP: Cell<isize> = const { Cell::new(0) }; // the name above it
    static DIB: Cell<isize> = const { Cell::new(0) };
    static BITS: Cell<usize> = const { Cell::new(0) };
    static MEMDC: Cell<isize> = const { Cell::new(0) };
    static SRC: Cell<isize> = const { Cell::new(0) }; // the artwork at native size, before it is scaled
    static SRCBITS: Cell<usize> = const { Cell::new(0) };
    static SRC_DIB: Cell<isize> = const { Cell::new(0) };
    static BOX: Cell<(i32, i32, i32)> = const { Cell::new((0, 0, 0)) }; // left, top and side of the full-size square
    static BOUNDS: Cell<(i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0)) }; // the held row's whole cell, screen pixels
    static ART: Cell<(i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0)) }; // where the drawing sits inside SRC
    static ITEM: Cell<i32> = const { Cell::new(-1) }; // the row the pointer is on, -1 = none
    static HELD: Cell<i32> = const { Cell::new(-1) }; // the image that row normally shows, put aside while the copy is up
    static HELD_NAME: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; // its label, put aside too
    static STEP: Cell<i32> = const { Cell::new(0) };
    static NAME: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Only the desktop list takes it; a folder window lists rows of its own and keeps the normal cursor behaviour.
pub unsafe fn attach(list: HWND) {
    SetWindowSubclass(list, Some(list_proc), SUB, 0);
}

/// Takes the enlarged icon and the name off the screen: the icons were hidden, the rows were listed again, they moved.
pub fn cancel() {
    let list = ST.with_borrow(|st| st.list);
    unsafe { stop(list) };
}

/// The square a row's copy at `side` occupies: centered on the row's icon, its bottom edge on the icon's bottom, so it grows
/// upward out of the cell.
fn box_of(r: RECT, side: i32) -> (i32, i32, i32) {
    ((r.left + r.right) / 2 - side / 2, r.bottom - side, side)
}

unsafe fn row_at(list: HWND) -> i32 {
    let mut ht: LVHITTESTINFO = std::mem::zeroed();
    GetCursorPos(&mut ht.pt);
    ScreenToClient(list, &mut ht.pt);
    SendMessageW(list, LVM_HITTEST, 0, &mut ht as *mut _ as isize) as i32
}

/// The icon part of a row's box, in screen pixels.
unsafe fn icon_rect(list: HWND, item: i32) -> Option<RECT> {
    let mut r: RECT = std::mem::zeroed();
    r.left = 1; // LVIR_ICON
    if put(list, LVM_GETITEMRECT, item as usize, &mut r as *mut _ as isize) == 0 {
        return None;
    }
    let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
    ClientToScreen(list, &mut a);
    ClientToScreen(list, &mut b);
    (b.x > a.x && b.y > a.y).then(|| RECT { left: a.x, top: a.y, right: b.x, bottom: b.y })
}

/// The whole of a row's box — icon and name — in screen pixels.
unsafe fn bounds_of(list: HWND, item: i32) -> Option<RECT> {
    let mut r: RECT = std::mem::zeroed();
    r.left = 0; // LVIR_BOUNDS
    if put(list, LVM_GETITEMRECT, item as usize, &mut r as *mut _ as isize) == 0 {
        return None;
    }
    let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
    ClientToScreen(list, &mut a);
    ClientToScreen(list, &mut b);
    (b.x > a.x && b.y > a.y).then(|| RECT { left: a.x, top: a.y, right: b.x, bottom: b.y })
}

/// The top edge the copy and the name may use: the menu bar's bottom while the bar lies across the top of the screen, else the
/// top of the screen. The bar is a window above the desktop, so anything laid out behind it is simply not seen.
unsafe fn usable_top() -> i32 {
    let bar = FindWindowW(w("topbar").as_ptr(), ptr::null());
    if bar.is_null() {
        return 0;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(bar, &mut r) != 0
        && r.top <= 1
        && r.bottom > 1
        && r.left <= 1
        && r.right >= GetSystemMetrics(SM_CXSCREEN) - 1
    {
        return r.bottom;
    }
    0
}

unsafe fn il_size(list: isize) -> (i32, i32) {
    let (mut w, mut h) = (0, 0);
    if list != 0 {
        ImageList_GetIconSize(list as _, &mut w, &mut h);
    }
    (w, h)
}

/// Sets the row's icon and its name aside while remembering both, so the resting icon can go away under the copy and come
/// back when the pointer leaves: the copy is transparent around the drawing, and the label under it would read as part of it.
/// The name is not lost — it is in the tip above (or below) the copy. Returns the image that was there before.
unsafe fn hold_icon(list: HWND, item: i32) -> i32 {
    let mut g: LVITEMW = std::mem::zeroed();
    g.mask = LVIF_IMAGE;
    g.iItem = item;
    let prev = if put(list, LVM_GETITEMW, 0, &mut g as *mut _ as isize) == 0 { -1 } else { g.iImage };
    if prev < 0 {
        return -1;
    }
    let mut buf = [0u16; 260];
    let mut t: LVITEMW = std::mem::zeroed();
    t.iSubItem = 0;
    t.cchTextMax = buf.len() as i32;
    t.pszText = buf.as_mut_ptr();
    let n = put(list, LVM_GETITEMTEXTW, item as usize, &mut t as *mut _ as isize).max(0) as usize;
    HELD_NAME.with_borrow_mut(|s| {
        s.clear();
        s.push_str(&String::from_utf16_lossy(&buf[..n.min(buf.len())]));
    });
    let empty = w("");
    let mut s = g;
    s.mask = LVIF_IMAGE | LVIF_TEXT;
    s.iImage = -1;
    s.pszText = empty.as_ptr() as *mut u16;
    put(list, LVM_SETITEMW, 0, &mut s as *mut _ as isize);
    prev
}

/// Puts the resting icon and its name back on the row the copy was covering.
unsafe fn release_icon(list: HWND) {
    let (item, image) = (ITEM.get(), HELD.get());
    HELD.set(-1);
    if item < 0 || image < 0 || list.is_null() {
        return;
    }
    let name = HELD_NAME.with_borrow(|s| s.clone());
    HELD_NAME.with_borrow_mut(|s| s.clear());
    let text: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut s: LVITEMW = std::mem::zeroed();
    s.mask = LVIF_IMAGE | LVIF_TEXT;
    s.iItem = item;
    s.iImage = image;
    s.pszText = text.as_ptr() as *mut u16;
    put(list, LVM_SETITEMW, 0, &mut s as *mut _ as isize);
}

/// Draws `icon` at its own size into the top-left of the source sheet and measures where its pixels are: an application's
/// 256 px frame may hold its drawing in a corner, and only what is drawn may be scaled.
unsafe fn copy_in(icon: isize, w: i32, h: i32) -> bool {
    if icon == 0 || w <= 0 || h <= 0 {
        return false;
    }
    if SRC.get() == 0 {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SRC_SIDE,
                biHeight: -SRC_SIDE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = ptr::null_mut();
        let dib = CreateDIBSection(ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            return false;
        }
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            DeleteObject(dib as HGDIOBJ);
            return false;
        }
        SelectObject(dc, dib as HGDIOBJ);
        SRC.set(dc as isize);
        SRC_DIB.set(dib as isize);
        SRCBITS.set(bits as usize);
    }
    let (w, h) = (w.min(SRC_SIDE), h.min(SRC_SIDE));
    ptr::write_bytes(SRCBITS.get() as *mut u8, 0, (SRC_SIDE * SRC_SIDE * 4) as usize);
    DrawIconEx(SRC.get() as HDC, 0, 0, icon as HICON, w, h, 0, ptr::null_mut(), DI_NORMAL);
    // the drawn pixels: everything with a body, as an icon frame need not fill its sheet
    let bits = SRCBITS.get() as *const u8;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1, -1);
    for y in 0..h {
        for x in 0..w {
            if *bits.add(((y * SRC_SIDE + x) * 4 + 3) as usize) > 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < x0 || (x1 - x0 + 1) < 4 || (y1 - y0 + 1) < 4 {
        return false;
    }
    ART.set((x0, y0, x1 - x0 + 1, y1 - y0 + 1));
    true
}

/// The shell's 256 px list carries the same indices as the small one the desktop draws from, so the enlarged copy comes from
/// real artwork. The desktop's own image is the fallback.
unsafe fn artwork(index: i32) -> bool {
    if index < 0 {
        return false;
    }
    let jumbo = shell_il(SHIL_JUMBO);
    let (jw, jh) = il_size(jumbo);
    if jumbo != 0 && jw > 0 {
        let h = ImageList_GetIcon(jumbo as _, index, ILD_TRANSPARENT);
        if !h.is_null() {
            let ok = copy_in(h as isize, jw, jh);
            DestroyIcon(h);
            if ok {
                return true;
            }
        }
    }
    let small = desktop_icon(index);
    if small < 0 {
        return false;
    }
    let h = ImageList_GetIcon(DESK_IL.get() as _, small, ILD_TRANSPARENT);
    if h.is_null() {
        return false;
    }
    let (dw, dh) = il_size(DESK_IL.get());
    let ok = copy_in(h as isize, dw, dh);
    DestroyIcon(h);
    ok
}

/// `side` x `side` pixels of premultiplied alpha, top-down, cleared: GDI writes the icon's pixels into it with their alpha.
unsafe fn layer(side: i32) -> (isize, isize) {
    if DIB.get() != 0 {
        return (DIB.get(), MEMDC.get());
    }
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side, // top-down: row 0 is the top one, as UpdateLayeredWindow expects
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        },
        ..std::mem::zeroed()
    };
    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let dib = CreateDIBSection(ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if dib.is_null() || bits.is_null() {
        return (0, 0);
    }
    let mem = CreateCompatibleDC(ptr::null_mut());
    if mem.is_null() {
        DeleteObject(dib as HGDIOBJ);
        return (0, 0);
    }
    SelectObject(mem as HDC, dib as HGDIOBJ); // stays selected: UpdateLayeredWindow reads the bitmap this DC holds right now
    DIB.set(dib as isize);
    BITS.set(bits as usize);
    MEMDC.set(mem as isize);
    (dib as isize, mem as isize)
}

unsafe fn mag_window(list: HWND) -> HWND {
    if MAG.get() != 0 {
        return MAG.get() as HWND;
    }
    let inst = GetModuleHandleW(ptr::null());
    let class = w("RxDeskMag");
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(DefWindowProcW);
    wc.hInstance = inst;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    // owned by the desktop window: right above it and under every normal window, never topmost, no taskbar entry
    let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 1, 1, GetAncestor(list, GA_ROOT), ptr::null_mut(), inst, ptr::null());
    MAG.set(h as isize);
    h
}

/// Draws the artwork as an area-averaged copy, so a 256 px frame stands as a sharp 64 px picture rather than a nearest
/// resample of it. Both sheets hold premultiplied pixels, so averaging the channels unchanged is what keeps the edges clean.
unsafe fn scale(dst: *mut u8, stride: i32, dx: i32, dy: i32, dw: i32, dh: i32) {
    let (bx, by, bw, bh) = ART.get();
    let src = SRCBITS.get() as *const u8;
    for y in 0..dh {
        let sy0 = by + y * bh / dh;
        let sy1 = (by + (y + 1) * bh / dh).max(sy0 + 1);
        for x in 0..dw {
            let sx0 = bx + x * bw / dw;
            let sx1 = (bx + (x + 1) * bw / dw).max(sx0 + 1);
            let (mut a, mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for sy in sy0..sy1 {
                let row = (sy * SRC_SIDE) as usize * 4;
                for sx in sx0..sx1 {
                    let p = src.add(row + sx as usize * 4);
                    b += *p as u32;
                    g += *p.add(1) as u32;
                    r += *p.add(2) as u32;
                    a += *p.add(3) as u32;
                    n += 1;
                }
            }
            let n = n.max(1);
            let o = dst.add(((dy + y) * stride + dx + x) as usize * 4);
            *o = (b / n) as u8;
            *o.add(1) = (g / n) as u8;
            *o.add(2) = (r / n) as u8;
            *o.add(3) = (a / n) as u8;
        }
    }
}

/// One frame: the icon is drawn into the layer at `step / STEPS` of its size, its bottom edge on the row's icon bottom.
unsafe fn paint(list: HWND, step: i32) {
    let (x, y, side) = BOX.get();
    if side <= 0 || SRC.get() == 0 {
        return;
    }
    let (dib, mem) = layer(side);
    let mag = mag_window(list);
    if dib == 0 || mem == 0 || mag.is_null() {
        return;
    }
    let bits = BITS.get() as *mut u8;
    ptr::write_bytes(bits, 0, (side * side * 4) as usize); // transparent where the icon does not reach
    let (_, desk_h) = il_size(DESK_IL.get());
    let full = (desk_h.max(1) * 2).min(side); // the copy is twice the resting icon, never wider than its square
    let (_, _, bw, bh) = ART.get();
    let th = (full * step / STEPS).max(1);
    let tw = (bw * th / bh.max(1)).max(1);
    let (dx, dy) = ((side - tw) / 2, side - th);
    scale(bits, side, dx, dy, tw, th);
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let (pt, sz, src) = (POINT { x, y }, SIZE { cx: side, cy: side }, POINT { x: 0, y: 0 });
    ShowWindow(mag, SW_SHOWNOACTIVATE);
    UpdateLayeredWindow(mag, ptr::null_mut(), &pt, &sz, mem as HDC, &src, 0, &bf, ULW_ALPHA);
}

unsafe fn tip_window(list: HWND) -> HWND {
    if TIP.get() != 0 {
        return TIP.get() as HWND;
    }
    let inst = GetModuleHandleW(ptr::null());
    let class = w("RxDeskTip");
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(tip_proc);
    wc.hInstance = inst;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, class.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 1, 1, GetAncestor(list, GA_ROOT), ptr::null_mut(), inst, ptr::null());
    TIP.set(h as isize);
    h
}

/// The name in the bar's small popup: above the enlarged icon, or under it when the icon sits too close to the menu bar for
/// the name to fit above.
unsafe fn show_tip(list: HWND) {
    let name = NAME.with_borrow(|s| s.clone());
    let (x, y, side) = BOX.get();
    if name.is_empty() {
        return;
    }
    let tip = tip_window(list);
    if tip.is_null() {
        return;
    }
    let f = ui::font(ui::sc(12), 400, ui::ui_face());
    let dc = GetDC(tip);
    let old = SelectObject(dc, f as HGDIOBJ);
    let mut r = RECT { left: 0, top: 0, right: ui::sc(280), bottom: 0 };
    DrawTextW(dc, w(&name).as_ptr(), -1, &mut r, DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK);
    SelectObject(dc, old);
    ReleaseDC(tip, dc);
    DeleteObject(f as HGDIOBJ);
    let (tw, th) = (r.right + ui::sc(16), r.bottom + ui::sc(10));
    let screen = GetSystemMetrics(SM_CXSCREEN);
    let limit = usable_top() + ui::sc(2);
    let above = y - TIP_GAP - th;
    let top = if above >= limit { above } else { y + side + TIP_GAP };
    let left = (x + side / 2 - tw / 2).clamp(ui::sc(4), (screen - tw - ui::sc(4)).max(ui::sc(4)));
    let top = top.clamp(limit, (GetSystemMetrics(SM_CYSCREEN) - th - ui::sc(4)).max(limit));
    SetWindowRgn(tip, CreateRoundRectRgn(0, 0, tw + 1, th + 1, ui::sc(8), ui::sc(8)), 1);
    SetWindowPos(tip, ptr::null_mut(), left, top, tw, th, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
    InvalidateRect(tip, ptr::null(), 1);
}

unsafe fn hide_all() {
    for c in [MAG.get(), TIP.get()] {
        let h = c as HWND;
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

/// Drops the frame and the name, and forgets the row: the pointer is somewhere else.
unsafe fn stop(list: HWND) {
    if !list.is_null() {
        KillTimer(list, TICK);
    }
    release_icon(list);
    ITEM.set(-1);
    STEP.set(0);
    BOX.set((0, 0, 0));
    BOUNDS.set((0, 0, 0, 0));
    hide_all();
}

/// The pointer came onto `item`: take its icon and start growing.
unsafe fn start(list: HWND, item: i32) {
    stop(list);
    if !rustshell_common::style::desk_magnify() {
        return; // switched off in Settings (个性化 › 桌面图标放大): the icon and its label stay as they are
    }
    // a row a box has rolled up (or scrolled past) paints nothing: there is no icon there to grow
    if item >= 0 && desk::hidden(item as usize) {
        return;
    }
    let Some(r) = icon_rect(list, item) else { return };
    let index = ST.with_borrow(|st| st.rows.get(item as usize).map(|r| r.icon).unwrap_or(-1));
    if !artwork(index) {
        return;
    }
    NAME.with_borrow_mut(|s| *s = ST.with_borrow(|st| st.rows.get(item as usize).map(|r| shown_name(&r.name, true)).unwrap_or_default()));
    ITEM.set(item);
    STEP.set(1);
    let (x, y, side) = box_of(r, ((r.bottom - r.top) * 2).max(ui::sc(24)));
    BOX.set((x, y.max(usable_top()), side)); // an icon in the top row cannot grow into the menu bar: the copy moves down instead
    BOUNDS.set(bounds_of(list, item).map(|b| (b.left, b.top, b.right, b.bottom)).unwrap_or((0, 0, 0, 0)));
    HELD.set(hold_icon(list, item));
    paint(list, 1);
    SetTimer(list, TICK, TICK_MS, None);
}

unsafe extern "system" fn tip_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the pointer stays on the list while the name hangs over it (a top-row icon's name goes under the copy): a hit here would
    // take the pointer off the row, and the name would go away only to come back
    if m == WM_NCHITTEST {
        return HTTRANSPARENT as LRESULT;
    }
    if m != WM_PAINT {
        return DefWindowProcW(h, m, wp, lp);
    }
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    let pal = ui::pal();
    ui::fill(dc, r, pal.line, ui::sc(8));
    ui::fill(dc, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 }, pal.bg, ui::sc(8));
    let f = ui::font(ui::sc(12), 400, ui::ui_face());
    let old = SelectObject(dc, f as HGDIOBJ);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, pal.text);
    let mut tr = RECT { left: ui::sc(8), top: ui::sc(5), right: r.right - ui::sc(8), bottom: r.bottom - ui::sc(5) };
    NAME.with_borrow(|s| DrawTextW(dc, w(s).as_ptr(), -1, &mut tr, DT_LEFT | DT_NOPREFIX | DT_WORDBREAK));
    SelectObject(dc, old);
    DeleteObject(f as HGDIOBJ);
    EndPaint(h, &ps);
    0
}

unsafe extern "system" fn list_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    // a message that arrives from a nested dispatch (the shell pumping while an icon is fetched) is left alone
    if ST.with(|c| c.try_borrow().is_err()) {
        return DefSubclassProc(h, m, wp, lp);
    }
    match m {
        WM_MOUSEMOVE => {
            // the held row keeps the copy while the pointer stays anywhere in its cell: the name is hidden meanwhile, so asking
            // the list again would say "nothing here" halfway down the label and take the copy away under the pointer
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            let (l, t, r, b) = BOUNDS.get();
            let held = ITEM.get() >= 0 && pt.x >= l && pt.x < r && pt.y >= t && pt.y < b;
            if !held {
                let at = row_at(h);
                if at != ITEM.get() {
                    if at < 0 { stop(h) } else { start(h, at) }
                }
            }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
        }
        WM_MOUSELEAVE => stop(h),
        WM_TIMER if wp == TICK => {
            let s = STEP.get() + 1;
            STEP.set(s);
            if s >= STEPS {
                KillTimer(h, TICK);
                show_tip(h);
            }
            paint(h, s);
            return 0;
        }
        // anything that moves the pointer's row away or rewrites the rows under it
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_KEYDOWN | WM_KILLFOCUS | LVM_SETITEMCOUNT => stop(h),
        _ => {}
    }
    DefSubclassProc(h, m, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_sits_on_the_icon_and_grows_upward() {
        let r = RECT { left: 100, top: 200, right: 132, bottom: 232 }; // a 32 px icon
        assert_eq!(box_of(r, 64), (84, 168, 64)); // centered on 116, bottom edge kept at 232
        let (x, y, side) = box_of(r, 64);
        assert_eq!(x + side / 2, 116);
        assert_eq!(y + side, 232);
    }
}
