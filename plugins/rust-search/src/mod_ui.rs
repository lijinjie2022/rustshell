// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Windows drawn by mods: `window "Calculator" 300 460 { col([...]) }` declares one, `show("Calculator")` opens it,
//! `on_click "7" { ... }` says what a button does. The mod only describes the content as a tree of rows, columns,
//! labels, fields and buttons; this file lays it out and paints it in the RustShell style, and it all runs on the
//! launcher's own thread (a block runs on a worker, so `show` only leaves a request and posts `WM_MODUI`).
//!
//! The content block runs again on every draw and after every click, so a window always shows what the mod's own
//! state (its data file) says: the simplest calculator is `field(load("expr", ""))` plus `on_click` handlers.
use super::*;
use rhai::Dynamic;
use rustshell_common::tf;
use script::{Script, WinDef};
use std::sync::{Arc, Mutex};

pub const WM_MODUI: u32 = WM_APP + 31; // from a worker thread: a mod asked for a window

enum Req {
    Show(String),  // the window title; the mod is whichever one declares it
    Close(String),
}

static Q: Mutex<Vec<Req>> = Mutex::new(Vec::new());

pub fn request(_mod_name: &str, title: &str) {
    push(Req::Show(title.to_string()));
}

pub fn request_close(_mod_name: &str, title: &str) {
    push(Req::Close(title.to_string()));
}

fn push(r: Req) {
    let h = mods_rt::main();
    Q.lock().unwrap().push(r);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_MODUI, 0, 0) };
    }
}

/// Handles the requests left by `show` / `hide`: on the launcher's thread, so a window can be created here.
pub unsafe fn pump() {
    let reqs: Vec<Req> = std::mem::take(&mut *Q.lock().unwrap());
    for r in reqs {
        match r {
            Req::Show(t) => open(&t),
            Req::Close(t) => close(&t),
        }
    }
}

/// Mods were loaded again (a file was edited): their windows close, so a reopened one draws the new script.
pub unsafe fn close_all() {
    let all: Vec<HWND> = uw(|u| u.iter().map(|x| x.hwnd as HWND).collect());
    for h in all {
        DestroyWindow(h);
    }
}

// ---------------------------------------------------------------- the content tree

#[derive(Clone)]
struct Node {
    kind: String,
    text: String,
    tone: String,
    h: i32,
    kids: Vec<Node>,
}

fn node_of(v: Dynamic) -> Option<Node> {
    let m = v.try_cast::<rhai::Map>()?;
    let get = |k: &str| m.get(k).map(|x| x.to_string()).unwrap_or_default();
    let kind = get("kind");
    if kind.is_empty() {
        return None;
    }
    let h = m.get("h").and_then(|x| x.clone().try_cast::<i64>()).unwrap_or(0) as i32;
    let kids = m.get("kids").and_then(|x| x.clone().try_cast::<rhai::Array>()).unwrap_or_default().into_iter().filter_map(node_of).collect();
    Some(Node { kind, text: get("text"), tone: get("tone"), h, kids })
}

const PAD: i32 = 14;
const GAP: i32 = 8;
const LABEL_H: i32 = 32;
const FIELD_H: i32 = 58;
const BUTTON_H: i32 = 46;

const L_LABEL: u8 = 0;
const L_BUTTON: u8 = 1;
const L_FIELD: u8 = 2;

struct Leaf {
    r: RECT,
    kind: u8,
    text: String,
    tone: String,
}

struct Ui {
    hwnd: isize,
    sc: Arc<Script>,
    def: WinDef,
    scale: f32,
    f_body: isize,
    f_button: isize,
    f_small: isize,
    leaves: Vec<Leaf>,
    err: String,
    hover: usize,
    down: usize,
}

thread_local!(static U: RefCell<Vec<Ui>> = RefCell::new(Vec::new()));
fn uw<R>(f: impl FnOnce(&mut Vec<Ui>) -> R) -> R {
    U.with(|u| f(&mut u.borrow_mut()))
}

fn is_flex(n: &Node) -> bool {
    n.kind == "row" || n.kind == "col" || n.kind == "wide"
}

fn nat(n: &Node, s: f32) -> i32 {
    let p = |v: i32| (v as f32 * s).round() as i32;
    match n.kind.as_str() {
        "label" => p(LABEL_H),
        "field" => p(FIELD_H),
        "button" => p(BUTTON_H),
        "space" => p(n.h.max(2)),
        _ => 0,
    }
}

/// Columns share their height between the rows they hold, rows share their width between what they hold; a fixed
/// height (`space 20`) and the leaves' own heights keep their size.
fn layout(n: &Node, x: i32, y: i32, w: i32, h: i32, s: f32, out: &mut Vec<Leaf>) {
    let gap = (GAP as f32 * s).round() as i32;
    match n.kind.as_str() {
        "col" => {
            let k = n.kids.len() as i32;
            if k == 0 {
                return;
            }
            let fixed: i32 = n.kids.iter().filter(|c| !is_flex(c)).map(|c| nat(c, s)).sum();
            let flex = n.kids.iter().filter(|c| is_flex(c)).count() as i32;
            let each = if flex > 0 { ((h - fixed - gap * (k - 1)) / flex).max(0) } else { 0 };
            let mut yy = y;
            for c in &n.kids {
                let ch = if is_flex(c) { each } else { nat(c, s) };
                layout(c, x, yy, w, ch, s, out);
                yy += ch + gap;
            }
        }
        "row" => {
            let k = n.kids.len() as i32;
            if k == 0 {
                return;
            }
            // `wide(n, x)` takes n shares of the width, everything else one, so a word and a long value can share a row
            let share = |c: &Node| if c.kind == "wide" { c.h.max(1) } else { 1 };
            let total: i32 = n.kids.iter().map(share).sum();
            let room = (w - gap * (k - 1)).max(0);
            let mut xx = x;
            for c in &n.kids {
                let cw = (room as i64 * share(c) as i64 / total.max(1) as i64) as i32;
                layout(c, xx, y, cw, h, s, out);
                xx += cw + gap;
            }
        }
        "wide" => {
            if let Some(c) = n.kids.first() {
                layout(c, x, y, w, h, s, out);
            }
        }
        "label" => out.push(Leaf { r: RECT { left: x, top: y, right: x + w, bottom: y + h }, kind: L_LABEL, text: n.text.clone(), tone: n.tone.clone() }),
        "field" => out.push(Leaf { r: RECT { left: x, top: y, right: x + w, bottom: y + h }, kind: L_FIELD, text: n.text.clone(), tone: n.tone.clone() }),
        "button" => out.push(Leaf { r: RECT { left: x, top: y, right: x + w, bottom: y + h }, kind: L_BUTTON, text: n.text.clone(), tone: n.tone.clone() }),
        _ => {}
    }
}

// ---------------------------------------------------------------- the windows

/// The loaded mod that declares a window with this title: `show("Calculator")` only names the window.
fn script_of(title: &str) -> Option<Arc<Script>> {
    st(|s| s.scripts.iter().filter_map(|x| x.2.clone()).find(|x| x.windows.iter().any(|w| w.title == title)))
}

/// Whether some loaded mod declares that window — what `--show` checks before it falls back to a command of that name.
pub fn has_window(title: &str) -> bool {
    script_of(title).is_some()
}

unsafe fn open(title: &str) {
    // already up: bring it forward, redrawn from the mod's current state
    if let Some(h) = uw(|u| u.iter().find(|x| x.def.title == title).map(|x| x.hwnd)) {
        let h = h as HWND;
        ShowWindow(h, SW_RESTORE);
        build(h);
        InvalidateRect(h, null(), 0);
        rustshell_common::fg::force(h);
        return;
    }
    let Some(sc) = script_of(title) else { return };
    let Some(def) = sc.windows.iter().find(|w| w.title == title).cloned() else {
        note(&format!("there is no window \"{title}\" in any loaded mod (a `window \"{title}\" w h {{ ... }}` block declares one)"), MB_ICONERROR);
        return;
    };
    static CLASS: std::sync::Once = std::sync::Once::new();
    let cls = wide("rs_modui");
    CLASS.call_once(|| {
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(proc_),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
        });
    });
    let scale = st(|s| s.scale);
    let (lw, lh) = if def.w >= 80 && def.h >= 60 { (def.w, def.h) } else { (320, 280) };
    let (lw, lh) = ((lw as f32 * scale) as i32, (lh as f32 * scale) as i32);
    // the mod asks for the client area; the caption and the frame are Windows' own
    let mut rc = RECT { left: 0, top: 0, right: lw, bottom: lh };
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    AdjustWindowRectEx(&mut rc, style, 0, 0);
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    let wa = mi.rcWork;
    let wt = wide(&def.title);
    let hw = CreateWindowExW(
        WS_EX_APPWINDOW,
        cls.as_ptr(),
        wt.as_ptr(),
        style,
        wa.left + (wa.right - wa.left - w) / 2,
        wa.top + (wa.bottom - wa.top - h) / 2,
        w,
        h,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hw.is_null() {
        return;
    }
    uw(|u| {
        u.push(Ui {
            hwnd: hw as isize,
            sc,
            def,
            scale,
            f_body: 0,
            f_button: 0,
            f_small: 0,
            leaves: vec![],
            err: String::new(),
            hover: 0,
            down: 0,
        })
    });
    restyle(hw);
    ShowWindow(hw, SW_SHOW);
    build(hw);
    rustshell_common::fg::force(hw);
}

unsafe fn close(title: &str) {
    if let Some(h) = uw(|u| u.iter().find(|x| x.def.title == title).map(|x| x.hwnd)) {
        DestroyWindow(h as HWND);
    }
}

unsafe fn restyle(h: HWND) {
    let scale = uw(|u| u.iter().find(|x| x.hwnd == h as isize).map(|x| x.scale)).unwrap_or(1.0);
    let font = |px: i32, weight: i32, face: &str| CreateFontW(-((px as f32 * scale).round() as i32), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, CLEARTYPE_QUALITY as _, 0, wide(face).as_ptr()) as isize;
    let face = ui_face();
    let (body, button, small) = (font(19, 500, face), font(16, 500, face), font(12, 400, face));
    uw(|u| {
        if let Some(x) = u.iter_mut().find(|x| x.hwnd == h as isize) {
            for f in [x.f_body, x.f_button, x.f_small] {
                if f != 0 {
                    DeleteObject(f as _);
                }
            }
            (x.f_body, x.f_button, x.f_small) = (body, button, small);
        }
    });
    let (round, dark, border) = (if style().square() { 1i32 } else { 2i32 }, !style().light() as i32, rgb(c_border()) as i32);
    DwmSetWindowAttribute(h, 33, &round as *const _ as _, 4);
    DwmSetWindowAttribute(h, 20, &dark as *const _ as _, 4);
    DwmSetWindowAttribute(h, 34, &border as *const _ as _, 4);
}

/// Runs the content block again and lays it out for the current size: after every click and every resize.
unsafe fn build(h: HWND) {
    let Some((sc, def, scale)) = uw(|u| u.iter().find(|x| x.hwnd == h as isize).map(|x| (x.sc.clone(), x.def.clone(), x.scale))) else { return };
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    let (leaves, err) = match sc.call(&def.body, ()) {
        Ok(v) => match node_of(v) {
            Some(n) => {
                let pad = (PAD as f32 * scale).round() as i32;
                let mut out = vec![];
                layout(&n, pad, pad, (rc.right - pad * 2).max(0), (rc.bottom - pad * 2).max(0), scale, &mut out);
                (out, String::new())
            }
            None => (vec![], tf!("окно: содержимое — col([ ... ])", "window: the content must be col([ ... ]) or another node", ja: "ウィンドウ: 中身は col([ ... ]) など", pt: "janela: o conteúdo deve ser col([ ... ])", zh: "窗口：内容要用 col([ ... ]) 之类的节点").to_string()),
        },
        Err(e) => (vec![], e),
    };
    uw(|u| {
        if let Some(x) = u.iter_mut().find(|x| x.hwnd == h as isize) {
            (x.leaves, x.err, x.hover, x.down) = (leaves, err, 0, 0);
        }
    });
}

fn shade(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == rustshell_common::style::msg() {
        rustshell_common::style::reload(); // style or language switched
        restyle(h);
        build(h);
        InvalidateRect(h, null(), 0);
        return 0;
    }
    let at = |lp: LPARAM| ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(h);
            0
        }
        WM_SIZE => {
            build(h);
            InvalidateRect(h, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = at(lp);
            let i = uw(|u| u.iter().find(|x| x.hwnd == h as isize).map(|u| hit(u, x, y)).unwrap_or(0));
            let old = uw(|u| u.iter_mut().find(|x| x.hwnd == h as isize).map(|u| std::mem::replace(&mut u.hover, i)).unwrap_or(i));
            if old != i {
                InvalidateRect(h, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = at(lp);
            uw(|u| {
                if let Some(u) = u.iter_mut().find(|x| x.hwnd == h as isize) {
                    u.down = hit(u, x, y);
                }
            });
            SetCapture(h);
            InvalidateRect(h, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let (x, y) = at(lp);
            let (down, i) = uw(|u| u.iter().find(|x| x.hwnd == h as isize).map(|u| (u.down, hit(u, x, y))).unwrap_or((0, i32::MAX as usize)));
            uw(|u| {
                if let Some(u) = u.iter_mut().find(|x| x.hwnd == h as isize) {
                    u.down = 0;
                }
            });
            if down != 0 && down == i {
                fire(h, down - 1);
            }
            InvalidateRect(h, null(), 0);
            0
        }
        // the numeric keypad, Enter and Backspace: a calculator is used with the keypad, not only with the mouse
        WM_KEYDOWN => {
            let vk = wp as u32 & 0xffff;
            // with NumLock on a keypad key also sends its character: let WM_CHAR do it, or a digit counts twice
            let twice = matches!(vk, 0x60..=0x6F) && (GetKeyState(VK_NUMLOCK as i32) & 1) != 0;
            match key_text(vk) {
                Some(t) if !twice => match leaf_of(h, t) {
                    Some(i) => {
                        fire(h, i - 1);
                        InvalidateRect(h, null(), 0);
                        0
                    }
                    None => DefWindowProcW(h, m, wp, lp),
                },
                _ => DefWindowProcW(h, m, wp, lp),
            }
        }
        // typing goes to the button with that text, so a mod's calculator can be used from the keyboard too
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp as u32) {
                if !c.is_control() {
                    let t = c.to_string();
                    // the plain keys of a keyboard, for the glyphs a calculator's buttons are written with
                    let i = leaf_of(h, &t).or_else(|| match c {
                        '*' => leaf_of(h, "×"),
                        '/' => leaf_of(h, "÷"),
                        '-' => leaf_of(h, "−"),
                        // a hex digit is written in capitals, and "E" is not "e"
                        _ if c.is_alphabetic() => leaf_of(h, &c.to_uppercase().to_string()).or_else(|| leaf_of(h, &c.to_lowercase().to_string())),
                        _ => None,
                    });
                    if let Some(i) = i {
                        fire(h, i - 1);
                        InvalidateRect(h, null(), 0);
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            uw(|u| {
                if let Some(x) = u.iter_mut().find(|x| x.hwnd == h as isize) {
                    for f in [x.f_body, x.f_button, x.f_small] {
                        if f != 0 {
                            DeleteObject(f as _);
                        }
                    }
                }
                u.retain(|x| x.hwnd != h as isize);
            });
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

/// The button whose text is `t`, as `hit` numbers them (1-based); the keyboard finds a button this way.
fn leaf_of(h: HWND, t: &str) -> Option<usize> {
    uw(|u| {
        u.iter()
            .find(|x| x.hwnd == h as isize)
            .and_then(|u| u.leaves.iter().position(|l| l.kind == L_BUTTON && l.text == t))
            .map(|i| i + 1)
    })
}

/// The button text a key stands for: the keypad a calculator is typed on, and Enter / Backspace / Delete.
fn key_text(vk: u32) -> Option<&'static str> {
    Some(match vk {
        0x60..=0x69 => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"][(vk - 0x60) as usize],
        0x6A => "×",  // multiply
        0x6B => "+",  // add
        0x6C => ".",  // separator
        0x6D => "−",  // subtract
        0x6E => ".",  // decimal
        0x6F => "÷",  // divide
        0x0D => "=",  // Enter: a calculator's equals
        0x08 => "←",  // Backspace: rub out one character
        0x2E => "AC", // Delete: clear the entry
        _ => return None,
    })
}

fn hit(u: &Ui, x: i32, y: i32) -> usize {
    u.leaves
        .iter()
        .position(|l| l.kind == L_BUTTON && x >= l.r.left && x < l.r.right && y >= l.r.top && y < l.r.bottom)
        .map(|i| i + 1)
        .unwrap_or(0)
}

/// A click on `leaf`: the mod's `on_click` block for that button's text, then the window is built again.
unsafe fn fire(h: HWND, leaf: usize) {
    let Some((sc, text)) = uw(|u| u.iter().find(|x| x.hwnd == h as isize).and_then(|u| u.leaves.get(leaf).map(|l| (u.sc.clone(), l.text.clone())))) else { return };
    let Some((_, f)) = sc.clicks.iter().find(|(id, _)| *id == text).cloned() else { return };
    if let Err(e) = sc.call(&f, ()) {
        note(&tf!("Ошибка в моде: {e}", "Mod error: {e}", ja: "MOD のエラー: {e}", pt: "Erro no mod: {e}", zh: "模组错误：{e}"), MB_ICONERROR);
    }
    build(h);
}

unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc0 = BeginPaint(h, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    let (w, ht) = (rc.right.max(1), rc.bottom.max(1));
    let dc = CreateCompatibleDC(dc0);
    let bmp = CreateCompatibleBitmap(dc0, w, ht);
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);
    fill(dc, 0, 0, w, ht, c_bg());
    let mut g: *mut GpGraphics = null_mut();
    GdipCreateFromHDC(dc, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    uw(|u| {
        if let Some(x) = u.iter().find(|x| x.hwnd == h as isize) {
            draw(dc, g, x, w);
        }
    });
    GdipDeleteGraphics(g);
    BitBlt(dc0, 0, 0, w, ht, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(h, &ps);
}

unsafe fn draw(dc: HDC, g: *mut GpGraphics, u: &Ui, width: i32) {
    let s = u.scale;
    let pad = |v: i32| (v as f32 * s).round() as i32;
    if !u.err.is_empty() {
        let r = RECT { left: pad(PAD), top: pad(PAD), right: (width - pad(PAD)).max(pad(PAD) + 1), bottom: width.max(1000) };
        text(dc, u.f_small, c_dim(), r, &u.err, DT_LEFT | DT_WORDBREAK);
        return;
    }
    for (i, l) in u.leaves.iter().enumerate() {
        let (hover, down) = (i + 1 == u.hover, i + 1 == u.down);
        let (x, y, w, h) = (l.r.left, l.r.top, l.r.right - l.r.left, l.r.bottom - l.r.top);
        match l.kind {
            L_BUTTON => {
                // a digit, a function and the highlighted base are shaded apart, the way the Windows calculator does
                let (base_bg, base_fg) = match l.tone.as_str() {
                    "fn" => (shade(c_bg(), c_text(), 0.05), c_text()),
                    "num" => (shade(c_bg(), c_text(), 0.24), c_text()),
                    "accent" => (c_accent(), c_bg()),
                    _ => (shade(c_bg(), c_text(), 0.13), c_text()),
                };
                let (bg, fg, font) = if down {
                    (shade(c_accent(), c_bg(), 0.22), c_bg(), u.f_button)
                } else if hover {
                    (c_accent(), c_bg(), u.f_button)
                } else {
                    (base_bg, base_fg, u.f_button)
                };
                round_rect(g, x as f32, y as f32, w as f32, h as f32, 7.0 * s, bg);
                // DrawTextW with an empty string in a right-aligned box takes the launcher down, so empty writes nothing
                if !l.text.is_empty() {
                    text(dc, font, fg, RECT { left: x, top: y + (h - pad(22)) / 2, right: x + w, bottom: y + h }, &l.text, DT_CENTER | DT_SINGLELINE);
                }
            }
            L_FIELD => {
                round_rect(g, x as f32, y as f32, w as f32, h as f32, 7.0 * s, shade(c_bg(), c_text(), 0.06));
                let r = RECT { left: x + pad(14), top: y + (h - pad(26)) / 2, right: x + w - pad(14), bottom: y + h };
                if !l.text.is_empty() {
                    text(dc, u.f_body, c_text(), r, &l.text, DT_RIGHT | DT_SINGLELINE);
                }
            }
            _ => {
                // a label: plain and left, or `label(text, "right")` for a value that lines up on the right edge
                if !l.text.is_empty() {
                    let (align, font, fg) = if l.tone == "right" { (DT_RIGHT, u.f_button, c_text()) } else { (DT_LEFT, u.f_body, c_text()) };
                    let r = RECT { left: x, top: y + (h - pad(22)) / 2, right: x + w, bottom: y + h };
                    text(dc, font, fg, r, &l.text, align | DT_SINGLELINE);
                }
            }
        }
    }
}
