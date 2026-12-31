// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! shadow: the soft shade a floating bar casts on what lies under it. A layered window takes no system shadow, and the bar's
//! own plate is composed with its own alpha (see `glass`), so the shade cannot be painted into that frame either — it would have
//! to leave it, and a pixel of it outside the plate would still catch the mouse. So each bar gets a pane of its own: a few pixels
//! wider and taller than the bar, pinned just under it in the z-order, painted as a black stadium (the plate's own shape) with a
//! soft fade at its rim, and WS_EX_TRANSPARENT, so a click that lands on the shade goes through to whatever is behind it.
//! Only the macOS shape takes one: it is the look that floats 2 px off the screen's edge and so needs to read as lifted.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

const SIDE: i32 = 6; // how far the shade reaches either side of the bar, logical px
const BELOW: i32 = 10; // and how far below it
const DROP: f32 = 1.0; // the shade sits this much lower than the plate, as light comes from above
const FADE: f32 = 7.0; // how far out the shade fades, logical px
const TUCK: f32 = 2.0; // and how far it runs back under the plate, so no hairline of background shows between the two
const DARK: f32 = 0.42; // how dark it is at the plate's rim, at the depth Settings gives 100 %

/// One bar's shade pane, with the geometry and the sheet it was last painted with (both are re-made only when the size or the
/// depth changes).
struct Shade {
    bar: HWND,
    pane: HWND,
    at: (i32, i32),
    size: (i32, i32),
    dark: u8, // the depth the sheet was painted at (`style::plate_shadow`): re-made when Settings moves it
    dc: HDC,
    bmp: HBITMAP,
    shown: bool,
}
thread_local! {
    static SHADES: RefCell<Vec<Shade>> = const { RefCell::new(Vec::new()) };
}

/// Whether this bar takes a shade: the macOS shape, lying on the desktop rather than welded to the screen's edge, and a depth
/// Settings has not turned down to nothing.
fn wanted() -> bool {
    style().mac_like() && !vert() && !dock() && rustshell_common::style::plate_shadow() > 0
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn pane_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => 1, // the pane is handed its pixels by `UpdateLayeredWindow`, never painted
        _ => DefWindowProcW(h, m, w, l),
    }
}

unsafe fn make(wc_name: &[u16]) -> HWND {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Relaxed) {
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(pane_proc);
        wc.hInstance = GetModuleHandleW(null());
        wc.lpszClassName = wc_name.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassExW(&wc);
    }
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        wc_name.as_ptr(),
        wc_name.as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    )
}

/// Signed distance from (x, y) to the plate: a stadium `w × h` at (px, py), its ends semicircles of half its height.
fn dist(x: f32, y: f32, px: f32, py: f32, w: f32, h: f32) -> f32 {
    let r = h / 2.0;
    let qx = (x - (px + w / 2.0)).abs() - (w / 2.0 - r);
    let qy = (y - (py + h / 2.0)).abs();
    (qx.max(0.0).hypot(qy) + qx.max(qy).min(0.0)) - r
}

/// The shade's alpha at a pixel of the pane: full at the plate's rim and a squared falloff just outside it. The strength is
/// measured against the plate dropped by `DROP`, so more of the shade ends up below the bar. It also runs a couple of pixels
/// under the plate (`TUCK`): cut off exactly at the rim, the plate's own anti-aliased edge left a hairline of background
/// between the pill and its shade, and over a light window that hairline read as the shade standing off the bar.
fn alpha_at(x: i32, y: i32, plate: (f32, f32, f32, f32), dark: f32) -> u32 {
    let (px, py, pw, ph) = plate;
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let d = dist(fx, fy, px, py + DROP, pw, ph);
    let t = if d >= 0.0 { (1.0 - d / FADE).max(0.0) } else { (1.0 + d / TUCK).max(0.0) };
    (255.0 * dark * t * t) as u32
}

/// A sheet of this size holding the shade at `depth` percent of the tuned darkness: 32-bit top-down, black where it is dark
/// (black premultiplies to itself whatever the alpha), transparent under the plate.
unsafe fn sheet(w: i32, h: i32, depth: u8) -> (HDC, HBITMAP) {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down: row 0 is the top of the pane
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut std::ffi::c_void = null_mut();
    let bmp = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        return (null_mut(), null_mut());
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        DeleteObject(bmp as HGDIOBJ);
        return (null_mut(), null_mut());
    }
    SelectObject(dc, bmp as HGDIOBJ);
    // the plate inside the pane: `SIDE` of air either side, none above, `BELOW` below
    let plate = (sc(SIDE) as f32, 0.0, (w - 2 * sc(SIDE)) as f32, (h - sc(BELOW)) as f32);
    let dark = DARK * (depth as f32 / 100.0);
    let at = bits as *mut u32;
    for y in 0..h {
        for x in 0..w {
            let a = alpha_at(x, y, plate, dark);
            *at.add((y * w + x) as usize) = a << 24;
        }
    }
    (dc, bmp)
}

unsafe fn hide(s: &mut Shade) {
    if s.shown {
        ShowWindow(s.pane, SW_HIDE);
        s.shown = false;
    }
}

/// Keeps the bar's shade under it: same place, same width, and shown or hidden with the bar. Called from the bar's paint, so it
/// follows every move — the slide of the auto-hide, a display change, a style change.
pub(crate) unsafe fn follow(bar: HWND) {
    let on = wanted() && IsWindowVisible(bar) != 0;
    SHADES.with(|v| {
        let mut v = v.borrow_mut();
        let i = match v.iter().position(|s| s.bar == bar) {
            Some(i) => i,
            None => {
                if !on {
                    return; // no pane yet and none wanted: nothing to do, and nothing to leak
                }
                let pane = make(&wz("rustshell-shadow"));
                if pane.is_null() {
                    return;
                }
                v.push(Shade { bar, pane, at: (0, 0), size: (0, 0), dark: 0, dc: null_mut(), bmp: null_mut(), shown: false });
                v.len() - 1
            }
        };
        let s = &mut v[i];
        if !on {
            hide(s);
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(bar, &mut r);
        let (side, below) = (sc(SIDE), sc(BELOW));
        let (w, h) = (r.right - r.left + 2 * side, r.bottom - r.top + below);
        let at = (r.left - side, r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        // the depth Settings gives the shade; a move of it re-makes the sheet, so the bar and the desktop boxes stay in step
        let dark = rustshell_common::style::plate_shadow();
        if s.size != (w, h) || s.dark != dark {
            // re-made per size and per depth, not per frame: this runs on every paint
            if !s.bmp.is_null() {
                DeleteObject(s.bmp as HGDIOBJ);
                s.bmp = null_mut();
            }
            if !s.dc.is_null() {
                DeleteDC(s.dc);
                s.dc = null_mut();
            }
            let (dc, bmp) = sheet(w, h, dark);
            if bmp.is_null() {
                return;
            }
            s.dc = dc;
            s.bmp = bmp;
            s.size = (w, h);
            s.dark = dark;
            s.at = (i32::MIN, i32::MIN); // the new sheet has to be handed over
        }
        if s.shown && s.at == at {
            // nothing moved, but the z-order still has to be claimed again: the blur pane re-inserts itself under the bar on
            // its own every step, and a shade that only sits there until it moves ends up underneath it — smeared by DWM's
            // frost into the pale band that read as the shade standing off the bar
            SetWindowPos(s.pane, bar, at.0, at.1, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            return;
        }
        let screen = GetDC(null_mut());
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let pos = POINT { x: at.0, y: at.1 };
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        UpdateLayeredWindow(s.pane, screen, &pos, &size, s.dc, &src, 0, &blend, ULW_ALPHA);
        ReleaseDC(null_mut(), screen);
        // directly under the bar in the z-order: both are TOPMOST, so nothing else comes between them
        SetWindowPos(s.pane, bar, at.0, at.1, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        s.at = at;
        s.shown = true;
    });
}

/// Forgets a bar that is going away, so the vector and its sheets do not grow as bars come and go.
pub(crate) unsafe fn drop_bar(bar: HWND) {
    SHADES.with(|v| {
        let mut v = v.borrow_mut();
        if let Some(i) = v.iter().position(|s| s.bar == bar) {
            let s = v.remove(i);
            DestroyWindow(s.pane);
            if !s.bmp.is_null() {
                DeleteObject(s.bmp as HGDIOBJ);
            }
            if !s.dc.is_null() {
                DeleteDC(s.dc);
            }
        }
    });
}
