//! This PC, painted the way Explorer paints it: a "Folders (n)" group with the known folders, then a "Devices and
//! drives (n)" group where every drive shows a usage bar and how much room is left, then the shell's cloud drives and
//! phones in a group of their own (a netdisk is no disk). The page is a window of its own
//! (painted by hand, like the Recycle Bin window) and stands in the list's rectangle while This PC is open in an icon
//! view. The details view keeps the list: that is what its columns are for.

use super::*;
use std::{cell::{Cell, RefCell}, collections::HashMap, ffi::c_void};
use windows_sys::Win32::{Graphics::Gdi::*, UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP}};
use rustshell_common::style::mix;

struct Item {
    name: String,
    sub: String,   // the small line under a device's name (a cloud drive's "double-click to open")
    path: Option<PathBuf>,
    parse: Option<String>, // a shell namespace item (Baidu Netdisk, Quark, a phone): its parsing name
    cap: Option<(u64, u64)>, // free, total bytes of a drive
    icon: i32,
}

struct Group { title: String, items: Vec<Item>, device: bool, top: i32, h: i32, cell: i32, cols: i32, tile: i32 }

thread_local! {
    static WND: Cell<isize> = const { Cell::new(0) };
    static GROUPS: RefCell<Vec<Group>> = const { RefCell::new(Vec::new()) };
    static SEL: Cell<i32> = const { Cell::new(-1) };
    static HOT: Cell<i32> = const { Cell::new(-1) };
    static OFF: Cell<i32> = const { Cell::new(0) };
    static ICONS: RefCell<HashMap<String, i32>> = RefCell::new(HashMap::new());
    static IMG: Cell<isize> = const { Cell::new(0) }; // the shell's 48 px image list
    static SHOWING: Cell<bool> = const { Cell::new(false) };
    static SBHOT: Cell<bool> = const { Cell::new(false) };
}

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }

fn wnd() -> HWND { WND.get() as HWND }

// ---------- the shell's icons, at the size the tiles draw them ----------

/// The shell's 48 px image list (SHIL_EXTRALARGE): the icons Explorer's own tiles use. 0 when the shell has none.
unsafe fn img() -> isize {
    let mut il = IMG.get();
    if il == 0 {
        const IID_IIMAGELIST: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x46EB5926_582E_4017_9FDF_E8998DAA0950);
        let mut p: *mut c_void = ptr::null_mut();
        if SHGetImageList(2, &IID_IIMAGELIST, &mut p) == 0 { il = p as isize; } // SHIL_EXTRALARGE
        IMG.set(il);
    }
    il
}

/// The icon of `p` in the system image list, by index (one lookup per path, kept).
unsafe fn shell_icon(hint: &str, p: &Path) -> i32 {
    if let Some(i) = ICONS.with_borrow(|m| m.get(hint).copied()) { return i; }
    let s = w(&p.to_string_lossy());
    let mut fi: SHFILEINFOW = std::mem::zeroed();
    let ok = SHGetFileInfoW(s.as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
    let i = if ok != 0 { fi.iIcon } else { -1 };
    crate::icons::learn_path(i, p, true); // the macOS set learns this index (a folder, a drive) from the path in hand
    ICONS.with_borrow_mut(|m| { m.insert(hint.to_string(), i); });
    i
}

// ---------- what the page lists ----------

fn capacity(root: &str) -> Option<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(w(root).as_ptr(), &mut free, &mut total, ptr::null_mut()) };
    (ok != 0 && total > 0).then_some((free, total))
}

/// "64.0 GB 可用，共 280 GB": what Explorer writes under a drive's bar.
fn cap_text(free: u64, total: u64) -> String {
    let f = format!("{:.1}", free as f64 / 1_073_741_824.0);
    let ttl = format!("{:.0}", total as f64 / 1_073_741_824.0);
    t!("{} ГБ свободно из {} ГБ", "{} GB free of {} GB", ja: "{} GB 中 {} GB 空き", pt: "{} GB livres de {} GB", zh: "{} GB 可用，共 {} GB")
        .replacen("{}", &f, 1).replacen("{}", &ttl, 1)
}

fn build() {
    let mut groups: Vec<Group> = vec![];
    // the known folders, in Explorer's order
    let mut folders: Vec<Item> = vec![];
    unsafe {
        use windows::Win32::UI::Shell::{FOLDERID_Objects3D, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
        let known: [(windows::core::GUID, &str); 7] = [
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
            let icon = shell_icon(&format!("f:{}", p.to_string_lossy()), &p);
            folders.push(Item { name: title.into(), sub: String::new(), path: Some(p), parse: None, cap: None, icon });
        }
    }
    let n = folders.len();
    groups.push(Group { title: format!("{} ({})", t!("Папки", "Folders", ja: "フォルダー", pt: "Pastas", zh: "文件夹"), n), items: folders, device: false, top: 0, h: 0, cell: 0, cols: 2, tile: 0 });
    // the drives, then the shell's own devices (cloud drives, phones) in a group of their own: a netdisk is no disk
    let mut devices: Vec<Item> = vec![];
    for root in drive_roots() {
        let cap = capacity(&root);
        let icon = unsafe { shell_icon(&format!("d:{root}"), Path::new(&root)) };
        devices.push(Item { name: drive_title(&root), sub: String::new(), path: Some(PathBuf::from(&root)), parse: None, cap, icon });
    }
    let mut cloud: Vec<Item> = vec![];
    for (shown, parse, icon_src, given) in crate::sh::pc_items() {
        let src = if icon_src.is_empty() { shown.clone() } else { icon_src };
        // the shell's own icon for the item (百度网盘's logo, a phone), kept like the others, by parse name
        let icon = if given >= 0 {
            ICONS.with_borrow_mut(|m| { m.insert(format!("p:{parse}"), given); });
            given
        } else {
            unsafe { shell_icon(&format!("p:{parse}"), Path::new(&src)) }
        };
        cloud.push(Item { name: shown, sub: t!("Двойной щелчок: открыть", "Double-click to open", ja: "ダブルクリックで開く", pt: "Clique duplo para abrir", zh: "双击以打开").into(), path: None, parse: Some(parse), cap: None, icon });
    }
    let n = devices.len();
    groups.push(Group { title: format!("{} ({})", t!("Устройства и диски", "Devices and drives", ja: "デバイスとドライブ", pt: "Dispositivos e unidades", zh: "设备和驱动器"), n), items: devices, device: true, top: 0, h: 0, cell: 0, cols: 2, tile: 0 });
    if !cloud.is_empty() {
        let n = cloud.len();
        groups.push(Group { title: format!("{} ({})", t!("Облака и устройства", "Cloud and mobile", ja: "クラウドとモバイル", pt: "Nuvem e móveis", zh: "云盘与移动设备"), n), items: cloud, device: true, top: 0, h: 0, cell: 0, cols: 2, tile: 0 });
    }
    GROUPS.with_borrow_mut(|g| *g = groups);
    let total: i32 = GROUPS.with_borrow(|g| g.iter().map(|x| x.items.len() as i32).sum());
    if SEL.get() >= total { SEL.set(-1); }
}

/// Places the groups: two columns where Explorer puts two, more when the window is wide.
fn measure(cw: i32) {
    let pad = ui::sc(18);
    let cell = ui::sc(300);
    let cols = ((cw - pad).max(cell) / cell).clamp(1, 4);
    let mut y = ui::sc(10);
    GROUPS.with_borrow_mut(|gs| {
        for g in gs.iter_mut() {
            g.cell = cell;
            g.cols = cols;
            // a drive cell carries the icon, the name, the capacity bar and the caption, the blank rest is the gap between
            // rows: 96 was 19 px of slack, this is a third of that closed up (78 of drawing + 13 of air)
            g.tile = if g.device { ui::sc(91) } else { ui::sc(46) };
            g.top = y;
            let rows = (g.items.len() as i32 + cols - 1) / cols;
            g.h = ui::sc(34) + rows * g.tile + ui::sc(14);
            y += g.h;
        }
    });
}

fn content() -> i32 { GROUPS.with_borrow(|g| g.last().map_or(0, |x| x.top + x.h)) + ui::sc(10) }

fn max_off(h: i32) -> i32 { (content() - h).max(0) }

fn item_rect(g: &Group, i: usize) -> RECT {
    let pad = ui::sc(18);
    let (r, c) = ((i as i32) / g.cols.max(1), (i as i32) % g.cols.max(1));
    let x = pad + c * g.cell;
    let y = g.top + ui::sc(34) + r * g.tile;
    rc(x, y, x + g.cell - ui::sc(6), y + g.tile)
}

/// The item under a client point: flat index.
fn hit(x: i32, y: i32) -> i32 {
    let y = y + OFF.get();
    let mut base = 0;
    GROUPS.with_borrow(|gs| {
        for g in gs.iter() {
            if y >= g.top && y < g.top + g.h && x >= ui::sc(8) {
                for i in 0..g.items.len() {
                    let r = item_rect(g, i);
                    if x >= r.left && x < r.right && y >= r.top && y < r.bottom { return base + i as i32; }
                }
                return -1;
            }
            base += g.items.len() as i32;
        }
        -1
    })
}

fn item_at(flat: i32) -> Option<Item> {
    if flat < 0 { return None; }
    GROUPS.with_borrow(|gs| {
        let mut base = 0;
        for g in gs.iter() {
            if flat < base + g.items.len() as i32 {
                let it = &g.items[(flat - base) as usize];
                return Some(Item { name: it.name.clone(), sub: it.sub.clone(), path: it.path.clone(), parse: it.parse.clone(), cap: it.cap, icon: it.icon });
            }
            base += g.items.len() as i32;
        }
        None
    })
}

// ---------- painting ----------

unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc0 = BeginPaint(h, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let (dc, bmp) = (CreateCompatibleDC(dc0), CreateCompatibleBitmap(dc0, cr.right.max(1), cr.bottom.max(1)));
    let old = SelectObject(dc, bmp);
    let bg = CreateSolidBrush(ui::listbg());
    FillRect(dc, &cr, bg);
    DeleteObject(bg);
    SetBkMode(dc, TRANSPARENT as i32);
    let (f_head, f_txt, f_small) = (ui::font(13, 600, ui::ui_face()) as HFONT, ui::font(12, 400, ui::ui_face()) as HFONT, ui::font(11, 400, ui::ui_face()) as HFONT);
    let (f_dev, f_cap) = (ui::font(13, 400, ui::ui_face()) as HFONT, ui::font(12, 400, ui::ui_face()) as HFONT); // a drive's name and the line under its bar
    let (p, hot, sel) = (ui::pal(), HOT.get(), SEL.get());
    let il = img();
    let max = max_off(cr.bottom);
    let off = OFF.get().clamp(0, max);
    if off != OFF.get() { OFF.set(off); }
    let bar_w = if max > 0 { ui::sc(12) } else { 0 };

    let mut base = 0;
    GROUPS.with_borrow(|gs| {
        for g in gs.iter() {
            let hy = g.top - off;
            // the group's caption: a chevron, then the name and how many items it holds
            if hy + ui::sc(34) > 0 && hy < cr.bottom {
                let of = SelectObject(dc, f_head);
                let chev = ui::sc(9);
                ui::text(dc, "\u{25BE}", rc(ui::sc(18), hy, ui::sc(18) + chev + ui::sc(4), hy + ui::sc(34)), mix(p.text, p.bg, 0.45), DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                ui::text(dc, &g.title, rc(ui::sc(18) + chev + ui::sc(8), hy, cr.right - ui::sc(16), hy + ui::sc(34)), p.text, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                SelectObject(dc, of);
                ui::fill(dc, rc(ui::sc(18), hy + ui::sc(33), cr.right - ui::sc(16) - bar_w, hy + ui::sc(34)), mix(p.bg, p.line, 0.6), 0);
            }
            for (i, it) in g.items.iter().enumerate() {
                let flat = base + i as i32;
                let r = item_rect(g, i);
                let r = rc(r.left, r.top - off, r.right, r.bottom - off);
                if r.bottom <= 0 || r.top >= cr.bottom { continue; }
                let (on, ho) = (flat == sel, flat == hot);
                if on || ho {
                    ui::fill(dc, rc(r.left, r.top + ui::sc(2), r.right, r.bottom - ui::sc(2)), if on { mix(ui::listbg(), p.accent, 0.20) } else { mix(ui::listbg(), p.text, 0.05) }, ui::sc(6));
                }
                let isz = if g.device { ui::sc(52) } else { ui::sc(40) };
                let ix = r.left + ui::sc(8);
                let iy = if g.device { r.top + ui::sc(12) } else { r.top + (r.bottom - r.top - isz) / 2 };
                // the macOS theme's picture for a known folder comes straight from the set: the shell's 48 px list does not
                // even hold the indexes those rows carry (it is grown lazily and stops short of them)
                let painted = match &it.path { Some(p) => crate::icons::draw_path(dc, p, true, ix, iy, isz), None => false };
                if !painted && it.icon >= 0 && il != 0 {
                    ImageList_Draw(il, it.icon, dc, ix, iy, ILD_TRANSPARENT);
                }
                let tx = ix + isz + ui::sc(12);
                if g.device {
                    let of = SelectObject(dc, f_dev);
                    ui::text(dc, &it.name, rc(tx, r.top + ui::sc(10), r.right - ui::sc(10), r.top + ui::sc(34)), p.text, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                    SelectObject(dc, of);
                    if let Some((free, total)) = it.cap {
                        // the usage bar: accent, red once the drive is more than 90 % full; as tall as Explorer's
                        let used = 1.0 - free as f32 / total as f32;
                        let bar = rc(tx, r.top + ui::sc(40), r.right - ui::sc(14), r.top + ui::sc(56));
                        ui::fill(dc, bar, mix(p.bg, p.text, 0.16), ui::sc(2));
                        let fw = ((bar.right - bar.left) as f32 * used) as i32;
                        ui::fill(dc, rc(bar.left, bar.top, bar.left + fw.max(ui::sc(4)), bar.bottom), if used > 0.9 { rustshell_common::style::BAD } else { p.accent }, ui::sc(2));
                        let of = SelectObject(dc, f_cap);
                        ui::text(dc, &cap_text(free, total), rc(tx, r.top + ui::sc(60), r.right - ui::sc(10), r.top + ui::sc(80)), mix(p.dim, p.text, 0.45), DT_LEFT | DT_SINGLELINE | DT_VCENTER);
                        SelectObject(dc, of);
                    } else if !it.sub.is_empty() {
                        let of = SelectObject(dc, f_cap);
                        ui::text(dc, &it.sub, rc(tx, r.top + ui::sc(44), r.right - ui::sc(10), r.top + ui::sc(66)), mix(p.dim, p.text, 0.3), DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                        SelectObject(dc, of);
                    }
                } else {
                    let of = SelectObject(dc, f_txt);
                    ui::text(dc, &it.name, rc(tx, r.top, r.right - ui::sc(10), r.bottom), p.text, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                    SelectObject(dc, of);
                }
            }
            base += g.items.len() as i32;
        }
    });

    // the scroll bar, when the groups are taller than the page
    if max > 0 {
        let track = rc(cr.right - ui::sc(12), ui::sc(4), cr.right - ui::sc(6), cr.bottom - ui::sc(4));
        let span = (track.bottom - track.top).max(1);
        let th = ((span as f32 * cr.bottom as f32 / content().max(1) as f32) as i32).clamp(ui::sc(30), span);
        let ty = track.top + ((span - th) as f32 * off as f32 / max as f32) as i32;
        ui::fill(dc, track, mix(p.bg, p.text, 0.06), ui::sc(3));
        ui::fill(dc, rc(track.left, ty, track.right, ty + th), mix(p.dim, p.text, if SBHOT.get() { 0.5 } else { 0.3 }), ui::sc(3));
    }

    BitBlt(dc0, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    for f in [f_head, f_txt, f_small, f_dev, f_cap] { DeleteObject(f); }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(h, &ps);
}

// ---------- opening ----------

unsafe fn open(h: HWND, it: &Item) {
    let top = GetParent(h); // the window that owns the view and the tabs, not this page
    if let Some(p) = &it.path {
        if p.is_dir() { super::load(top, p.clone()); } else { super::activate(top, p.clone(), false); }
    } else if let Some(parse) = &it.parse {
        crate::sh::open_parse(top as *mut c_void, parse);
    }
}

unsafe fn menu(h: HWND, it: &Item) {
    if let Some(p) = &it.path {
        let dir = cur_dir();
        super::item_menu(GetParent(h), &dir, &[p.clone()]);
    }
}

// ---------- the window ----------

/// Creates the page (hidden): the list stands in for it until This PC is opened in an icon view.
pub unsafe fn create(parent: HWND, inst: HINSTANCE) -> HWND {
    let h = CreateWindowExW(0, w("RxThisPc").as_ptr(), ptr::null(), WS_CHILD | WS_CLIPCHILDREN, 0, 0, 0, 0, parent, 0 as _, inst, ptr::null());
    WND.set(h as isize);
    h
}

/// Puts the page in the list's rectangle (the window was resized, or the pane was dragged).
pub unsafe fn fit(list: HWND) {
    let h = wnd();
    if h.is_null() || list.is_null() { return; }
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(list, &mut r);
    let (wd, ht) = (r.right - r.left, r.bottom - r.top);
    let mut pt = POINT { x: r.left, y: r.top };
    ScreenToClient(GetParent(list), &mut pt);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    if cr.right == wd && cr.bottom == ht { return; }
    MoveWindow(h, pt.x, pt.y, wd, ht, 1);
}

/// Shows the page when This PC is open in an icon view, the list otherwise.
pub unsafe fn sync() {
    let h = wnd();
    if h.is_null() { return; }
    let list = ST.with_borrow(|st| st.list);
    if list.is_null() { return; }
    let show = !desk() && is_this_pc(&cur_dir()) && matches!(view(), V_LARGE | V_MEDIUM | V_TILES);
    SHOWING.set(show);
    if show {
        build();
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(h, &mut cr);
        measure(cr.right);
        ShowWindow(h, SW_SHOWNA);
        ShowWindow(list, SW_HIDE);
        InvalidateRect(h, ptr::null(), 1);
    } else {
        ShowWindow(h, SW_HIDE);
        ShowWindow(list, SW_SHOW);
    }
}

pub unsafe fn is_showing() -> bool { SHOWING.get() && !wnd().is_null() && IsWindowVisible(wnd()) != 0 }

/// How many items the page lists (the status line counts these while it stands in for the list).
pub fn count() -> usize { GROUPS.with_borrow(|g| g.iter().map(|x| x.items.len()).sum()) }

/// The wheel over the page (the wheel follows the focus, so the window relays it here). true = it was over the page.
pub unsafe fn wheel_at(sx: i32, sy: i32, delta: i32) -> bool {
    let h = wnd();
    if h.is_null() || IsWindowVisible(h) == 0 { return false; }
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut r);
    if sx < r.left || sx >= r.right || sy < r.top || sy >= r.bottom { return false; }
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let v = (OFF.get() - (delta / 120) * ui::sc(84)).clamp(0, max_off(cr.bottom));
    if OFF.replace(v) != v { InvalidateRect(h, ptr::null(), 0); }
    true
}

pub unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xFFFF) as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    match m {
        WM_PAINT => paint(h),
        WM_ERASEBKGND => return 1,
        WM_SIZE => {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            measure(cr.right);
            let v = OFF.get().clamp(0, max_off(cr.bottom));
            OFF.set(v);
            InvalidateRect(h, ptr::null(), 0);
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let k = hit(x, y);
            if HOT.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
        }
        WM_MOUSELEAVE => { if HOT.replace(-1) != -1 { InvalidateRect(h, ptr::null(), 0); } }
        WM_LBUTTONDOWN => {
            SetFocus(h);
            let k = hit(x, y);
            if SEL.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
        }
        WM_LBUTTONDBLCLK => {
            let k = hit(x, y);
            if let Some(it) = item_at(k) { open(h, &it); }
        }
        WM_RBUTTONUP => {
            let k = hit(x, y);
            if SEL.replace(k) != k { InvalidateRect(h, ptr::null(), 0); }
            if let Some(it) = item_at(k) { menu(h, &it); }
        }
        WM_KEYDOWN => {
            let total: i32 = GROUPS.with_borrow(|g| g.iter().map(|x| x.items.len() as i32).sum());
            if total == 0 { return 0; }
            match wp as u16 {
                VK_RETURN => { if let Some(it) = item_at(SEL.get()) { open(h, &it); } }
                VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                    let step = GROUPS.with_borrow(|g| g.first().map_or(1, |x| x.cols.max(1)));
                    let cur = SEL.get();
                    let n = match wp as u16 {
                        VK_DOWN => if cur < 0 { 0 } else { cur + step },
                        VK_UP => (cur - step).max(0),
                        VK_RIGHT => if cur < 0 { 0 } else { cur + 1 },
                        VK_LEFT => (cur - 1).max(0),
                        VK_HOME => 0,
                        _ => total - 1,
                    }.clamp(0, total - 1);
                    if SEL.replace(n) != n {
                        // keep it on screen
                        let mut cr: RECT = std::mem::zeroed();
                        GetClientRect(h, &mut cr);
                        GROUPS.with_borrow(|gs| {
                            let mut base = 0;
                            for g in gs.iter() {
                                if n < base + g.items.len() as i32 {
                                    let r = item_rect(g, (n - base) as usize);
                                    let (top, bot) = (r.top - OFF.get(), r.bottom - OFF.get());
                                    if top < 0 { OFF.set((OFF.get() + top).max(0)); }
                                    else if bot > cr.bottom { OFF.set((OFF.get() + bot - cr.bottom).min(max_off(cr.bottom))); }
                                    break;
                                }
                                base += g.items.len() as i32;
                            }
                        });
                        InvalidateRect(h, ptr::null(), 0);
                    }
                }
                _ => {}
            }
        }
        WM_MOUSEWHEEL => {
            let mut p: POINT = std::mem::zeroed();
            GetCursorPos(&mut p);
            wheel_at(p.x, p.y, ((wp >> 16) & 0xFFFF) as i16 as i32);
        }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    0
}