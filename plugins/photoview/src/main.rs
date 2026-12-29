#![windows_subsystem = "windows"]
// photoview [picture]   Fast picture viewer (WIC decoder, GDI window). The other pictures of the folder are one key away.
// Left/Right, Space, Backspace, PgUp/PgDn: previous / next    Home/End: first / last    wheel: zoom    drag: pan
// double click, F: fit <-> 100%    1: 100%    Del: to the Recycle Bin    Esc: close
// H / V: flip left-right / top-down    [ / ]: turn a quarter of a right angle to the left / right    R: back to the file
// C: copy    W: set as desktop background
// right click: the same actions as a menu
// toolbar: the same actions as buttons; a plate under the button the pointer rests on says what it does and its key, and the
// status line under the picture says what the last action did, and otherwise the format, size, resolution and place in the
// folder of the picture shown
// the two arrows that walk the folder sit at the left and right edges of the picture, half way down, where the hand already is:
// a plate deep enough to read on a photograph of any colour, and a plate beside it saying what it does
// shortcuts: files sorted by plain case-insensitive name (no "2 before 10" ordering), only the shown picture is decoded
// (no preloading of neighbours), downscaling is GDI halftone; upgrade if browsing 40 MP photos feels slow.
mod decode;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::{
        HiDpi::GetDpiForSystem,
        Input::KeyboardAndMouse::*,
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, FOF_ALLOWUNDO, FO_DELETE, HDROP, SHFileOperationW, SHFILEOPSTRUCTW},
        WindowsAndMessaging::*,
    },
};

/// Clipboard formats: CF_DIB (8) is the picture itself, CF_HDROP (15) the file, so a paste into Word and a paste into a folder
/// both do the expected thing. Named here rather than imported: they are the same numbers everywhere.
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;

pub const EXTS: [&str; 11] = ["jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif"];
const WM_IMG: u32 = WM_APP + 1; // lparam = Box<(u32, Result<Img, String>)>
const TOAST_TIMER: usize = 1; // clears the line that says what the last action did
const WM_MOUSELEAVE_MSG: u32 = 0x02A3; // windows-sys has TME_LEAVE but not the message it produces
const MENU_FLIP_H: usize = 1;
const MENU_FLIP_V: usize = 2;
const MENU_RESET: usize = 3;
const MENU_COPY: usize = 4;
const MENU_WALLPAPER: usize = 5;
const MENU_DELETE: usize = 6;
const MENU_ROT_L: usize = 7; // a quarter of a right angle to the left, per press
const MENU_ROT_R: usize = 8;
/// Actions the toolbar offers that the menu does not: walking the folder and zooming.
const CMD_PREV: usize = 10;
const CMD_NEXT: usize = 11;
const CMD_ZOOM_OUT: usize = 12;
const CMD_ZOOM_IN: usize = 13;
const CMD_FIT: usize = 14;
const CMD_ONE: usize = 15;

/// The toolbar, left to right; `None` is a separator between groups. Walking the folder is not here: those two arrows sit at the
/// edges of the picture itself (see `sides`). The pictures are Segoe Fluent Icons (the same code points in Segoe MDL2 Assets on
/// Windows 10), except the two flip arrows, which come from Segoe UI Symbol: the icon font has no vertical one, and a pair has to
/// match.
const TOOLBAR: [Option<(usize, &str)>; 15] = [
    Some((CMD_ZOOM_OUT, "\u{E71F}")),
    Some((CMD_ZOOM_IN, "\u{E8A3}")),
    Some((CMD_FIT, "\u{E92C}")),
    Some((CMD_ONE, "1:1")),
    None,
    Some((MENU_FLIP_H, "\u{2B0C}")),
    Some((MENU_FLIP_V, "\u{2B0D}")),
    Some((MENU_ROT_L, "\u{21BA}")),
    Some((MENU_ROT_R, "\u{21BB}")),
    Some((MENU_RESET, "\u{E81C}")),
    None,
    Some((MENU_COPY, "\u{E8C8}")),
    Some((MENU_WALLPAPER, "\u{E790}")),
    None,
    Some((MENU_DELETE, "\u{E74D}")),
];

static GEN: AtomicU32 = AtomicU32::new(0); // newest load; older decodes that finish late are dropped

#[derive(Default)]
struct App {
    files: Vec<PathBuf>,
    idx: usize,
    img: Option<decode::Img>,
    orig: Option<decode::Img>, // the file's own pixels; every flip and turn is made from these, never from the last one
    fsh: bool,                 // shown mirrored left to right
    fsv: bool,                 // shown mirrored top to bottom
    rot: i32,                  // degrees turned to the left, in steps of 45: 0..315
    note: String,
    zoom: Option<f64>, // None = fit
    off: (f64, f64),
    drag: Option<(i32, i32)>,
    font: isize,
    small: isize,     // the status line
    label: isize,     // the "1:1" button, which is a word rather than a glyph
    icon: isize,      // Segoe Fluent Icons / MDL2, for the toolbar
    chev: isize,      // the same font a size up, for the two arrows at the edges of the picture
    sym: isize,       // Segoe UI Symbol, for the two flip arrows
    dpi: i32,
    hover: Option<usize>, // the toolbar button under the pointer
    tracking: bool,       // a WM_MOUSELEAVE is on its way, so hover can be cleared
    flipped: bool,        // the pixels on screen no longer match the file (a copy or the wallpaper has to follow the screen)
    toast: String,        // what the last action did, shown in the status line for a moment
}
thread_local! { static APP: RefCell<App> = RefCell::new(App::default()) }

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn is_pic(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The colour of the picture field, and of what lies behind a picture with transparent parts: the style's own background, so the
/// chrome and the canvas never disagree about which theme is on.
fn field() -> u32 {
    rustshell_common::style::pal().bg
}

/// A style colour as the bytes GDI wants (blue, green, red).
fn bgr(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn open(hwnd: HWND, path: &Path) {
    let Some(dir) = path.parent() else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_pic(p)).collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let idx = files.iter().position(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())).unwrap_or_else(|| {
        files.insert(0, path.to_path_buf());
        0
    });
    APP.with_borrow_mut(|a| (a.files, a.idx) = (files, idx));
    load(hwnd);
}

fn load(hwnd: HWND) {
    let Some(path) = APP.with_borrow_mut(|a| {
        // a new picture starts the way the file is: no flipping, no turning, and nothing left of the last one
        (a.zoom, a.off, a.flipped) = (None, (0.0, 0.0), false);
        (a.orig, a.fsh, a.fsv, a.rot) = (None, false, false, 0);
        a.note = "...".into();
        a.files.get(a.idx).cloned()
    }) else {
        return;
    };
    let g = GEN.fetch_add(1, Relaxed) + 1;
    let h = hwnd as isize;
    std::thread::spawn(move || {
        decode::com_init();
        let r = decode::decode(&path.to_string_lossy(), bgr(field())).map_err(|e| e.message());
        unsafe { PostMessageW(h as HWND, WM_IMG, 0, Box::into_raw(Box::new((g, r))) as isize) };
    });
    unsafe { InvalidateRect(hwnd, null(), 0) };
    title(hwnd);
}

fn go(hwnd: HWND, to: impl FnOnce(usize, usize) -> usize) {
    let moved = APP.with_borrow_mut(|a| {
        let n = to(a.idx, a.files.len());
        (!a.files.is_empty() && n != a.idx).then(|| a.idx = n).is_some()
    });
    if moved {
        load(hwnd);
    }
}

/// (scale, x, y) of the picture inside a picture area of `area`: centred, then moved by the user's panning.
fn view(a: &App, area: RECT) -> Option<(f64, f64, f64)> {
    let i = a.img.as_ref()?;
    let (aw, ah) = ((area.right - area.left) as f64, (area.bottom - area.top) as f64);
    let z = a.zoom.unwrap_or_else(|| (aw / i.w as f64).min(ah / i.h as f64).min(1.0));
    Some((z, area.left as f64 + (aw - i.w as f64 * z) / 2.0 + a.off.0, area.top as f64 + (ah - i.h as f64 * z) / 2.0 + a.off.1))
}

/// Height of the toolbar and of the status line.
fn bars(a: &App) -> (i32, i32) {
    let u = (a.dpi / 96).max(1);
    (44 * u, 26 * u)
}

/// The client area the picture is drawn in: between the toolbar and the status line.
fn picture(a: &App, cw: i32, ch: i32) -> RECT {
    let (tb, sb) = bars(a);
    RECT { left: 0, top: tb, right: cw, bottom: (ch - sb).max(tb) }
}

/// The toolbar buttons, and the x of each separator, for a window `cw` wide. A window too narrow for the last buttons shows
/// the first ones only, rather than overlapping them.
fn layout(a: &App, cw: i32) -> (Vec<(usize, RECT)>, Vec<i32>) {
    let u = (a.dpi / 96).max(1);
    let (tb, _) = bars(a);
    let (pad, gap, h) = (8 * u, 6 * u, 32 * u);
    let mut x = pad;
    let mut out = Vec::new();
    let mut seps = Vec::new();
    for e in TOOLBAR {
        match e {
            None => {
                if !out.is_empty() && x + 1 + gap + pad * 2 < cw {
                    x += gap;
                    seps.push(x);
                    x += gap + 1;
                }
            }
            Some((id, s)) => {
                let w = if s.chars().count() > 1 { 42 * u } else { 32 * u };
                if x + w + pad > cw {
                    break;
                }
                out.push((id, RECT { left: x, top: (tb - h) / 2, right: x + w, bottom: (tb - h) / 2 + h }));
                x += w;
            }
        }
    }
    (out, seps)
}

fn hit(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    layout(a, cw).0.into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(id, _)| id)
}

/// The two arrows that walk the folder, at the left and right edges of the picture and half way down it: a click there is where
/// the eye and the hand already are, and the toolbar is a trip to the top of the window. Sized so a 40 px button still holds the
/// 32 px toolbar's glyph with room around it.
fn sides(a: &App, cw: i32, ch: i32) -> [(usize, RECT); 2] {
    let u = (a.dpi / 96).max(1);
    let area = picture(a, cw, ch);
    let (d, m) = (40 * u, 12 * u);
    let y = area.top + ((area.bottom - area.top - d) / 2).max(0);
    [
        (CMD_PREV, RECT { left: m, top: y, right: m + d, bottom: y + d }),
        (CMD_NEXT, RECT { left: (cw - m - d).max(m), top: y, right: (cw - m).max(m + d), bottom: y + d }),
    ]
}

/// The arrow under the pointer, if the pointer is on the picture at all: over the picture a click pans, so the arrows have to be
/// found before the drag starts.
fn side_hit(a: &App, cw: i32, ch: i32, x: i32, y: i32) -> Option<usize> {
    let area = picture(a, cw, ch);
    if y < area.top || y >= area.bottom {
        return None;
    }
    sides(a, cw, ch).into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(id, _)| id)
}

/// Whether a button does anything now: there is nothing to flip, copy or zoom without a picture, and nothing before the first
/// picture or after the last one.
fn enabled(a: &App, id: usize) -> bool {
    match id {
        CMD_PREV => a.idx > 0,
        CMD_NEXT => a.idx + 1 < a.files.len(),
        MENU_DELETE => !a.files.is_empty(),
        _ => a.img.is_some(),
    }
}

/// What a button does, said in the status line while the pointer is on it: the toolbar is icons only, and no tooltip control is
/// worth adding for a dozen buttons.
fn hint(id: usize) -> String {
    match id {
        CMD_PREV => rustshell_common::t!("Предыдущее фото  ←", "Previous picture  ←", ja: "前の画像  ←", pt: "Imagem anterior  ←", zh: "上一张  ←"),
        CMD_NEXT => rustshell_common::t!("Следующее фото  →", "Next picture  →", ja: "次の画像  →", pt: "Próxima imagem  →", zh: "下一张  →"),
        CMD_ZOOM_OUT => rustshell_common::t!("Уменьшить  −", "Zoom out  −", ja: "縮小  −", pt: "Diminuir  −", zh: "缩小  −"),
        CMD_ZOOM_IN => rustshell_common::t!("Увеличить  +", "Zoom in  +", ja: "拡大  +", pt: "Aumentar  +", zh: "放大  +"),
        CMD_FIT => rustshell_common::t!("По размеру окна  F", "Fit to the window  F", ja: "ウィンドウに合わせる  F", pt: "Ajustar à janela  F", zh: "适应窗口  F"),
        CMD_ONE => rustshell_common::t!("Настоящий размер  1", "Actual size  1", ja: "実際のサイズ  1", pt: "Tamanho real  1", zh: "原始大小  1"),
        MENU_FLIP_H => rustshell_common::t!("Отразить слева направо  H", "Flip left to right  H", ja: "左右に反転  H", pt: "Inverter da esquerda para a direita  H", zh: "左右翻转  H"),
        MENU_FLIP_V => rustshell_common::t!("Отразить сверху вниз  V", "Flip top to bottom  V", ja: "上下に反転  V", pt: "Inverter de cima para baixo  V", zh: "上下翻转  V"),
        MENU_RESET => rustshell_common::t!("Как в файле  R", "Back to the file  R", ja: "ファイルのまま  R", pt: "Como no arquivo  R", zh: "恢复原图  R"),
        MENU_ROT_L => rustshell_common::t!("Повернуть влево на 45°  [", "Turn left 45°  [", ja: "左へ 45° 回す  [", pt: "Girar 45° à esquerda  [", zh: "向左转 45°  ["),
        MENU_ROT_R => rustshell_common::t!("Повернуть вправо на 45°  ]", "Turn right 45°  ]", ja: "右へ 45° 回す  ]", pt: "Girar 45° à direita  ]", zh: "向右转 45°  ]"),
        MENU_COPY => rustshell_common::t!("Копировать  C", "Copy to clipboard  C", ja: "クリップボードにコピー  C", pt: "Copiar  C", zh: "复制到剪贴板  C"),
        MENU_WALLPAPER => rustshell_common::t!("На рабочий стол  W", "Set as desktop background  W", ja: "デスクトップの背景に設定  W", pt: "Definir como plano de fundo  W", zh: "设为桌面背景  W"),
        MENU_DELETE => rustshell_common::t!("В корзину  Del", "Delete  Del", ja: "ごみ箱へ  Del", pt: "Excluir  Del", zh: "删除到回收站  Del"),
        _ => "",
    }
    .into()
}

fn human(n: u64) -> String {
    const K: f64 = 1024.0;
    let n = n as f64;
    if n < K {
        format!("{n:.0} B")
    } else if n < K * K {
        format!("{:.1} KB", n / K)
    } else {
        format!("{:.1} MB", n / K / K)
    }
}

/// The status line: at the left what this picture is (format, size, resolution, and whether it is shown turned over — the file
/// is untouched), at the right where it stands in the folder and the zoom it is shown at.
fn status(a: &App, cw: i32, ch: i32) -> (String, String) {
    let Some(p) = a.files.get(a.idx) else { return (a.note.clone(), String::new()) };
    let fmt = p.extension().map(|e| e.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    let bytes = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut left = format!("{fmt}  ·  {}", human(bytes));
    // the file's own size, not the canvas a turn has grown it into: what the picture is beats what the window holds
    if let Some(i) = a.orig.as_ref().or(a.img.as_ref()) {
        left.push_str(&format!("  ·  {} × {}", i.w, i.h));
    }
    if a.flipped {
        left.push_str("  ·  ");
        left.push_str(&turned_note(a));
        left.push_str("  ·  ");
        left.push_str(rustshell_common::t!("файл не изменён", "file untouched", ja: "ファイルはそのまま", pt: "arquivo intacto", zh: "文件未改动"));
    }
    let zoom = view(a, picture(a, cw, ch)).map_or(String::new(), |(z, _, _)| format!("{:.0}%", z * 100.0));
    let right = format!("{}/{}  ·  {zoom}", a.idx + 1, a.files.len());
    (left, right)
}


/// The caption: which picture, where it stands in the folder. Format, size and resolution belong to the status line, which is
/// where a viewer keeps them, and where they do not need room in the taskbar.
fn title(hwnd: HWND) {
    let t = APP.with_borrow(|a| match a.files.get(a.idx) {
        Some(p) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{name}  ({}/{})  - {}", a.idx + 1, a.files.len(), rustshell_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器"))
        }
        _ => rustshell_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器").into(),
    });
    unsafe { SetWindowTextW(hwnd, wide(&t).as_ptr()) };
}

/// Fills `r` in `c`.
fn fill_rect(dc: HDC, r: RECT, c: u32) {
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b as _);
    }
}

/// GDI+ has to be started once before a plate can be drawn with it: without that `GdipCreateFromHDC` fails and every rounded plate
/// here quietly falls back to a square one. Started on the first plate drawn; the process takes it down with itself.
fn gdiplus() -> bool {
    static ON: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    match ON.load(Relaxed) {
        0 => {
            use windows_sys::Win32::Graphics::GdiPlus::*;
            let input = GdiplusStartupInput { GdiplusVersion: 1, ..unsafe { std::mem::zeroed() } };
            let mut token: usize = 0;
            let ok = unsafe { GdiplusStartup(&mut token, &input, null_mut()) } == 0;
            ON.store(if ok { 1 } else { 2 }, Relaxed);
            ok
        }
        1 => true,
        _ => false,
    }
}

/// Fills `r` in `c` with its corners rounded by `rad` (a corner diameter), anti-aliased through GDI+ — the same plate the rest of
/// the shell draws under a button. A square style gets square corners, and a GDI+ that will not start gets a plain one.
fn fill_round(dc: HDC, r: RECT, c: u32, rad: i32) {
    fill_round_a(dc, r, c, rad, 255)
}

/// The same plate at `alpha` of 255: solid where the picture behind it must not show, part see-through where a plate lies over a
/// photograph and has to read on whatever colour happens to be under it.
fn fill_round_a(dc: HDC, r: RECT, c: u32, rad: i32, alpha: u8) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let rad = if rustshell_common::style::style().square() { 0 } else { rad };
    let (wd, ht) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if wd <= 0.0 || ht <= 0.0 {
        return;
    }
    unsafe {
        let mut g: *mut GpGraphics = null_mut();
        if rad <= 0 || !gdiplus() || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
            fill_rect(dc, r, c);
            return;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): straight edges stay crisp
        let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(wd).min(ht));
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + wd - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + wd - d, y + ht - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + ht - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut br: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill((alpha as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
        GdipFillPath(g, br as *mut GpBrush, path);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeletePath(path);
        GdipDeleteGraphics(g);
    }
}


unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, cw, ch);
        let old = SelectObject(mem, bmp);
        let p = rustshell_common::style::pal();
        let u = APP.with_borrow(|a| (a.dpi / 96).max(1));
        let (tb, sb) = APP.with_borrow(|a| bars(a));
        let area = APP.with_borrow(|a| picture(a, cw, ch));
        fill_rect(mem, rc, field());

        // the picture, clipped to its own area so a zoomed one does not run under the toolbar or the status line
        APP.with_borrow(|a| {
            if let (Some(i), Some((z, x, y))) = (&a.img, view(a, area)) {
                let saved = SaveDC(mem);
                IntersectClipRect(mem, area.left, area.top, area.right, area.bottom);
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: i.w, biHeight: -i.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                SetStretchBltMode(mem, if z < 1.0 { HALFTONE } else { COLORONCOLOR } as _);
                SetBrushOrgEx(mem, 0, 0, null_mut());
                StretchDIBits(mem, x as i32, y as i32, (i.w as f64 * z).round() as i32, (i.h as f64 * z).round() as i32, 0, 0, i.w, i.h, i.bgra.as_ptr() as _, &bi, DIB_RGB_COLORS, SRCCOPY);
                RestoreDC(mem, saved);
            } else {
                SelectObject(mem, a.font as _);
                SetBkMode(mem, TRANSPARENT as _);
                SetTextColor(mem, p.dim);
                let mut r = area;
                let t = wide(if a.files.is_empty() { rustshell_common::t!("Откройте фото этой программой или перетащите его сюда", "Open a picture with this program, or drop one here", ja: "このプログラムで画像を開くか、ここにドロップしてください", pt: "Abra uma imagem com este programa ou solte uma aqui", zh: "用它打开一张图片，或把图片拖到这里") } else { &a.note });
                DrawTextW(mem, t.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        });

        // the toolbar: a strip of its own above the picture, one plate under the button the pointer is on
        fill_rect(mem, RECT { left: 0, top: 0, right: cw, bottom: tb }, p.bg);
        fill_rect(mem, RECT { left: 0, top: tb - 1, right: cw, bottom: tb }, p.line);
        let (buttons, seps) = APP.with_borrow(|a| layout(a, cw));
        for x in seps {
            fill_rect(mem, RECT { left: x, top: tb / 2 - 9 * u, right: x + 1, bottom: tb / 2 + 9 * u }, p.line);
        }
        let hover = APP.with_borrow(|a| a.hover);

        // the two arrows that walk the folder, at the edges of the picture: a round plate over the picture, see-through enough to
        // leave the photograph alone while the pointer is elsewhere (40 percent), a good deal more solid under the pointer (70), and
        // a hairline of the frame colour around it so it reads on a picture of any colour. Nothing to walk to means the plate stays
        // but fades back
        for (id, r) in APP.with_borrow(|a| sides(a, cw, ch)) {
            let on = APP.with_borrow(|a| enabled(a, id));
            let hot = on && hover == Some(id);
            let ring = RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 };
            // a corner diameter of the whole side, not half of it: that is what makes the plate round rather than a rounded square
            let rad = r.bottom - r.top;
            let (fill, edge) = if !on { (60, 60) } else if hot { (179, 140) } else { (102, 80) };
            fill_round_a(mem, ring, p.line, rad, edge);
            fill_round_a(mem, r, p.active, rad, fill);
            let Some(s) = TOOLBAR.iter().flatten().find(|(i, _)| *i == id).map(|(_, s)| *s)
                .or_else(|| match id { CMD_PREV => Some("\u{E76B}"), CMD_NEXT => Some("\u{E76C}"), _ => None })
            else {
                continue;
            };
            SelectObject(mem, APP.with_borrow(|a| a.chev) as _);
            SetBkMode(mem, TRANSPARENT as _);
            SetTextColor(mem, if on { p.text } else { p.dim });
            let mut t = r;
            let w = wide(s);
            DrawTextW(mem, w.as_ptr(), -1, &mut t, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }

        SetBkMode(mem, TRANSPARENT as _);
        for &(id, r) in &buttons {
            let on = APP.with_borrow(|a| enabled(a, id));
            if on && hover == Some(id) {
                fill_round(mem, r, p.hover, 7 * u);
            }
            let Some(s) = TOOLBAR.iter().flatten().find(|(i, _)| *i == id).map(|(_, s)| *s) else { continue };
            // one character is a glyph: from the icon font above the private-use area, from the symbol font below it. The byte
            // length would call every icon a label, since a code point above U+07FF takes three bytes
            let (f, c) = match (s.chars().count() > 1, s.chars().next().unwrap_or(' ') as u32) {
                (true, _) => (APP.with_borrow(|a| a.label), if on { p.text } else { p.dim }),
                (false, cp) if cp >= 0xE000 => (APP.with_borrow(|a| a.icon), if on { p.text } else { p.dim }),
                _ => (APP.with_borrow(|a| a.sym), if on { p.text } else { p.dim }),
            };
            SelectObject(mem, f as _);
            SetTextColor(mem, c);
            let mut t = r;
            let w = wide(s);
            DrawTextW(mem, w.as_ptr(), -1, &mut t, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }

        // the status line: what the last action did, or what this picture is — and at the right where it stands in the folder with
        // its zoom. What a button does is said on the button itself, so it is not repeated here
        let (left, right) = APP.with_borrow(|a| status(a, cw, ch));
        let toast = APP.with_borrow(|a| a.toast.clone());
        let (text, color) = if toast.is_empty() { (left, p.dim) } else { (toast, p.accent) };
        fill_rect(mem, RECT { left: 0, top: ch - sb, right: cw, bottom: ch }, p.bg);
        fill_rect(mem, RECT { left: 0, top: ch - sb, right: cw, bottom: ch - sb + 1 }, p.line);
        SelectObject(mem, APP.with_borrow(|a| a.small) as _);
        SetBkMode(mem, TRANSPARENT as _);
        let pad = 12 * u;
        let mut rr = RECT { left: cw / 2, top: ch - sb, right: cw - pad, bottom: ch };
        SetTextColor(mem, p.dim);
        let w = wide(&right);
        DrawTextW(mem, w.as_ptr(), -1, &mut rr, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let mut lr = RECT { left: pad, top: ch - sb, right: cw / 2 - pad, bottom: ch };
        SetTextColor(mem, color);
        let w = wide(&text);
        DrawTextW(mem, w.as_ptr(), -1, &mut lr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

        // the hint: a plate beside the button the pointer is on, saying what it does and the key that does the same. The toolbar
        // is icons only, so a control that cannot speak for itself is a control nobody uses. A toolbar button's plate hangs under
        // the toolbar; one of the two arrows has its plate just inside itself, at the height it sits at
        let anchors = APP.with_borrow(|a| sides(a, cw, ch));
        let anchor = hover.and_then(|id| {
            if let Some(r) = buttons.iter().find(|(i, _)| *i == id).map(|(_, r)| *r) {
                return Some((id, r, true));
            }
            anchors.into_iter().find(|(i, _)| *i == id).map(|(_, r)| (id, r, false))
        });
        if let Some((id, b, above)) = anchor {
            let h = hint(id);
            if !h.is_empty() {
                let w = wide(&h);
                let mut sz: SIZE = std::mem::zeroed();
                SelectObject(mem, APP.with_borrow(|a| a.label) as _);
                GetTextExtentPoint32W(mem, w.as_ptr(), w.len() as i32 - 1, &mut sz);
                let (ph, ip) = (24 * u, 11 * u); // the plate, and the room its text keeps at either end
                let pw = sz.cx + ip * 2;
                let (x, y) = if above {
                    ((b.left + (b.right - b.left - pw) / 2).clamp(8 * u, (cw - pw - 8 * u).max(8 * u)), tb + 6 * u)
                } else if b.left < cw / 2 {
                    // the left arrow: its plate to the right of it, so it never covers the arrow itself
                    (b.right + 8 * u, b.top + (b.bottom - b.top - ph) / 2)
                } else {
                    (b.left - 8 * u - pw, b.top + (b.bottom - b.top - ph) / 2)
                };
                let tip = RECT { left: x, top: y, right: x + pw, bottom: y + ph };
                let frame = RECT { left: tip.left - 1, top: tip.top - 1, right: tip.right + 1, bottom: tip.bottom + 1 };
                fill_round(mem, frame, p.line, 7 * u); // a line around it, so it reads against a picture of any colour
                fill_round(mem, tip, p.active, 6 * u); // a step deeper than the hover plate, which is under it at the same time
                let mut t = tip;
                SetTextColor(mem, p.text);
                DrawTextW(mem, w.as_ptr(), -1, &mut t, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        }

        BitBlt(dc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }
}

/// Moves the current file to the Recycle Bin (Explorer asks first) and shows the next picture.
fn delete_current(hwnd: HWND) {
    let Some(p) = APP.with_borrow(|a| a.files.get(a.idx).cloned()) else { return };
    let mut from = wide(&p.to_string_lossy());
    from.push(0); // the list ends with a double NUL
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    (op.hwnd, op.wFunc, op.pFrom, op.fFlags) = (hwnd, FO_DELETE, from.as_ptr(), FOF_ALLOWUNDO as u16);
    if unsafe { SHFileOperationW(&mut op) } == 0 && op.fAnyOperationsAborted == 0 {
        APP.with_borrow_mut(|a| {
            a.files.remove(a.idx);
            a.idx = a.idx.min(a.files.len().saturating_sub(1));
            a.img = None;
        });
        load(hwnd);
    }
}

/// Says what just happened, over the picture, for a moment: these actions have no other feedback (a copy makes no sound, a
/// wallpaper change is hidden behind this window).
fn toast(hwnd: HWND, s: &str) {
    APP.with_borrow_mut(|a| a.toast = s.to_string());
    unsafe { SetTimer(hwnd, TOAST_TIMER, 1800, None) };
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

/// Mirrors `i` in place. Rows are swapped whole top-to-bottom, and a row is rebuilt through one scratch row, so a phone photo of
/// 12 MP costs milliseconds rather than a decode.
fn mirror(i: &mut decode::Img, side: bool, up: bool) {
    let (w, h) = (i.w as usize, i.h as usize);
    if side {
        let mut row = vec![0u8; w * 4];
        for y in 0..h {
            let px = &mut i.bgra[y * w * 4..(y + 1) * w * 4];
            for x in 0..w {
                let s = (w - 1 - x) * 4;
                row[x * 4..x * 4 + 4].copy_from_slice(&px[s..s + 4]);
            }
            px.copy_from_slice(&row);
        }
    }
    if up {
        for y in 0..h / 2 {
            let (top, rest) = i.bgra.split_at_mut((y + 1) * w * 4);
            let t = &mut top[y * w * 4..];
            let b = (h - 1 - y) * w * 4 - (y + 1) * w * 4;
            t.swap_with_slice(&mut rest[b..b + w * 4]);
        }
    }
}

/// Puts the picture on screen the way the user has turned it: the file's pixels, mirrored and then rotated, always from the file
/// itself rather than from the last version on screen, so eight quarter turns do not soften it and the canvas does not creep
/// outwards one turn at a time.
fn bake(a: &mut App) {
    let Some(src) = a.orig.as_ref() else { return };
    let mut img = src.clone();
    if a.fsh || a.fsv {
        mirror(&mut img, a.fsh, a.fsv);
    }
    if a.rot % 360 != 0 {
        img = turned(&img, a.rot as f64, bgr(field()));
    }
    a.flipped = a.fsh || a.fsv || a.rot % 360 != 0;
    a.img = Some(img);
}

/// `src` turned `deg` degrees to the left (counter-clockwise on screen), in a canvas large enough to hold it, with what falls
/// outside the old picture filled in `bg`. Quarter turns move whole pixels and lose nothing; every other angle is resampled
/// bilinearly, and near an edge the missing part counts as `bg`, so the cut is smooth against the canvas instead of jagged.
fn turned(src: &decode::Img, deg: f64, bg: [u8; 3]) -> decode::Img {
    let (w, h) = (src.w as usize, src.h as usize);
    let (sin, cos) = deg.to_radians().sin_cos();
    let q = (((deg as i32 % 360) + 360) % 360) / 90; // 1 = a quarter to the left, when the angle is a quarter turn
    let exact = (deg as i32) % 90 == 0;
    // a quarter turn asks for the two sides swapped outright: a cosine of 6e-17 would otherwise round 480 up to 481 and the
    // canvas would hold a row and a column of nothing
    let (nw, nh) = if exact {
        match q {
            1 | 3 => (h, w),
            _ => (w, h),
        }
    } else {
        (((w as f64 * cos).abs() + (h as f64 * sin).abs()).ceil() as usize, ((w as f64 * sin).abs() + (h as f64 * cos).abs()).ceil() as usize)
    };
    let mut out = vec![0u8; nw * nh * 4];
    let (cx, cy, ncx, ncy) = (w as f64 / 2.0, h as f64 / 2.0, nw as f64 / 2.0, nh as f64 / 2.0);
    for y in 0..nh {
        for x in 0..nw {
            let o = (y * nw + x) * 4;
            if exact {
                let (sx, sy) = match q {
                    1 => (w - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    3 => (y, h - 1 - x),
                    _ => (x, y),
                };
                out[o..o + 4].copy_from_slice(&src.bgra[(sy * w + sx) * 4..(sy * w + sx) * 4 + 4]);
                continue;
            }
            // the source point of this destination pixel: the rotation undone, in coordinates whose origin is the centre
            let (dx, dy) = (x as f64 + 0.5 - ncx, y as f64 + 0.5 - ncy);
            let (u, v) = (cos * dx + sin * dy + cx - 0.5, -sin * dx + cos * dy + cy - 0.5);
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let at = |ix: f64, iy: f64, c: usize| -> f64 {
                if ix < 0.0 || iy < 0.0 || ix >= w as f64 || iy >= h as f64 {
                    bg[c] as f64
                } else {
                    src.bgra[((iy as usize) * w + ix as usize) * 4 + c] as f64
                }
            };
            for c in 0..3 {
                let top = at(x0, y0, c) * (1.0 - fx) + at(x0 + 1.0, y0, c) * fx;
                let bottom = at(x0, y0 + 1.0, c) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0, c) * fx;
                out[o + c] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    decode::Img { w: nw as i32, h: nh as i32, bgra: out }
}

/// What has been done to the picture on screen, word for word, for the status line: an empty string when it stands as the file
/// has it. A turn is named by the shorter way round — 315° to the left is 45° to the right, which is how a person says it.
fn turned_note(a: &App) -> String {
    let mut parts: Vec<String> = Vec::new();
    let r = a.rot % 360;
    if r != 0 {
        let (deg, right) = if r > 180 { (360 - r, true) } else { (r, false) };
        let word = if right { rustshell_common::t!("Вправо", "To the right", ja: "右へ", pt: "Para a direita", zh: "向右") } else { rustshell_common::t!("Влево", "To the left", ja: "左へ", pt: "Para a esquerda", zh: "向左") };
        parts.push(format!("{word} {deg}°"));
    }
    if a.fsh {
        parts.push(rustshell_common::t!("Отражено слева направо", "Mirrored left to right", ja: "左右に反転", pt: "Invertido na horizontal", zh: "已左右翻转").into());
    }
    if a.fsv {
        parts.push(rustshell_common::t!("Отражено сверху вниз", "Mirrored top to bottom", ja: "上下に反転", pt: "Invertido na vertical", zh: "已上下翻转").into());
    }
    parts.join("  ·  ")
}

/// The picture on screen as the bytes of a 32-bit BMP's body: a BITMAPINFOHEADER and then the rows bottom-up. This is exactly
/// what CF_DIB takes, and a BMP file is the same bytes behind a 14-byte file header.
fn dib(a: &App) -> Option<Vec<u8>> {
    let i = a.img.as_ref()?;
    let (w, h, stride) = (i.w as u32, i.h as u32, i.w as usize * 4);
    let mut v = Vec::with_capacity(40 + stride * h as usize);
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(w as i32).to_le_bytes());
    v.extend_from_slice(&(h as i32).to_le_bytes()); // positive: rows go bottom-up, as a DIB wants them
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    v.extend_from_slice(&((stride * h as usize) as u32).to_le_bytes());
    v.extend_from_slice(&[0u8; 16]); // pixels per metre, palette: none of them used
    for y in (0..h as usize).rev() {
        v.extend_from_slice(&i.bgra[y * stride..(y + 1) * stride]);
    }
    Some(v)
}

/// One block of clipboard memory holding `bytes`, or null: the clipboard owns it once SetClipboardData accepts it.
unsafe fn clip_block(bytes: &[u8]) -> *mut core::ffi::c_void {
    unsafe {
        let m = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if m.is_null() {
            return null_mut();
        }
        let p = GlobalLock(m) as *mut u8;
        if p.is_null() {
            GlobalFree(m);
            return null_mut();
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(m);
        m
    }
}

/// Puts the picture on screen on the clipboard twice: as a picture, and as the file it came from.
unsafe fn copy(hwnd: HWND) -> bool {
    let Some(bytes) = APP.with_borrow(dib) else { return false };
    let Some(path) = APP.with_borrow(|a| a.files.get(a.idx).cloned()) else { return false };
    if unsafe { OpenClipboard(hwnd) } == 0 {
        return false;
    }
    unsafe { EmptyClipboard() };
    // CF_HDROP: DROPFILES (20 bytes) and then the path, wide, ending with two NULs
    let mut drop = Vec::with_capacity(20 + (path.as_os_str().len() + 2) * 2);
    drop.extend_from_slice(&20u32.to_le_bytes()); // where the file list starts
    drop.extend_from_slice(&[0u8; 12]); // drop point and fNC: the paste target decides
    drop.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for u in path.to_string_lossy().encode_utf16() {
        drop.extend_from_slice(&u.to_le_bytes());
    }
    drop.extend_from_slice(&[0u8; 4]); // the list ends with a double NUL
    let mut ok = false;
    unsafe {
        let a = clip_block(&bytes);
        if !a.is_null() && !SetClipboardData(CF_DIB, a).is_null() {
            ok = true;
        }
        let b = clip_block(&drop);
        if !b.is_null() && !SetClipboardData(CF_HDROP, b).is_null() {
            ok = true;
        }
        CloseClipboard();
    }
    ok
}

/// Writes the picture on screen out as a BMP file: a flipped picture exists only in memory, and the wallpaper takes a path.
fn write_bmp(a: &App, to: &Path) -> bool {
    let Some(body) = dib(a) else { return false };
    let mut f = Vec::with_capacity(14 + body.len());
    f.extend_from_slice(b"BM");
    f.extend_from_slice(&((14 + body.len()) as u32).to_le_bytes());
    f.extend_from_slice(&[0u8; 4]);
    f.extend_from_slice(&54u32.to_le_bytes()); // where the pixels start
    f.extend_from_slice(&body);
    if let Some(dir) = to.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(to, &f).is_ok()
}

/// Hands a picture to Windows as the desktop wallpaper, and tells this shell about it: its desktop paints its own copy of the
/// picture (%LOCALAPPDATA%\rs-shell\wallpaper.bmp), which it makes again only when asked to.
unsafe fn set_wallpaper(p: &Path) -> bool {
    let path: Vec<u16> = p.to_string_lossy().encode_utf16().chain([0]).collect();
    let r = unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, path.as_ptr() as *mut _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
    rustshell_common::wallpaper::bmp(true);
    // the desktop does not always hear the change, so have it repaint the picture it has now
    unsafe {
        let d = FindWindowW(wide("Progman").as_ptr(), wide("rs-desktop").as_ptr());
        if !d.is_null() {
            InvalidateRect(d, null(), 1);
            let list = FindWindowExW(d, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
            if !list.is_null() {
                InvalidateRect(list, null(), 1);
            }
        }
    }
    r != 0
}

/// The picture as the wallpaper: the file itself unless it was flipped, in which case the flip is written out first so the
/// desktop shows what is on screen rather than what is on disk.
unsafe fn wallpaper(hwnd: HWND) {
    let flipped = APP.with_borrow(|a| a.flipped);
    let done = if flipped {
        let to = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("rs-shell").join("photo-wallpaper.bmp"));
        match to {
            Some(to) => APP.with_borrow(|a| write_bmp(a, &to)) && unsafe { set_wallpaper(&to) },
            None => false,
        }
    } else {
        match APP.with_borrow(|a| a.files.get(a.idx).cloned()) {
            Some(p) => unsafe { set_wallpaper(&p) },
            None => false,
        }
    };
    toast(hwnd, if done { rustshell_common::t!("Фото на рабочем столе", "Set as desktop background", ja: "デスクトップの背景に設定しました", pt: "Definido como plano de fundo", zh: "已设为桌面背景") } else { rustshell_common::t!("Не удалось: нет картинки", "Could not: no picture", ja: "できませんでした: 画像がありません", pt: "Não foi possível: sem imagem", zh: "没成功：没有图片") });
}

/// What the keys and the menu both call: `id` is one of the MENU_ constants.
unsafe fn action(hwnd: HWND, id: usize) {
    match id {
        CMD_PREV => go(hwnd, |i, _| i.saturating_sub(1)),
        CMD_NEXT => go(hwnd, |i, n| (i + 1).min(n.saturating_sub(1))),
        CMD_ZOOM_OUT | CMD_ZOOM_IN | CMD_FIT | CMD_ONE => {
            let mut rc: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(hwnd, &mut rc) };
            let k = match id {
                CMD_ZOOM_IN => 1.25,
                CMD_ZOOM_OUT => 0.8,
                _ => 1.0,
            };
            APP.with_borrow_mut(|a| {
                if id == CMD_FIT {
                    (a.zoom, a.off) = (None, (0.0, 0.0));
                    return;
                }
                if id == CMD_ONE {
                    (a.zoom, a.off) = (Some(1.0), (0.0, 0.0));
                    return;
                }
                // a step around the middle of the picture area: the same picture point stays in the middle
                let area = picture(a, rc.right, rc.bottom);
                if let Some((z, _, _)) = view(a, area) {
                    (a.zoom, a.off) = (Some((z * k).clamp(0.02, 32.0)), (a.off.0 * k, a.off.1 * k));
                }
            });
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        MENU_FLIP_H | MENU_FLIP_V => {
            let empty = APP.with_borrow(|a| a.img.is_none());
            if empty {
                return;
            }
            APP.with_borrow_mut(|a| {
                if id == MENU_FLIP_H {
                    a.fsh = !a.fsh;
                } else {
                    a.fsv = !a.fsv;
                }
                bake(a);
            });
            unsafe { InvalidateRect(hwnd, null(), 0) };
            toast(hwnd, if id == MENU_FLIP_H { rustshell_common::t!("Отражено слева направо", "Flipped left to right", ja: "左右に反転しました", pt: "Invertido da esquerda para a direita", zh: "已左右翻转") } else { rustshell_common::t!("Отражено сверху вниз", "Flipped top to bottom", ja: "上下に反転しました", pt: "Invertido de cima para baixo", zh: "已上下翻转") });
        }
        MENU_ROT_L | MENU_ROT_R => {
            let empty = APP.with_borrow(|a| a.img.is_none());
            if empty {
                return;
            }
            APP.with_borrow_mut(|a| {
                a.rot = (a.rot + if id == MENU_ROT_L { 45 } else { -45 }).rem_euclid(360);
                bake(a);
            });
            unsafe { InvalidateRect(hwnd, null(), 0) };
            let word = if id == MENU_ROT_L { rustshell_common::t!("Влево", "To the left", ja: "左へ", pt: "Para a esquerda", zh: "已向左转") } else { rustshell_common::t!("Вправо", "To the right", ja: "右へ", pt: "Para a direita", zh: "已向右转") };
            toast(hwnd, &format!("{word} 45°"));
        }
        MENU_RESET => {
            APP.with_borrow_mut(|a| (a.fsh, a.fsv, a.rot) = (false, false, 0));
            load(hwnd); // straight from the file again: no flipping back, and no guessing what the file looked like
            toast(hwnd, rustshell_common::t!("Как в файле", "Back to the file", ja: "ファイルのまま", pt: "Como no arquivo", zh: "已恢复原图"));
        }
        MENU_COPY => {
            let ok = unsafe { copy(hwnd) };
            toast(hwnd, if ok { rustshell_common::t!("Скопировано", "Copied", ja: "コピーしました", pt: "Copiado", zh: "已复制到剪贴板") } else { rustshell_common::t!("Не удалось скопировать", "Could not copy", ja: "コピーできませんでした", pt: "Não foi possível copiar", zh: "复制失败") });
        }
        MENU_WALLPAPER => unsafe { wallpaper(hwnd) },
        MENU_DELETE => delete_current(hwnd),
        _ => {}
    }
}

/// The same actions as a menu, where they can be found without knowing the keys.
unsafe fn context_menu(hwnd: HWND, x: i32, y: i32) {
    let has = APP.with_borrow(|a| a.img.is_some());
    let flag = |_id: usize| MF_STRING | if has { 0 } else { MF_GRAYED } as u32;
    unsafe {
        let m = CreatePopupMenu();
        let add = |id: usize, s: String, flags: u32| {
            let t = wide(&s);
            AppendMenuW(m, flags, id, t.as_ptr());
        };
        add(MENU_FLIP_H, rustshell_common::t!("Отразить слева направо\tH", "Flip left to right\tH", ja: "左右に反転\tH", pt: "Inverter da esquerda para a direita\tH", zh: "左右翻转\tH").into(), flag(MENU_FLIP_H));
        add(MENU_FLIP_V, rustshell_common::t!("Отразить сверху вниз\tV", "Flip top to bottom\tV", ja: "上下に反転\tV", pt: "Inverter de cima para baixo\tV", zh: "上下翻转\tV").into(), flag(MENU_FLIP_V));
        add(MENU_ROT_L, rustshell_common::t!("Повернуть влево на 45°\t[", "Turn left 45°\t[", ja: "左へ 45° 回す\t[", pt: "Girar 45° à esquerda\t[", zh: "向左转 45°\t[").into(), flag(MENU_ROT_L));
        add(MENU_ROT_R, rustshell_common::t!("Повернуть вправо на 45°\t]", "Turn right 45°\t]", ja: "右へ 45° 回す\t]", pt: "Girar 45° à direita\t]", zh: "向右转 45°\t]").into(), flag(MENU_ROT_R));
        add(MENU_RESET, rustshell_common::t!("Как в файле\tR", "Back to the file\tR", ja: "ファイルのまま\tR", pt: "Como no arquivo\tR", zh: "恢复原图\tR").into(), flag(MENU_RESET));
        add(MENU_COPY, rustshell_common::t!("Копировать\tC", "Copy to clipboard\tC", ja: "クリップボードにコピー\tC", pt: "Copiar para a área de transferência\tC", zh: "复制到剪贴板\tC").into(), flag(MENU_COPY));
        add(MENU_WALLPAPER, rustshell_common::t!("На рабочий стол\tW", "Set as desktop background\tW", ja: "デスクトップの背景に設定\tW", pt: "Definir como plano de fundo\tW", zh: "设为桌面背景\tW").into(), flag(MENU_WALLPAPER));
        let t = wide("");
        AppendMenuW(m, MF_SEPARATOR, 0, t.as_ptr());
        add(MENU_DELETE, rustshell_common::t!("В корзину\tDel", "Delete\tDel", ja: "ごみ箱へ\tDel", pt: "Excluir\tDel", zh: "删除到回收站\tDel").into(), flag(MENU_DELETE));
        let mut p = POINT { x, y };
        ClientToScreen(hwnd, &mut p);
        SetForegroundWindow(hwnd); // so the menu closes when the user clicks elsewhere
        let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null()) as usize;
        DestroyMenu(m);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        if pick != 0 {
            action(hwnd, pick);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let client = || {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            (rc.right as f64, rc.bottom as f64)
        };
        match msg {
            WM_CREATE => {
                let dpi = GetDpiForSystem() as i32;
                let u = (dpi / 96).max(1);
                let mk = |face: &str, px: i32, weight: i32| {
                    CreateFontW(-(px * u), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) as isize
                };
                let (f, small) = (mk(rustshell_common::style::sans_face(), 18, 400), mk(rustshell_common::style::sans_face(), 12, 400));
                let label = mk(rustshell_common::style::sans_face(), 13, 400);
                let (icon, sym) = (mk(rustshell_common::style::icon_face(), 18, 400), mk("Segoe UI Symbol", 21, 400)); // a symbol glyph sits smaller in its em box than an icon one
                let chev = mk(rustshell_common::style::icon_face(), 22, 400); // the arrows at the edges of the picture sit in a 40 px plate
                APP.with_borrow_mut(|a| (a.dpi, a.font, a.small, a.label, a.icon, a.sym, a.chev) = (dpi, f, small, label, icon, sym, chev));
                DragAcceptFiles(hwnd, 1);
                0
            }
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE => {
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_DROPFILES => {
                let d = wp as HDROP;
                let mut buf = [0u16; 1024];
                let n = DragQueryFileW(d, 0, buf.as_mut_ptr(), buf.len() as u32) as usize;
                DragFinish(d);
                open(hwnd, Path::new(&String::from_utf16_lossy(&buf[..n])));
                0
            }
            WM_IMG => {
                let (g, r) = *Box::from_raw(lp as *mut (u32, Result<decode::Img, String>));
                if g == GEN.load(Relaxed) {
                    APP.with_borrow_mut(|a| match r {
                        Ok(i) => {
                            a.orig = Some(i.clone()); // kept as the file has it, so a flip or a turn is always made from it
                            (a.img, a.note) = (Some(i), String::new());
                        }
                        Err(e) => (a.img, a.note) = (None, rustshell_common::tf!("Не удалось открыть это изображение: {}", "Cannot open this picture: {}", ja: "この画像を開けません: {}", pt: "Não foi possível abrir esta imagem: {}", zh: "无法打开这张图片：{}", e)),
                    });
                    InvalidateRect(hwnd, null(), 0);
                    title(hwnd);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: (lp & 0xFFFF) as i16 as i32, y: (lp >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut p);
                let (cw, ch) = client();
                let (cw, ch) = (cw as i32, ch as i32);
                let k = if (wp >> 16) as i16 > 0 { 1.15 } else { 1.0 / 1.15 };
                APP.with_borrow_mut(|a| {
                    let area = picture(a, cw, ch);
                    if let (Some(i), Some((z, x, y))) = (&a.img, view(a, area)) {
                        let z2 = (z * k).clamp(0.02, 32.0);
                        // keep the image point under the cursor where it is
                        let (u, v) = ((p.x as f64 - x) / z, (p.y as f64 - y) / z);
                        let (aw, ah) = ((area.right - area.left) as f64, (area.bottom - area.top) as f64);
                        a.off = (p.x as f64 - u * z2 - (aw - i.w as f64 * z2) / 2.0, p.y as f64 - v * z2 - (ah - i.h as f64 * z2) / 2.0);
                        a.zoom = Some(z2);
                    }
                });
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let (cw, ch) = client();
                let (cw, ch) = (cw as i32, ch as i32);
                let in_bar = APP.with_borrow(|a| y < bars(a).0 || y >= ch - bars(a).1);
                if in_bar {
                    // a click on the toolbar is an action, not the start of a drag
                    let id = APP.with_borrow(|a| hit(a, cw, x, y));
                    if let Some(id) = id.filter(|id| APP.with_borrow(|a| enabled(a, *id))) {
                        action(hwnd, id);
                    }
                    return 0;
                }
                // the two arrows lie over the picture, and a click on one of them is an action there too
                if let Some(id) = APP.with_borrow(|a| side_hit(a, cw, ch, x, y)) {
                    if APP.with_borrow(|a| enabled(a, id)) {
                        action(hwnd, id);
                    }
                    return 0;
                }
                SetCapture(hwnd);
                APP.with_borrow_mut(|a| a.drag = Some((x, y)));
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let (cw, ch) = client();
                let (cw, ch) = (cw as i32, ch as i32);
                // the button under the pointer lights up, and a plate beside it says what it does: the toolbar carries no labels
                let (hot, track) = APP.with_borrow(|a| {
                    let id = if y < bars(a).0 { hit(a, cw, x, y) } else { side_hit(a, cw, ch, x, y) };
                    (id.filter(|id| enabled(a, *id)), !a.tracking)
                });
                let changed = APP.with_borrow_mut(|a| (hot != a.hover).then(|| a.hover = hot).is_some());
                if track {
                    let mut tm = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut tm);
                    APP.with_borrow_mut(|a| a.tracking = true);
                }
                if changed {
                    // the whole window: the hint is a plate under the button, and it lies over the picture
                    InvalidateRect(hwnd, null(), 0);
                }
                let moved = APP.with_borrow_mut(|a| {
                    let Some((px, py)) = a.drag else { return false };
                    a.off = (a.off.0 + (x - px) as f64, a.off.1 + (y - py) as f64);
                    a.drag = Some((x, y));
                    true
                });
                if moved {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSELEAVE_MSG => {
                APP.with_borrow_mut(|a| (a.tracking, a.hover) = (false, None));
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                APP.with_borrow_mut(|a| a.drag = None);
                0
            }
            WM_LBUTTONDBLCLK => {
                // on the picture only: a double click on the toolbar is two clicks, and those are actions, and the arrows that walk
                // the folder lie over the picture too, so a click on one of them is two of them as well
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let (cw, ch) = client();
                let (cw, ch) = (cw as i32, ch as i32);
                let on_arrow = APP.with_borrow(|a| side_hit(a, cw, ch, x, y).is_some());
                if APP.with_borrow(|a| y >= bars(a).0) && !on_arrow {
                    APP.with_borrow_mut(|a| (a.zoom, a.off) = (a.zoom.is_none().then_some(1.0), (0.0, 0.0)));
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_RBUTTONDOWN => {
                context_menu(hwnd, lp as i16 as i32, (lp >> 16) as i16 as i32);
                0
            }
            WM_TIMER if wp == TOAST_TIMER => {
                KillTimer(hwnd, TOAST_TIMER);
                APP.with_borrow_mut(|a| a.toast.clear());
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_KEYDOWN => {
                match wp as u16 {
                    VK_ESCAPE => {
                        DestroyWindow(hwnd);
                    }
                    VK_RIGHT | VK_SPACE | VK_NEXT => go(hwnd, |i, n| (i + 1).min(n.saturating_sub(1))),
                    VK_LEFT | VK_BACK | VK_PRIOR => go(hwnd, |i, _| i.saturating_sub(1)),
                    VK_HOME => go(hwnd, |_, _| 0),
                    VK_END => go(hwnd, |_, n| n.saturating_sub(1)),
                    VK_DELETE => delete_current(hwnd),
                    k if k == b'1' as u16 || k == b'F' as u16 || k == b'0' as u16 => {
                        APP.with_borrow_mut(|a| (a.zoom, a.off) = (if k == b'1' as u16 { Some(1.0) } else { None }, (0.0, 0.0)));
                        InvalidateRect(hwnd, null(), 0);
                    }
                    // the actions of the right click menu, on keys: flip, turn, back to the file, copy, wallpaper
                    k if k == b'H' as u16 || k == b'V' as u16 || k == b'R' as u16 || k == b'C' as u16 || k == b'W' as u16 || k == VK_OEM_4 || k == VK_OEM_6 => {
                        let id = match k {
                            x if x == b'H' as u16 => MENU_FLIP_H,
                            x if x == b'V' as u16 => MENU_FLIP_V,
                            x if x == VK_OEM_4 => MENU_ROT_L,
                            x if x == VK_OEM_6 => MENU_ROT_R,
                            x if x == b'R' as u16 => MENU_RESET,
                            x if x == b'C' as u16 => MENU_COPY,
                            _ => MENU_WALLPAPER,
                        };
                        action(hwnd, id);
                    }
                    _ => {}
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn main() {
    unsafe {
        decode::com_init();
        SetProcessDPIAware();
        let (inst, class) = (GetModuleHandleW(null()), wide("RustShellPhoto"));
        let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: inst, hIcon: null_mut(), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(rustshell_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器")).as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, 1280, 800, null_mut(), null_mut(), inst, null());
        if let Some(p) = std::env::args_os().nth(1) {
            open(hwnd, Path::new(&p));
        }
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
