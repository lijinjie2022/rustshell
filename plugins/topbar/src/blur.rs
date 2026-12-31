// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
// blur: the frosted glass behind a bar. The bar itself is composed with its own alpha (glass.rs) and handed to the window
// manager per pixel, so the window manager cannot blur what is behind it. So each bar gets a second, plain window pinned
// just under it in the z-order and told, through the undocumented SetWindowCompositionAttribute, to blur whatever is behind
// it. The bar's plate then lies over that blurred backdrop: that is what makes the top bar frosted instead of merely
// see-through. Settings → 外观 → 任务栏毛玻璃 turns it on and off (style::glass(), default on).
//
// Two things had to be true before Windows 10 22H2 would blur anything at all, and both were measured on this machine
// (2026-12-31): the window's DWM frame must be stretched over its whole surface with DwmExtendFrameIntoClientArea(-1) —
// an accent policy paints the *frame*, and a window without one takes the policy and draws nothing — and the policy must be
// re-sent after the window is moved. With neither, the call still returns success and the pixels never change.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use rustshell_common::style::glass;
use windows_sys::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows_sys::Win32::UI::Controls::MARGINS;

const WCA_ACCENT_POLICY: i32 = 19; // SetWindowCompositionAttribute: ACCENT_POLICY
const ACCENT_ENABLE_BLURBEHIND: i32 = 3;

/// The accent policy `SetWindowCompositionAttribute` takes: what to do with the window's backdrop, in which colours.
#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    gradient: u32,
    animation: i32,
}
#[repr(C)]
struct WcaData {
    attrib: i32,
    data: *mut AccentPolicy,
    size: usize,
}
type SetWca = unsafe extern "system" fn(HWND, *mut WcaData) -> i32;

/// One bar's backing pane, with the geometry last handed to it (re-sent only when it changes: this runs every frame).
struct Pane {
    bar: HWND,
    pane: HWND,
    last: RECT,
    rad: i32,
    shown: bool,
}
thread_local! {
    static PANES: RefCell<Vec<Pane>> = RefCell::new(Vec::new());
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn pane_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => 1, // never paint: the pane is only there to be blurred
        _ => DefWindowProcW(h, m, w, l),
    }
}

/// `user32!SetWindowCompositionAttribute` is undocumented and not in any import library, so it is looked up by name. Only
/// called when a pane is made, which happens once per bar.
fn set_wca() -> Option<SetWca> {
    unsafe {
        let u = GetModuleHandleW(wz("user32.dll").as_ptr());
        if u.is_null() {
            return None;
        }
        let p = GetProcAddress(u, b"SetWindowCompositionAttribute\0".as_ptr());
        p.map(|p| std::mem::transmute::<_, SetWca>(p))
    }
}

unsafe fn make_pane(wc_name: &[u16]) -> HWND {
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
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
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
    );
    if h.is_null() {
        return h;
    }
    accent(h);
    h
}

/// Asks the window manager to blur whatever is behind that window. Re-applied whenever the pane moves: the composition
/// attribute belongs to the window's frame and some builds drop it when the window is restyled. The frame is first stretched
/// over the whole window (`DwmExtendFrameIntoClientArea(-1)`), because an accent policy only paints the *frame* of a window:
/// without it the policy is accepted and does nothing.
unsafe fn accent(h: HWND) {
    let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    DwmExtendFrameIntoClientArea(h, &m);
    let Some(f) = set_wca() else { return };
    let mut pol = AccentPolicy { state: ACCENT_ENABLE_BLURBEHIND, flags: 0, gradient: 0, animation: 0 };
    let mut d = WcaData { attrib: WCA_ACCENT_POLICY, data: &mut pol, size: size_of::<AccentPolicy>() };
    f(h, &mut d);
}

/// Puts the pane back under its bar: same rect, same rounded region as the bar, shown or hidden with it.
pub(crate) unsafe fn follow(bar: HWND) {
    let on = glass() && IsWindowVisible(bar) != 0;
    let name = wz("rustshell-blur");
    PANES.with(|v| {
        let mut v = v.borrow_mut();
        let i = match v.iter().position(|p| p.bar == bar) {
            Some(i) => i,
            None => {
                if !on {
                    return; // no pane yet and none wanted: nothing to do, and nothing to leak
                }
                let pane = make_pane(&name);
                if pane.is_null() {
                    return;
                }
                v.push(Pane { bar, pane, last: zeroed(), rad: 0, shown: false });
                v.len() - 1
            }
        };
        let e = &mut v[i];
        if !on {
            if e.shown {
                ShowWindow(e.pane, SW_HIDE);
                e.shown = false;
            }
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(bar, &mut r);
        // the dock is a pill, and so are the macOS bar's two ends: its plate is shaped by its alpha, so the pane behind it has
        // to take the same round region, or square corners would show through the bar's rounded ones
        let rad = if dock() || (style().mac_like() && !vert()) { r.bottom - r.top } else { 0 };
        let same = e.shown && e.rad == rad && r.left == e.last.left && r.top == e.last.top && r.right == e.last.right && r.bottom == e.last.bottom;
        if same {
            return;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let rgn = if rad > 0 { CreateRoundRectRgn(0, 0, w + 1, h + 1, rad, rad) } else { null_mut() };
        SetWindowRgn(e.pane, rgn, 0);
        // directly under the bar in the z-order, and shifted with it: both are TOPMOST, so nothing else comes between them
        SetWindowPos(e.pane, bar, r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        accent(e.pane);
        e.last = r;
        e.rad = rad;
        e.shown = true;
    });
}

/// Forgets a bar that is going away, so the vector does not grow as bars come and go.
pub(crate) unsafe fn drop_bar(bar: HWND) {
    PANES.with(|v| {
        let mut v = v.borrow_mut();
        if let Some(i) = v.iter().position(|p| p.bar == bar) {
            let p = v.remove(i);
            DestroyWindow(p.pane);
        }
    });
}
