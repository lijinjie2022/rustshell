#![windows_subsystem = "windows"]
// photoview [picture]   Fast picture viewer (WIC decoder, GDI window). The other pictures of the folder are one key away.
// Left/Right, Space, Backspace, PgUp/PgDn: previous / next    Home/End: first / last    wheel: zoom    drag: pan
// double click, F: fit <-> 100%    1: 100%    Del: to the Recycle Bin    Esc: close
// H / V: flip left-right / top-down    R: back to the file as it is    C: copy    W: set as desktop background
// right click: the same actions as a menu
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
const MENU_FLIP_H: usize = 1;
const MENU_FLIP_V: usize = 2;
const MENU_RESET: usize = 3;
const MENU_COPY: usize = 4;
const MENU_WALLPAPER: usize = 5;
const MENU_DELETE: usize = 6;
const BG: [u8; 3] = [24, 22, 22]; // BGR of rgb(22, 22, 24), the shared graphite

static GEN: AtomicU32 = AtomicU32::new(0); // newest load; older decodes that finish late are dropped

#[derive(Default)]
struct App {
    files: Vec<PathBuf>,
    idx: usize,
    img: Option<decode::Img>,
    note: String,
    zoom: Option<f64>, // None = fit
    off: (f64, f64),
    drag: Option<(i32, i32)>,
    font: isize,
    dpi: i32,
    flipped: bool,   // the pixels on screen no longer match the file (a copy or the wallpaper has to follow the screen)
    toast: String,   // what the last action did, drawn for a moment over the picture
}
thread_local! { static APP: RefCell<App> = RefCell::new(App::default()) }

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn is_pic(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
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
        (a.zoom, a.off, a.flipped) = (None, (0.0, 0.0), false); // a new picture starts the way the file is
        a.note = "...".into();
        a.files.get(a.idx).cloned()
    }) else {
        return;
    };
    let g = GEN.fetch_add(1, Relaxed) + 1;
    let h = hwnd as isize;
    std::thread::spawn(move || {
        decode::com_init();
        let r = decode::decode(&path.to_string_lossy(), BG).map_err(|e| e.message());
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

/// (scale, x, y) of the picture inside a client area of cw x ch.
fn view(a: &App, cw: f64, ch: f64) -> Option<(f64, f64, f64)> {
    let i = a.img.as_ref()?;
    let z = a.zoom.unwrap_or_else(|| (cw / i.w as f64).min(ch / i.h as f64).min(1.0));
    Some((z, (cw - i.w as f64 * z) / 2.0 + a.off.0, (ch - i.h as f64 * z) / 2.0 + a.off.1))
}

fn title(hwnd: HWND) {
    let t = APP.with_borrow(|a| match (a.files.get(a.idx), &a.img) {
        (Some(p), img) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let size = img.as_ref().map_or(String::new(), |i| format!("  {}x{}", i.w, i.h));
            format!("{name}  ({}/{}){size}  - {}", a.idx + 1, a.files.len(), rustshell_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器"))
        }
        _ => rustshell_common::t!("Просмотр фото", "Photo viewer", ja: "フォト ビューアー", pt: "Visualizador de fotos", zh: "图片查看器").into(),
    });
    unsafe { SetWindowTextW(hwnd, wide(&t).as_ptr()) };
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
        let b = CreateSolidBrush(BG[2] as u32 | (BG[1] as u32) << 8 | (BG[0] as u32) << 16);
        FillRect(mem, &rc, b);
        DeleteObject(b as _);
        APP.with_borrow(|a| {
            if let (Some(i), Some((z, x, y))) = (&a.img, view(a, cw as f64, ch as f64)) {
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: i.w, biHeight: -i.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                SetStretchBltMode(mem, if z < 1.0 { HALFTONE } else { COLORONCOLOR } as _);
                SetBrushOrgEx(mem, 0, 0, null_mut());
                StretchDIBits(mem, x as i32, y as i32, (i.w as f64 * z).round() as i32, (i.h as f64 * z).round() as i32, 0, 0, i.w, i.h, i.bgra.as_ptr() as _, &bi, DIB_RGB_COLORS, SRCCOPY);
            } else {
                SelectObject(mem, a.font as _);
                SetBkMode(mem, TRANSPARENT as _);
                SetTextColor(mem, 0x93_8e_8e);
                let mut r = rc;
                let t = wide(if a.files.is_empty() { rustshell_common::t!("Откройте фото этой программой или перетащите его сюда", "Open a picture with this program, or drop one here", ja: "このプログラムで画像を開くか、ここにドロップしてください", pt: "Abra uma imagem com este programa ou solte uma aqui", zh: "用它打开一张图片，或把图片拖到这里") } else { &a.note });
                DrawTextW(mem, t.as_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        });
        // what the last action did, along the bottom edge for a moment (a copy makes no sound, a wallpaper change is behind
        // this window, and a flip can be hard to see on a symmetrical picture)
        let (msg, font, dpi) = APP.with_borrow(|a| (a.toast.clone(), a.font, a.dpi.max(96)));
        if !msg.is_empty() {
            let u = dpi / 96;
            SelectObject(mem, font as _);
            SetBkMode(mem, TRANSPARENT as _);
            let t = wide(&msg);
            let mut size = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            DrawTextW(mem, t.as_ptr(), -1, &mut size, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            let pad = 14 * u;
            let x0 = rc.left + 20 * u;
            let y0 = rc.bottom - 20 * u - size.bottom;
            let bk = RECT { left: x0, top: y0 - pad, right: x0 + size.right + 2 * pad, bottom: y0 + size.bottom + pad };
            let back = CreateSolidBrush(0x1a_1a_1a);
            FillRect(mem, &bk, back);
            DeleteObject(back as _);
            let mut r = RECT { left: bk.left + pad, ..bk };
            SetTextColor(mem, 0xE6_E1_E1);
            DrawTextW(mem, t.as_ptr(), -1, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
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

/// Turns the picture over in place: the file is not touched, and a copy or the wallpaper follows what is on screen. Rows are
/// swapped whole top-to-bottom, and a row is rebuilt mirrored through one scratch row, so a phone photo of 12 MP costs
/// milliseconds rather than a decode.
fn mirror(a: &mut App, side: bool, up: bool) {
    let Some(i) = a.img.as_mut() else { return };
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
    a.flipped = true;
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
        MENU_FLIP_H | MENU_FLIP_V => {
            let empty = APP.with_borrow(|a| a.img.is_none());
            if empty {
                return;
            }
            APP.with_borrow_mut(|a| mirror(a, id == MENU_FLIP_H, id == MENU_FLIP_V));
            unsafe { InvalidateRect(hwnd, null(), 0) };
            toast(hwnd, if id == MENU_FLIP_H { rustshell_common::t!("Отражено слева направо", "Flipped left to right", ja: "左右に反転しました", pt: "Invertido da esquerda para a direita", zh: "已左右翻转") } else { rustshell_common::t!("Отражено сверху вниз", "Flipped top to bottom", ja: "上下に反転しました", pt: "Invertido de cima para baixo", zh: "已上下翻转") });
        }
        MENU_RESET => {
            APP.with_borrow_mut(|a| a.flipped = false);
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
                let f = CreateFontW(-(18 * dpi / 96), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(rustshell_common::style::sans_face()).as_ptr());
                APP.with_borrow_mut(|a| (a.dpi, a.font) = (dpi, f as isize));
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
                        Ok(i) => (a.img, a.note) = (Some(i), String::new()),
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
                let k = if (wp >> 16) as i16 > 0 { 1.15 } else { 1.0 / 1.15 };
                APP.with_borrow_mut(|a| {
                    if let (Some(i), Some((z, x, y))) = (&a.img, view(a, cw, ch)) {
                        let z2 = (z * k).clamp(0.02, 32.0);
                        // keep the image point under the cursor where it is
                        let (u, v) = ((p.x as f64 - x) / z, (p.y as f64 - y) / z);
                        a.off = (p.x as f64 - u * z2 - (cw - i.w as f64 * z2) / 2.0, p.y as f64 - v * z2 - (ch - i.h as f64 * z2) / 2.0);
                        a.zoom = Some(z2);
                    }
                });
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                APP.with_borrow_mut(|a| a.drag = Some(((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32)));
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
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
            WM_LBUTTONUP => {
                ReleaseCapture();
                APP.with_borrow_mut(|a| a.drag = None);
                0
            }
            WM_LBUTTONDBLCLK => {
                APP.with_borrow_mut(|a| (a.zoom, a.off) = (a.zoom.is_none().then_some(1.0), (0.0, 0.0)));
                InvalidateRect(hwnd, null(), 0);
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
                    // the actions of the right click menu, on keys: flip, back to the file, copy, wallpaper
                    k if k == b'H' as u16 || k == b'V' as u16 || k == b'R' as u16 || k == b'C' as u16 || k == b'W' as u16 => {
                        let id = match k {
                            x if x == b'H' as u16 => MENU_FLIP_H,
                            x if x == b'V' as u16 => MENU_FLIP_V,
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
