//! topbar: the macOS Dock (style macos / macos-dark). The app buttons leave the menu bar and stand as a floating pill at the
//! bottom edge of the screen: an icon per pinned or running app, a dot under every app that has windows, the hovered icon
//! grows a little, and the trash closes the row after a hairline, as on a Mac. Start, search, the tray and the clock stay on the
//! menu bar.
//! shortcut: the primary monitor only, no tooltips or previews (the menu bar keeps those).
use super::*;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering}; // the trash state, shared with its helper

/// The slot of the trash at the end of the row: not a BTNS index, which start at 1.
const TRASH: i32 = -777;
/// The slot of the first hot-plug drive, after the trash; the j-th drive is `DEV - j`, so a stick that comes or goes moves
/// only the cells past it and never an app's index.
const DEV: i32 = -880;
/// Whether `i` is one of the drive cells.
fn is_dev(i: i32) -> bool {
    i <= DEV
}
/// The j-th drive's slot (0 for the first one).
fn dev_j(i: i32) -> i32 {
    DEV - i
}
/// Opens what was dropped on an app icon, once the drop has returned: the shell is still inside its own drag loop while
/// `Drop` runs, and a process started from there comes up late or not at all.
const OPEN_DROPPED: u32 = WM_APP + 41;

thread_local! {
    static PENDING: RefCell<Vec<(i32, String)>> = const { RefCell::new(Vec::new()) }; // files dropped on an icon, waiting
    static LAST_DROP: RefCell<Option<(i32, u64, u64)>> = const { RefCell::new(None) }; // cell, files, when: the last drop
}

/// Whether this is the same drop the pill just handled (same cell, same files, well under a second apart). The shell may
/// deliver one drop twice — through the OLE target and through the legacy message — and acting twice would open the app
/// twice or empty half the trash again.
fn repeat(i: i32, files: &[String]) -> bool {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    files.hash(&mut h);
    let now = (i, h.finish(), unsafe { GetTickCount64() });
    LAST_DROP.with_borrow_mut(|last| {
        let same = last.is_some_and(|(cell, hash, at)| cell == now.0 && hash == now.1 && now.2.wrapping_sub(at) < 10_000);
        *last = Some(now);
        same
    })
}

thread_local! {
    static EXT_GAP: Cell<i32> = const { Cell::new(-1) }; // an app dragged in from outside: the gap it would fill, -1 none
    static EXT_APP: Cell<i32> = const { Cell::new(-1) }; // -1 not known yet, 0 a document, 1 an app
    static EXT_DATA: RefCell<Option<IDataObject>> = const { RefCell::new(None) }; // the drag's data, to read the names from
}

/// Whether the drag in flight is an app. The names are read on the first hover rather than on entry: a source may only
/// render its file list once the target has asked for it, and the answer decides between "opens in this app" and "joins
/// the row".
fn ext_is_app() -> bool {
    match EXT_APP.get() {
        1 => return true,
        0 => return false,
        _ => {}
    }
    let files = EXT_DATA.with_borrow(|d| d.as_ref().map(|o| unsafe { files_of(o) }).unwrap_or_default());
    note(&format!("hover files={files:?}"));
    if files.is_empty() {
        return false; // nothing to judge yet: the next hover asks again
    }
    let app = files.iter().all(|f| is_app_file(f));
    EXT_APP.set(i32::from(app));
    app
}

/// Whether a dropped path is an app rather than a document: a shortcut, an exe, a web shortcut. Such a drop adds the app to
/// the dock — the row opens a gap for it — while a document dropped on an icon is opened by that app.
fn is_app_file(path: &str) -> bool {
    let p = path.to_lowercase();
    p.ends_with(".lnk") || p.ends_with(".exe") || p.ends_with(".url") || p.ends_with(".appref-ms")
}

/// The gap an incoming app would be inserted in (0..=apps()): before the first icon, between two, or after the last.
fn gap_at(x: i32) -> i32 {
    let (cell, gap, pad, _) = metrics();
    ((x - pad + gap / 2) / (cell + gap)).clamp(0, apps())
}

thread_local! {
    static DOCK: Cell<HWND> = const { Cell::new(null_mut()) };
    static PEEK: Cell<bool> = const { Cell::new(false) }; // the pill is down to its sliver for a fullscreen app
    static DOCK_Y: Cell<i32> = const { Cell::new(i32::MIN) }; // where the pill is now, so the slide can step from it
    static CREATED: Cell<u64> = const { Cell::new(0) }; // when the window was made: its first seconds repaint on every tick
    static HOT: Cell<i32> = const { Cell::new(NONE) }; // the slot under the pointer (a BTNS index, TRASH, or NONE)
    static KEY: Cell<u64> = const { Cell::new(0) }; // what the last frame was drawn from: redraw only when it changes
    static PRESS: Cell<(i32, i32, i32)> = const { Cell::new((NONE, 0, 0)) }; // the cell the left button went down on, and where
    static DRAG: Cell<(i32, i32)> = const { Cell::new((NONE, 0)) }; // the cell being dragged and the pointer's x
    static DROP: RefCell<Option<windows::Win32::System::Ole::IDropTarget>> = const { RefCell::new(None) }; // the OLE drop target
}

use windows::{
    core::{Ref, implement},
    Win32::{
        Foundation::{HWND as WHWND, POINTL},
        System::{
            Com::{CoTaskMemFree, DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium},
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH},
    },
};
/// The pill as an OLE drop target. A `DragAcceptFiles` window is not a target for the shell's own drag loop, which is what
/// Windows uses everywhere: without this the window behind the pill takes the file and moves it to the Desktop.
#[implement(IDropTarget)]
struct Dropper {
    hwnd: HWND,
}

impl Dropper {
    /// Screen x of the pill's left edge.
    fn left(&self) -> i32 {
        let mut r: RECT = unsafe { zeroed() };
        unsafe { GetWindowRect(self.hwnd, &mut r) };
        r.left
    }
    /// Lights the cell under the pointer and says what a drop there would do: a copy into the app, a move into the trash.
    /// An app coming in from outside is another gesture — it joins the row, so the row opens a gap where it would land.
    fn over(&self, pt: &POINTL, eff: *mut DROPEFFECT) {
        let x = pt.x - self.left();
        if ext_is_app() {
            let g = gap_at(x);
            let mut redraw = EXT_GAP.replace(g) != g;
            redraw |= HOT.replace(NONE) != NONE;
            if redraw {
                unsafe { InvalidateRect(self.hwnd, null(), 0) };
            }
            unsafe { *eff = DROPEFFECT_COPY };
            return;
        }
        if EXT_GAP.replace(-1) >= 0 {
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
        let i = unsafe { hit(self.hwnd, x) };
        if HOT.replace(i) != i {
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
        unsafe {
            *eff = if is_dev(i) {
                DROPEFFECT_NONE // a drive's cell takes no drop: it is a door, not a folder
            } else if i == TRASH {
                DROPEFFECT_MOVE
            } else if i != NONE {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
    }
}

impl IDropTarget_Impl for Dropper_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        EXT_DATA.with_borrow_mut(|d| *d = data.as_ref().cloned());
        EXT_APP.set(-1);
        EXT_GAP.set(-1);
        self.over(pt, eff);
        Ok(())
    }
    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.over(pt, eff);
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        EXT_GAP.set(-1);
        EXT_APP.set(-1);
        EXT_DATA.with_borrow_mut(|d| *d = None);
        HOT.set(NONE);
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
        Ok(())
    }
    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, eff: *mut DROPEFFECT) -> windows::core::Result<()> {
        let x = pt.x - self.left();
        // where the preview opened the gap; a drop that never hovered (the data arrived only at the drop) falls back to the
        // cell under the pointer, so an app never lands at the front of the row by accident
        let gap = if EXT_GAP.get() >= 0 { EXT_GAP.get() } else { gap_at(x) };
        EXT_GAP.set(-1);
        EXT_APP.set(-1);
        EXT_DATA.with_borrow_mut(|d| *d = None);
        let i = unsafe { hit(self.hwnd, x) };
        let files: Vec<String> = match data.as_ref() {
            Some(obj) => unsafe { files_of(obj) },
            None => Vec::new(),
        };
        let app = !files.is_empty() && files.iter().all(|f| is_app_file(f));
        log_drop(i, pt, &files);
        // The shell can hand the same drop over twice (OLE target and the legacy message); the second one must not act.
        if files.is_empty() || repeat(i, &files) {
            unsafe { *eff = DROPEFFECT_NONE };
            HOT.set(NONE);
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
            return Ok(());
        }
        // an app dropped anywhere on the pill joins the row at the gap the preview showed, whatever pin sits under it
        if app {
            unsafe {
                *eff = DROPEFFECT_COPY;
                pin_at_gap(&files, gap);
                HOT.set(NONE);
                InvalidateRect(self.hwnd, null(), 0);
            }
            return Ok(());
        }
        unsafe {
            *eff = if is_dev(i) {
                DROPEFFECT_NONE
            } else if i == TRASH {
                DROPEFFECT_MOVE
            } else if i != NONE {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
            if is_dev(i) {
                // a drive's cell is a door: a file dropped on it is left alone
            } else if i == TRASH {
                recycle(&files);
            } else if i != NONE {
                // Not here: the shell is still in its drag loop, and a process started from inside it never shows up.
                PENDING.with_borrow_mut(|p| p.extend(files.iter().map(|f| (i, f.clone()))));
                PostMessageW(self.hwnd, OPEN_DROPPED, 0, 0);
            } else {
                files.iter().for_each(|f| pin_exe(f, ""));
                refresh_buttons();
            }
            HOT.set(NONE);
            InvalidateRect(self.hwnd, null(), 0);
        }
        Ok(())
    }
}

/// Pins every dropped app and moves each new pin to the gap it was dropped on, so a drop between two icons lands there.
unsafe fn pin_at_gap(files: &[String], gap: i32) {
    let mut at = gap.max(0);
    for f in files {
        let before = apps();
        pin_exe(f, "");
        refresh_buttons();
        if apps() > before {
            let from = apps(); // a pin joins at the end of the row: from there it is moved into the gap
            reorder(from, (at + 1).min(from));
            at = (at + 1).min(apps());
        }
    }
}

/// One line per drop on the pill, in %TEMP%\topbar-dock.log: the cell it landed on, the point and the files. A drop that
/// reaches nothing is otherwise silent, and the shell has already taken the file back by the time Drop returns.
fn log_drop(i: i32, pt: &POINTL, files: &[String]) {
    note(&format!("drop cell={i} pt={},{} files={files:?}", pt.x, pt.y));
}

/// One line into %TEMP%\topbar-dock.log, the only place a drop can explain itself: the shell has already taken the file
/// back by the time the handler returns, and a wrong branch looks exactly like nothing at all.
pub(crate) fn note(text: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("topbar-dock.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 200_000) {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:>8} {text}", unsafe { GetTickCount64() % 100_000_000 });
    }
}

/// The paths a drag carries. Most sources render CF_HDROP; a drag that starts on a Start-menu entry, a search result or a
/// jump list carries only the shell's item list, and reading that is the difference between "joined the row" and nothing.
unsafe fn files_of(data: &IDataObject) -> Vec<String> {
    let files = files_from_hdrop(data);
    if files.is_empty() {
        return files_from_items(data);
    }
    files
}

/// The file names in a drop's data object (CF_HDROP), released again before returning.
unsafe fn files_from_hdrop(data: &IDataObject) -> Vec<String> {
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let Ok(mut med) = data.GetData(&fmt) else { return Vec::new() };
    let hd: HDROP = med.u.hGlobal.0;
    let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
    let files: Vec<String> = (0..n)
        .map(|i| {
            let len = DragQueryFileW(hd, i, null_mut(), 0) as usize;
            let mut b = vec![0u16; len + 1];
            DragQueryFileW(hd, i, b.as_mut_ptr(), b.len() as u32);
            String::from_utf16_lossy(&b[..len])
        })
        .collect();
    ReleaseStgMedium(&mut med);
    files
}

/// The paths behind a drag's item list, asked one item at a time: an entry without a file of its own (a store app, a search
/// answer) simply contributes nothing, and the rest still join the row.
unsafe fn files_from_items(data: &IDataObject) -> Vec<String> {
    let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) else { return Vec::new() };
    let Ok(n) = items.GetCount() else { return Vec::new() };
    let mut files = Vec::new();
    for i in 0..n {
        let Ok(item) = items.GetItemAt(i) else { continue };
        let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else { continue };
        let path = String::from_utf16_lossy(name.as_wide());
        CoTaskMemFree(Some(name.0 as *const _));
        if !path.is_empty() {
            files.push(path);
        }
    }
    files
}

/// The dock takes the app buttons away from the bar: macOS themes only, and only with the bar at the top (otherwise the two
/// would sit on the same edge).
pub(crate) fn wanted() -> bool {
    style().mac_like() && at_top()
}

/// How many app buttons the dock shows: every button but Start, which stays on the menu bar.
fn apps() -> i32 {
    BTNS.with_borrow(|b| b.len() as i32 - 1).max(0)
}

thread_local! {
    static SCALE: Cell<(i32, u64)> = const { Cell::new((-1, 0)) }; // the desktop's icon scale, and when it was read
}

/// The icon size of the wallpaper's icons, so that the dock's icons are exactly as big as the ones on the desktop: the same
/// setting rust-explorer keeps (75 / 85 / 100 / 125 %, 100 unless the user changed it).
fn desktop_scale() -> i32 {
    let (v, at) = SCALE.get();
    let now = unsafe { GetTickCount64() };
    if v >= 0 && now.saturating_sub(at) < 2_000 {
        return v;
    }
    let v = std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join(r"rust-explorer\desktop-scale.txt"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|v| [75, 85, 100, 125].contains(v))
        .unwrap_or(100);
    SCALE.set((v, now));
    v
}

/// One dock icon: the desktop's icon scale applied to a base a step under the 32 px the wallpaper's icons rest on, so the
/// pill reads lighter than the taskbar it replaces. The size is crisp because it is never scaled here: the shell renders the
/// icon file's artwork at exactly this many pixels (`icon_at_path` asks `IShellItemImageFactory` for that size), and what the
/// row draws is that bitmap, one to one.
fn icon_px() -> i32 {
    sc((28 * desktop_scale() + 50) / 100).max(1)
}

/// (cell side, gap between cells, padding at both ends, dock height): the cell and the pill grow with the icon.
fn metrics() -> (i32, i32, i32, i32) {
    let ic = icon_px();
    let cell = ic + sc(12);
    (cell, sc(6), sc(12), cell + sc(12))
}

/// The hairline and the air on both of its sides, before the trash.
fn sep_w() -> i32 {
    sc(15)
}

/// The pinned apps at the head of the row: an app that is only running stands after them, past a hairline of its own, so
/// the shortcuts and the windows that are open read as two groups.
fn pin_end() -> i32 {
    let n = apps().max(0) as usize;
    BTNS.with_borrow(|b| b.iter().skip(1).take(n).take_while(|b| b.pin.is_some()).count() as i32)
}

/// Whether the row is cut in two: pinned apps first, then the ones that are only running.
fn cut(n: i32) -> bool {
    let p = pin_end();
    p > 0 && p < n
}

/// Left edge of cell `p` of the row: the apps first (`0..n`), then the trash at `n`, then a hot-plug drive at `n + 1 + j`,
/// pushed right past the hairline.
fn cell_at(p: i32, n: i32) -> i32 {
    let (cell, gap, pad, _) = metrics();
    // a row with two groups carries one more hairline: everything past it moves over by that room (the trash and the drives
    // stand past every pin either way)
    let extra = if cut(n) && (p >= pin_end() || p > n) { sep_w() } else { 0 };
    if p < n {
        pad + p * (cell + gap) + extra
    } else {
        pad + n * (cell + gap) - gap + sep_w() + gap + extra + (p - n) * (cell + gap)
    }
}

/// Left edge of cell `p` of the row as it stands now.
fn cell_x(p: i32) -> i32 {
    cell_at(p, apps())
}

/// Left edge of the j-th hot-plug drive's cell: the drives stand after the trash, in drive-letter order.
fn dev_x(j: i32) -> i32 {
    cell_at(apps() + 1 + j, apps())
}

/// The whole pill: every app cell, the hairline, the trash, and a cell per hot-plug drive.
fn width(n: i32) -> i32 {
    if n <= 0 {
        0
    } else {
        let (cell, _, pad, _) = metrics();
        cell_at(n + hotplug::count() as i32, n) + cell + pad
    }
}

/// The 炫彩 underlay itself (the rainbow's colour at a point of a plate) lives in the shared style module: the bar above and the
/// desktop's boxes lay the very same rainbow under their plates, so one copy of the colour stops keeps them from drifting apart.
use i18n::style::{aurora_at, aurora_mix};

/// How much rainbow the pill takes, 0-100: the same rule the bar above follows — the macOS shape with a dark palette wears it,
/// any other look carries it off — so one switch (个性化 › 炫彩打底) lights both. Read on every paint and in `key()`, so turning
/// the switch over repaints the pill at once instead of waiting for the pointer.
fn underlay() -> u8 {
    if i18n::style::dark_macos() { i18n::style::aurora() } else { 0 }
}

/// `c` in 0xRRGGBB, the order of a DIB pixel: a palette colour is a COLORREF, red and blue the other way round.
fn to_rgb(c: u32) -> u32 {
    ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)
}

/// What the dock is showing now, so that a change (launch, close, hover) is the only reason to repaint it.
fn key() -> u64 {
    let mut h = HOT.get() as u32 as u64;
    h = h.wrapping_mul(1_000_003).wrapping_add(pin_end() as u64); // a running app opens or closes: the row is cut elsewhere
    h = h.wrapping_mul(1_000_003).wrapping_add((!style().light()) as u64); // light / dark swap
    h = h.wrapping_mul(1_000_003).wrapping_add(u64::from(underlay()) + 1); // 炫彩打底: the pill repaints when the rainbow is switched
    h = h.wrapping_mul(1_000_003).wrapping_add(bin_full() as u64);
    h = h.wrapping_mul(1_000_003).wrapping_add((EXT_GAP.get() + 1) as u64); // an app dragged in opens a gap in the row
    // the trash icons arrive from the helper: a frame drawn before them must not stay
    h = h.wrapping_mul(1_000_003).wrapping_add(BIN_IC_EMPTY.load(Ordering::Relaxed) as u64);
    h = h.wrapping_mul(1_000_003).wrapping_add(BIN_IC_FULL.load(Ordering::Relaxed) as u64);
    h = h.wrapping_mul(1_000_003).wrapping_add(icon_px() as u64); // the desktop's icon size changed: the icons must follow
    // a stick plugged in or pulled out: one cell more or less, and one more icon on it
    h = h.wrapping_mul(1_000_003).wrapping_add(hotplug::count() as u64 + 1);
    for d in hotplug::list() {
        h = h.wrapping_mul(1_000_003).wrapping_add(d.letter as u64).wrapping_add(d.label.len() as u64);
    }
    h = h.wrapping_mul(1_000_003).wrapping_add(u64::from(rustshell_common::style::dock_icon_shadow())); // 设置 › Dock 图标阴影
    BTNS.with_borrow(|b| {
        for b in b.iter().skip(1) {
            h = h.wrapping_mul(1_000_003).wrapping_add(b.wins.len() as u64 + 1);
            h = h.wrapping_mul(1_000_003).wrapping_add(b.wins.first().map_or(0, |&w| w as usize as u64));
            // an app that starts or stops asking for attention (a new message, the message being read) wears its badge or not
            h = h.wrapping_mul(1_000_003).wrapping_add(u64::from(FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))) || unsafe { tray_attention(b) }));
            // the icons arrive after the buttons do: without them in the key the first, empty frame would stay
            let pin = b.pin.and_then(|p| PINS.with_borrow(|pins| pins.get(p).map(|p| p.icon as usize as u64))).unwrap_or(0);
            h = h.wrapping_mul(1_000_003).wrapping_add(pin).wrapping_add(b.icon as usize as u64);
        }
    });
    h
}

// The trash is the one thing the pill cannot answer itself: the shell is asked, and the shell can take seconds on a cold
// machine (a first logon, a big bin). Asking from the drawing thread froze the whole bar — the first pill came up half a
// minute late — so a helper thread asks and the frames read what it found. These are its findings, shared across threads.
static BIN_N: AtomicI32 = AtomicI32::new(-1); // items in the trash, -1 while unknown
static BIN_AT: AtomicU64 = AtomicU64::new(0); // when that was read
static BIN_BUSY: AtomicBool = AtomicBool::new(false); // a read is in flight
static BIN_IC_EMPTY: AtomicUsize = AtomicUsize::new(0); // the shell's icon for an empty bin, once loaded
static BIN_IC_FULL: AtomicUsize = AtomicUsize::new(0); // and for a full one

/// Asks the shell how many items the trash holds, and loads its two icons, on a thread of its own: the answer is a slow
/// one, and the pill must not wait for it.
fn read_bin() {
    std::thread::spawn(|| {
        // the two icons first: they are cheap, and the pill must not stand there with an empty trash cell while the count
        // below waits for a busy shell
        for (full, slot) in [(true, &BIN_IC_FULL), (false, &BIN_IC_EMPTY)] {
            if slot.load(Ordering::Relaxed) != 0 {
                continue;
            }
            let mut info: SHSTOCKICONINFO = unsafe { zeroed() };
            info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
            let id = if full { SIID_RECYCLERFULL } else { SIID_RECYCLER };
            if unsafe { SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_LARGEICON, &mut info) } == 0 {
                slot.store(info.hIcon as usize, Ordering::Relaxed);
            }
        }
        let mut q: SHQUERYRBINFO = unsafe { zeroed() };
        q.cbSize = size_of::<SHQUERYRBINFO>() as u32;
        let n = unsafe { if SHQueryRecycleBinW(null(), &mut q) == 0 { q.i64NumItems.clamp(0, i32::MAX as i64) as i32 } else { 0 } };
        BIN_N.store(n, Ordering::Relaxed);
        BIN_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
        BIN_BUSY.store(false, Ordering::Relaxed);
    });
}

/// Sets off a read unless one is already running.
fn ask_bin() {
    if !BIN_BUSY.swap(true, Ordering::Relaxed) {
        read_bin();
    }
}

/// What the trash holds, as of the last read: asked once a minute, never read on this thread.
fn bin_full() -> bool {
    let (n, at) = (BIN_N.load(Ordering::Relaxed), BIN_AT.load(Ordering::Relaxed));
    let now = unsafe { GetTickCount64() };
    if n < 0 || now.saturating_sub(at) >= 60_000 {
        ask_bin();
    }
    n > 0
}

/// The shell's trash icon, empty or full: whatever the helper has loaded so far, nothing on the first frames.
fn bin_icon(full: bool) -> HICON {
    let slot = if full { &BIN_IC_FULL } else { &BIN_IC_EMPTY };
    let ic = slot.load(Ordering::Relaxed);
    if ic == 0 {
        ask_bin(); // not here yet: it arrives on the next repaint, which the key change brings
        return null_mut();
    }
    ic as HICON
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

unsafe fn make() -> HWND {
    let hi = GetModuleHandleW(null());
    let class = wide("topbar_dock");
    // layered from here on: the frame is composed with its own alpha (see `compose`), so the glass can be translucent and
    // the icons stay opaque. The rounded corners stay the window's region, and the soft shadow the system drew around a
    // shaped window is gone with the layering — a translucent pill reads against the wallpaper without it.
    RegisterClassW(&WNDCLASSW { style: 0, lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    let hw = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
    CREATED.set(GetTickCount64());
    // files dragged from a window land on an icon (the app opens them) or on the trash (they are deleted to it): the OLE
    // target is what the shell's drag loop looks for; DragAcceptFiles stays for the legacy sources that post WM_DROPFILES
    let target: IDropTarget = Dropper { hwnd: hw }.into();
    let ole = OleInitialize(None); // the drop target needs COM on this thread; a second call is harmless (S_FALSE)
    let reg = RegisterDragDrop(WHWND(hw), &target);
    note(&format!("ole={} RegisterDragDrop ok={} err={:#x}", ole.is_ok(), reg.is_ok(), reg.as_ref().err().map_or(0, |e| e.code().0)));
    if reg.is_ok() {
        DROP.set(Some(target));
    }
    DragAcceptFiles(hw, 1);
    for m in [WM_DROPFILES, 0x49 /* WM_COPYGLOBALDATA */] {
        ChangeWindowMessageFilterEx(hw, m, MSGFLT_ALLOW, null_mut());
    }
    DOCK.set(hw);
    hw
}

thread_local! {
    static SLIDE_ON: Cell<bool> = const { Cell::new(false) }; // the fast slide timer (9) runs
}

thread_local! {
    static MAG: Cell<HWND> = const { Cell::new(null_mut()) }; // the magnified copy of the hovered icon, drawn above the pill
    /// Which cell that copy shows (NONE when the pointer is on none) and how far its grow has run.
    static MAG_CELL: Cell<i32> = const { Cell::new(NONE) };
    static MAG_STEP: Cell<i32> = const { Cell::new(MAG_STEPS) };
}
/// Frames of the grow, and their timer: five 12 ms steps read as a lift rather than as a jump.
const MAG_STEPS: i32 = 5;
const MAG_TIMER: usize = 10;

/// The window the magnified icon is drawn on. A layered popup of its own, because the pill is a plain shaped window: an icon
/// drawn past its top edge would drag a rectangle of the pill out with it, and the pill is to keep the height it has.
unsafe fn make_mag() -> HWND {
    let hi = GetModuleHandleW(null());
    let class = wide("topbar_dock_mag");
    RegisterClassW(&WNDCLASSW { style: 0, lpfnWndProc: Some(DefWindowProcW), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() });
    let m = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        class.as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    MAG.set(m);
    m
}

/// Takes the magnified copy off the screen, and the name it carries.
fn stop_mag() {
    let was = MAG_CELL.get();
    MAG_CELL.set(NONE);
    MAG_STEP.set(MAG_STEPS);
    unsafe { hide_dock_tip() };
    let m = MAG.get();
    // the row left that cell's own icon out while the copy stood over it: ask for a paint so it comes back
    if was != NONE {
        unsafe {
            let d = DOCK.get();
            if !d.is_null() {
                InvalidateRect(d, null(), 0);
            }
        }
    }
    if m.is_null() {
        return;
    }
    unsafe {
        KillTimer(DOCK.get(), MAG_TIMER);
        if IsWindowVisible(m) != 0 {
            ShowWindow(m, SW_HIDE);
        }
    }
}

/// The hovered icon at twice the resting size, on the layered window above the pill. Its bottom stays on the row's baseline,
/// so it grows upward and stands above the pill while the pill itself stays as tall as it was. The copy is drawn from the
/// largest frame the app has (256 px where it has one), never from the 32 px one the row uses: an upscaled 32 would be mush
/// at 64, and this is the one place where the picture is larger than the frame painted at rest.
unsafe fn update_mag() {
    let dock = DOCK.get();
    let hot = HOT.get();
    if dock.is_null() || hot == NONE || PEEK.get() || DRAG.get().0 != NONE {
        stop_mag();
        return;
    }
    let (cell, _, _, h) = metrics();
    let mut wr: RECT = zeroed();
    if is_dev(hot) {
        // a drive keeps the row's size, but its name goes up over the pill, as the trash's does
        let d = hotplug::list().into_iter().nth(dev_j(hot) as usize);
        stop_mag();
        if let Some(d) = d {
            GetWindowRect(dock, &mut wr);
            let cx = wr.left + dev_x(dev_j(hot)) + cell / 2;
            // the letter, then the room on the volume: a stick's icon says nothing about how full it is
            dock_tip(format!("{}   {}", d.title(), d.fill()), cx, wr.top - sc(6));
        }
        return;
    }
    if hot == TRASH {
        // the trash keeps the row's size, but its name still goes up over the pill
        stop_mag();
        GetWindowRect(dock, &mut wr);
        let cx = wr.left + cell_at(apps(), apps()) + cell / 2;
        dock_tip(t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站").into(), cx, wr.top - sc(6));
        return;
    }
    if !rustshell_common::style::dock_magnify() {
        // switched off in Settings (个性化 › Dock 图标放大): the icon keeps the row's size, its name still shows
        stop_mag();
        GetWindowRect(dock, &mut wr);
        let cx = wr.left + cell_at(hot - 1, apps()) + cell / 2;
        dock_tip(tip_text(hot), cx, wr.top - sc(6));
        return;
    }
    if MAG_CELL.replace(hot) != hot {
        MAG_STEP.set(0); // a newly hovered cell starts from the size the row draws
    }
    let base = icon_px();
    let big = base * 2;
    let step = (MAG_STEP.get() + 1).min(MAG_STEPS);
    MAG_STEP.set(step);
    let isz = base + (big - base) * step / MAG_STEPS;
    let bm = BTNS.with_borrow(|b| {
        b.get(hot as usize).map_or(null_mut(), |b| match b.pin {
            Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| pin_big_icon(&p.lnk, &p.target))),
            None => {
                let exe = b.wins.first().map_or(String::new(), |&w| exe_of(w));
                big_icon(&exe)
            }
        })
    });
    let m = {
        let m = MAG.get();
        if m.is_null() {
            make_mag()
        } else {
            m
        }
    };
    GetWindowRect(dock, &mut wr);
    let cx = wr.left + cell_at(hot - 1, apps()) + cell / 2;
    let baseline = wr.top + (h - cell) / 2 + cell / 2 + base / 2; // the resting icons' bottom edge
    let (x, y) = (cx - isz / 2, baseline - isz);
    // the cell's badge comes along with the growth: the copy covers the icon the row drew, badge and all
    let att = BTNS.with_borrow(|b| b.get(hot as usize).is_some_and(|b| attention_of(b, GetForegroundWindow())));
    if m.is_null() || bm.is_null() || !layered_icon_marked(m, bm, isz, x, y, att) {
        stop_mag();
        return;
    }
    SetWindowPos(m, HWND_TOPMOST, x, y, isz, isz, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    if step < MAG_STEPS {
        SetTimer(dock, MAG_TIMER, 12, None);
    } else {
        KillTimer(dock, MAG_TIMER);
        // the icon has reached its size: the app's name goes above it, as on a Mac
        dock_tip(tip_text(hot), cx, y - sc(6));
    }
}

/// How much of the pill stays on screen while it is down for a fullscreen app: enough to see and to aim at.
fn peek_h() -> i32 {
    sc(6)
}

/// Whether the window in front takes the whole screen — a fullscreen app, or a maximized one, which on this shell stops at
/// our own bar and so never counts as fullscreen. Only then does the pill step down: a window that merely reaches over it
/// keeps the pill where it is, floating on top, as the dock does on a Mac.
unsafe fn crowded(x: i32, w: i32, y: i32) -> bool {
    // the window this bar answers for, which is the one in front of this screen even while another screen holds the focus
    let fg = appmenu::front();
    if fg.is_null() || fg == DOCK.get() || fg == BAR.load(Relaxed) as HWND || IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
        return false;
    }
    // a window that handed its bar over is no longer maximized in the system's eyes, but it covers the screen all the same
    if IsZoomed(fg) == 0 && !appmenu::holds(fg) {
        return false;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(fg, cls.as_mut_ptr(), 64).max(0) as usize;
    if matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "topbar" | "topbar_dock") {
        return false;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(fg, &mut r);
    let cx = x + w / 2; // the pill's centre column: a window over it is what pushes the pill down
    let hit = r.left < cx && r.right > cx && r.bottom > y;
    hit
}

/// Creates, places, shows or hides the dock after the bar's every tick: it follows the style, the app buttons and the monitor.
/// A fullscreen app owns the whole screen: the pill then steps down to a thin sliver on the screen's edge, which brings it back
/// up while the pointer reaches for it and lets it down again when the pointer leaves.
pub(crate) unsafe fn sync() {
    let hw = DOCK.get();
    if !wanted() || apps() <= 0 {
        stop_mag();
        if !hw.is_null() && IsWindowVisible(hw) != 0 {
            ShowWindow(hw, SW_HIDE);
        }
        if SLIDE_ON.replace(false) && !hw.is_null() {
            KillTimer(hw, 9);
        }
        PEEK.set(false);
        DOCK_Y.set(i32::MIN);
        return;
    }
    let hw = if hw.is_null() { make() } else { hw };
    if hw.is_null() {
        return;
    }
    // an app dragged in opens one more cell for the length of the drag, so the gap it would fill has room
    let (w, h) = (width(apps() + i32::from(EXT_GAP.get() >= 0)), metrics().3);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(BAR.load(Relaxed) as HWND, MONITOR_DEFAULTTONEAREST), &mut mi);
    let x = mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - w) / 2;
    let down = mi.rcMonitor.bottom - h; // where it rests when nothing is fullscreen: flush with the screen's edge
    let away = mi.rcMonitor.bottom - peek_h(); // down to a sliver: the rest is below the screen
    let mut r: RECT = zeroed();
    GetWindowRect(hw, &mut r);
    let mut fresh = false; // just placed or just shown: its first frame must not wait for a change of `key()`
    // the sliver and the pill alike keep it up while the pointer is on them, so it never runs away from the hand
    let blocked = FULLSCREEN.load(Relaxed) || crowded(x, w, down); // a fullscreen app, or any window lying over the pill
    let target = if blocked {
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        let reach = p.y >= mi.rcMonitor.bottom - peek_h() && p.x >= x - sc(24) && p.x < x + w + sc(24);
        let held = !PEEK.get() && p.y >= r.top && p.y < r.bottom && p.x >= r.left && p.x < r.right;
        if reach || held {
            down
        } else {
            away
        }
    } else {
        down
    };
    // the slide: half of what is left each frame, snapped once it is a couple of pixels away. A reach for the edge jumps most
    // of the way on the first frame instead: the pointer is already there, and half a glide reads as a late answer
    let cur = if DOCK_Y.get() == i32::MIN { r.top } else { DOCK_Y.get() };
    let left = target - cur;
    let rising = target == down && cur == away;
    let y = if left.abs() <= 3 {
        target
    } else if rising {
        cur + left * 3 / 4
    } else {
        cur + left / 2
    };
    DOCK_Y.set(y);
    // the pointer is watched every frame while a window owns the screen or the pill is moving: waiting for the bar's 250 ms
    // tick before the slide even starts is what made a reach feel half a beat late
    if y != target || blocked {
        if !SLIDE_ON.replace(true) {
            SetTimer(hw, 9, 15, None);
        }
    } else if SLIDE_ON.replace(false) {
        KillTimer(hw, 9);
    }
    let peek = y >= away; // fully down: only the sliver is on screen, and it must not answer clicks
    PEEK.set(peek);
    if (r.left, r.top, r.right - r.left, r.bottom - r.top) != (x, y, w, h) {
        SetWindowPos(hw, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        // the rounded corners are the window's shape, so the wallpaper shows through them (the frame itself is composed
        // with its own alpha: translucent glass, opaque icons)
        SetWindowRgn(hw, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(22), sc(22)), 1);
        fresh = true;
    } else if IsWindowVisible(hw) == 0 {
        ShowWindow(hw, SW_SHOWNOACTIVATE);
        fresh = true;
    }
    if peek && HOT.replace(NONE) != NONE {
        fresh = true; // nothing is hovered while the pill is away
        stop_mag();
    }
    // a pointer that left without a leave message (a jump, or the pill shown under a still cursor) would leave one icon lit:
    // the tick clears the light as soon as the real cursor is elsewhere
    if HOT.get() != NONE {
        let mut p: POINT = zeroed();
        let mut c: RECT = zeroed();
        GetCursorPos(&mut p);
        GetClientRect(hw, &mut c);
        let pt = POINT { x: p.x - r.left, y: p.y - r.top };
        let inside = pt.x >= c.left && pt.x < c.right && pt.y >= c.top && pt.y < c.bottom;
        if !inside && HOT.replace(NONE) != NONE {
            InvalidateRect(hw, null(), 0);
            stop_mag();
        }
    }
    let k = key();
    // A window that has just been made can reach the screen before its pins and icons are loaded, and nothing would repaint
    // it afterwards (`key()` only reports changes). For the first seconds every tick paints it again, so it cannot stay blank.
    let young = CREATED.get() != 0 && GetTickCount64().wrapping_sub(CREATED.get()) < 6000;
    if fresh || young || KEY.replace(k) != k {
        if fresh || young {
            // A fresh pill is on screen at once and above whatever window went topmost meanwhile: the restarted desktop paints
            // the wallpaper over the dock's spot, and an invalidate alone leaves the pill blank until something else redraws
            // it. Redrawing it now is what makes the icons show up without waiting for a hover.
            SetWindowPos(hw, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            RedrawWindow(hw, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW | RDW_ERASE);
        } else {
            InvalidateRect(hw, null(), 0);
        }
    }
}

/// The slot under client x: a BTNS index, TRASH, a drive cell (`DEV - j`), or NONE.
unsafe fn hit(_hwnd: HWND, x: i32) -> i32 {
    let (cell, _, _, _) = metrics();
    let n = apps();
    for i in 0..n {
        let cx = cell_at(i, n);
        if x >= cx && x < cx + cell {
            return i + 1;
        }
    }
    let tx = cell_at(n, n);
    if x >= tx && x < tx + cell {
        return TRASH;
    }
    for j in 0..hotplug::count() as i32 {
        let dx = dev_x(j);
        if x >= dx && x < dx + cell {
            return DEV - j;
        }
    }
    NONE
}

/// The gap an icon released at client x would be dropped in (0..=apps()-1), the index `reorder` takes after adding one.
unsafe fn drop_cell(x: i32) -> i32 {
    let (cell, gap, pad, _) = metrics();
    ((x - pad + gap / 2) / (cell + gap)).clamp(0, (apps() - 1).max(0))
}

/// Whether the button can be moved: only a pinned app lives in an order the bar keeps (a running app's button just stands
/// where its pin is, or at the end).
fn movable(i: i32) -> bool {
    BTNS.with_borrow(|b| b.get(i as usize).is_some_and(|b| b.pin.is_some()))
}

/// Puts the dragged pin where it was dropped and saves the new order with the bar's own list, so the menu bar's buttons and
/// the next start of the bar show it too.
unsafe fn reorder(from: i32, to: i32) {
    if from == to {
        return;
    }
    let keys = BTNS.with_borrow(|b| (b.get(from as usize).and_then(key_for_button), b.get(to as usize).and_then(key_for_button)));
    if let (Some(a), Some(b)) = keys {
        reorder_buttons(a, b);
        save_button_order();
    }
}

/// Opens the Recycle Bin: our own window when it is installed, the shell's folder otherwise.
unsafe fn open_bin() {
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let exe = PathBuf::from(pf).join(r"rust-explorer\rust-explorer.exe");
        if exe.is_file() {
            AllowSetForegroundWindow(u32::MAX);
            let _ = Command::new(exe).arg("--bin").creation_flags(NO_WINDOW).spawn();
            return;
        }
    }
    ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("explorer.exe").as_ptr(), wide("shell:RecycleBinFolder").as_ptr(), null(), SW_SHOWNORMAL);
}

/// Deletes dropped files to the Recycle Bin (restorable), the way a drop on the trash ends on a Mac.
unsafe fn recycle(files: &[String]) {
    let mut from: Vec<u16> = Vec::new();
    for f in files {
        from.extend(f.encode_utf16());
        from.push(0);
    }
    if from.is_empty() {
        return;
    }
    from.push(0); // the shell's list ends with an empty name
    let mut op: SHFILEOPSTRUCTW = zeroed();
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
    SHFileOperationW(&mut op);
    BIN_N.store(-1, Ordering::Relaxed); // the count is read again: the bin's icon has to show the new state
    ask_bin();
}

/// What each cell holds while an icon is dragged: the dragged one is gone from its place, the ones after it close up, and a
/// zero opens where it would land — so the row itself shows the target, the way a Mac's dock does.
fn drag_layout(n: i32, src: i32, to: i32) -> Vec<i32> {
    let mut v: Vec<i32> = (1..=n).filter(|&i| i != src).collect();
    let hole = (to - 1).clamp(0, v.len() as i32) as usize;
    v.insert(hole, 0);
    v
}

/// Which cell holds what while an app from outside hovers over the row: a zero opens at the gap it would fill, and every
/// icon from there on steps one cell right — the same picture an icon dragged inside the row makes.
fn ext_layout(n: i32, g: i32) -> Vec<i32> {
    (0..n + 1).map(|j| if j == g { 0 } else if j < g { j + 1 } else { j }).collect()
}

thread_local! {
    /// The sheets a frame is composed on, kept between frames: a hover moves from cell to cell and every move repaints
    /// the pill.
    static SURF: RefCell<Option<Box<Surf>>> = const { RefCell::new(None) };
}

/// How much of full strength the pill keeps: a sheet of translucent glass over the wallpaper, the icons drawn on top of it
/// at 100 % — that is the one thing the pill may not tint.
const GLASS: u32 = 214; // ~84 %

/// The badge of an app asking for attention: the system red (0x00RRGGBB), the colour a Mac dock's badge wears, and one
/// that reads on a light icon and a dark one alike.
pub(crate) const ATTENTION: u32 = 0x00FF3B30;

/// Where the badge of an icon `px` pixels wide sits: its centre, `(cx, cy)`, and its radius. Kept in the icon's own pixels
/// so the magnified copy wears the same badge at its own size — the corner of the picture, a shade over the edge of it.
pub(crate) fn badge_at(px: i32) -> (i32, i32, i32) {
    let r = (px * 6 / 32).max(2);
    (px - r + px * 2 / 32, r - px * 2 / 32, r)
}

/// A filled disc written straight into a sheet's pixels. A GDI+ fill would not do: both GDI and GDI+ leave the alpha byte
/// of a 32-bit DIB at zero, and `compose` reads that byte as the icon's own coverage, so a badge drawn with a brush would
/// come out invisible. The pixels are composited the way `compose` blends them — over whatever the icon left there, in
/// premultiplied form — and the rim is blended over one pixel so the circle reads round at the icon's size.
pub(crate) unsafe fn disc(at: *mut u32, w: i32, h: i32, cx: i32, cy: i32, r: i32, c: u32) {    let (cr, cg, cb) = (((c >> 16) & 0xff) as u32, ((c >> 8) & 0xff) as u32, (c & 0xff) as u32);
    let rf = r as f32;
    for y in (cy - r).max(0)..=(cy + r).min(h - 1) {
        for x in (cx - r).max(0)..=(cx + r).min(w - 1) {
            let (dx, dy) = ((x - cx) as f32 + 0.5, (y - cy) as f32 + 0.5);
            let cov = (rf + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let a = (cov * 255.0).round() as u32;
            if a == 0 {
                continue;
            }
            let p = at.add((y * w + x) as usize);
            let e = *p;
            let k = 255 - a; // what the icon keeps of itself
            let na = (a + ((e >> 24) & 0xff) * k / 255).min(255);
            let nr = (cr * a / 255 + ((e >> 16) & 0xff) * k / 255).min(na);
            let ng = (cg * a / 255 + ((e >> 8) & 0xff) * k / 255).min(na);
            let nb = (cb * a / 255 + (e & 0xff) * k / 255).min(na);
            *p = (na << 24) | (nr << 16) | (ng << 8) | nb;
        }
    }
}

/// One sheet per layer, each a 32-bit top-down DIB section and the DC it is selected into. `glyph` starts cleared every
/// frame, which is what makes GDI write the icons premultiplied — the format UpdateLayeredWindow reads.
struct Surf {
    w: i32,
    h: i32,
    glass: HDC,
    glass_bmp: HBITMAP,
    glass_at: *mut u32,
    glyph: HDC,
    glyph_bmp: HBITMAP,
    glyph_at: *mut u32,
    out: HDC,
    out_bmp: HBITMAP,
    out_at: *mut u32,
}

impl Drop for Surf {
    fn drop(&mut self) {
        unsafe {
            for dc in [self.glass, self.glyph, self.out] {
                DeleteDC(dc);
            }
            for bmp in [self.glass_bmp, self.glyph_bmp, self.out_bmp] {
                DeleteObject(bmp as HGDIOBJ);
            }
        }
    }
}

/// One sheet: a 32-bit top-down DIB section, the DC it is selected into, and the raw pixels the composition reads.
unsafe fn sheet(w: i32, h: i32) -> Option<(HDC, HBITMAP, *mut u32)> {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down: row 0 is the top of the pill
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut std::ffi::c_void = null_mut();
    let bmp = CreateDIBSection(null_mut(), &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        return None;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        DeleteObject(bmp as HGDIOBJ);
        return None;
    }
    SelectObject(dc, bmp as HGDIOBJ);
    Some((dc, bmp, bits as *mut u32))
}

/// The sheets for a pill this size. Null when GDI would not give them: the pill is then painted the old way, opaque,
/// straight to the window.
unsafe fn surf(w: i32, h: i32) -> *mut Surf {
    SURF.with(|s| {
        let mut hold = s.borrow_mut();
        if hold.as_ref().is_some_and(|x| x.w == w && x.h == h) {
            return hold.as_mut().map_or(null_mut(), |b| &mut **b as *mut Surf);
        }
        *hold = None;
        let mut made = Vec::new();
        while made.len() < 3 {
            match sheet(w, h) {
                Some(x) => made.push(x),
                None => {
                    for (dc, bmp, _) in made {
                        DeleteDC(dc);
                        DeleteObject(bmp as HGDIOBJ);
                    }
                    return null_mut();
                }
            }
        }
        let (out, glyph, glass) = (made.pop().unwrap(), made.pop().unwrap(), made.pop().unwrap());
        *hold = Some(Box::new(Surf {
            w,
            h,
            glass: glass.0,
            glass_bmp: glass.1,
            glass_at: glass.2,
            glyph: glyph.0,
            glyph_bmp: glyph.1,
            glyph_at: glyph.2,
            out: out.0,
            out_bmp: out.1,
            out_at: out.2,
        }));
        hold.as_mut().map_or(null_mut(), |b| &mut **b as *mut Surf)
    })
}

thread_local! {
    static LFONT: Cell<(HFONT, i32)> = const { Cell::new((null_mut(), 0)) }; // the drive letter's font, and the size it was made at
}

/// The font of a drive letter on the pill, at the pill's current scale.
unsafe fn letter_font() -> HFONT {
    let px = sc(11).max(9);
    let (f, at) = LFONT.get();
    if !f.is_null() && at == px {
        return f;
    }
    if !f.is_null() {
        DeleteObject(f as HGDIOBJ);
    }
    let f = CreateFontW(-px, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 5, 0, wide(ui_face()).as_ptr());
    LFONT.set((f, px));
    f
}

/// The drive's letter above its icon. At the dock's size every drive's icon reads the same — two sticks in one hub would be
/// indistinguishable, and neither says which one is `H:` — so the letter stands over the icon in a chip of the accent colour,
/// centred on it, where the eye finds it without leaving the cell. The cell has only a few pixels of air over an icon, so the
/// chip sits on the icon's top edge and overlaps it by a hair rather than floating clear of it.
unsafe fn letter_badge(dc: HDC, r: RECT, isz: i32, letter: char) {
    let s = format!("{letter}:");
    let f = letter_font();
    let (tw, th) = text_size(dc, f, &s);
    if tw <= 0 {
        return;
    }
    let (bw, bh) = (tw + sc(6), th + sc(2));
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let bx = cx - bw / 2; // centred over the icon
    // The chip stands over the icon and hangs onto its top edge, pushed down far enough to read as part of the cell rather than
    // a label floating over it; the pixel of floor keeps it inside the pill at small scales.
    let by = (cy - isz / 2 - bh + sc(10)).max(sc(1));
    fill(dc, rect(bx, by, bx + bw, by + bh), mix(pal().accent, 0x000000, 0.18), bh / 2);
    let old = SelectObject(dc, f as HGDIOBJ);
    let bk = SetBkMode(dc, TRANSPARENT as i32); // an opaque background would slab the chip white and take the letter with it
    SetTextColor(dc, 0xFFFFFF);
    let w = wide(&s);
    let mut tr = rect(bx, by - sc(1), bx + bw, by + bh - sc(1)); // a hair up on the chip: the letter's own descender row is empty
    DrawTextW(dc, w.as_ptr(), s.chars().count() as i32, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SetBkMode(dc, bk);
    SelectObject(dc, old);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let (cw, ch) = (cr.right.max(1), cr.bottom.max(1));
    // The pill is composed off screen and handed over in one call (see `compose`): the glass and the icons are separate
    // sheets, so the glass can be translucent while the icons stay opaque. Painted straight to the window, the pill also
    // blinked as a whole on every hover — the panel's fill reached the screen before the icons did.
    let s = surf(cw, ch);
    let (dc, idc) = if s.is_null() {
        // no sheets: the old way, opaque and straight to the window. The window is layered all the same, so it needs its
        // opacity from the window manager or it would stay invisible.
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        (wdc, wdc)
    } else {
        std::ptr::write_bytes((*s).glass_at, 0, (cw * ch) as usize);
        std::ptr::write_bytes((*s).glyph_at, 0, (cw * ch) as usize);
        ((*s).glass, (*s).glyph)
    };
    SetBkMode(dc, TRANSPARENT as i32);

    let light = style().light();
    // the frosted panel: a white sheet on the light theme, smoked glass on the dark one -- a pane a little lighter than the
    // bar it hangs under, the way a Mac dock reads -- with a hairline rim
    let pill = if light { mix(pal().bg, 0xFFFFFF, 0.72) } else { mix(pal().bg, 0xFFFFFF, 0.16) };
    let rim = if light { mix(pal().line, 0xFFFFFF, 0.45) } else { mix(pal().line, 0xFFFFFF, 0.35) };
    fill(dc, cr, rim, sc(22));
    fill(dc, rect(1, 1, cr.right - 1, cr.bottom - 1), pill, sc(21));

    let (cell, gap, pad, h) = metrics();
    let top = (h - cell) / 2;
    let drag = DRAG.get();
    let hot = if drag.0 == NONE { HOT.get() } else { NONE }; // while dragging, the icon follows the pointer instead
    let fg = GetForegroundWindow();
    let chip = |r: RECT, on: bool| {
        // the hovered icon stands on a slightly darker tile, like the magnified slot of a Mac dock
        if on {
            fill(dc, r, mix(pill, pal().hover, 0.85), sc(14));
        }
    };
    let n = apps();
    // a drag under way reorders the row as the pointer moves: the hole follows the pointer from cell to cell. An app dragged
    // in from outside opens the same kind of hole, in the cell it would be inserted at.
    let ext = EXT_GAP.get();
    let m = n + i32::from(ext >= 0);
    let slots = if drag.0 != NONE && movable(drag.0) {
        Some(drag_layout(n, drag.0, drop_cell(drag.1) + 1))
    } else if ext >= 0 {
        Some(ext_layout(n, ext))
    } else {
        None
    };
    BTNS.with_borrow(|btns| {
        for j in 0..m {
            let i = match &slots { Some(s) => s.get(j as usize).copied().unwrap_or(0), None => j + 1 };
            let x = cell_at(j, m);
            let r = rect(x, top, x + cell, top + cell);
            if i == 0 {
                // the slot the dragged icon would land in: a ring sunk into the pill, wide enough to show around the icon
                // that rides under the pointer, so the target is never in doubt
                let m2 = sc(2);
                fill(dc, rect(r.left + m2, r.top + m2, r.right - m2, r.bottom - m2), mix(pill, pal().accent, 0.62), sc(13));
                let o = m2 + sc(2);
                fill(dc, rect(r.left + o, r.top + o, r.right - o, r.bottom - o), mix(pill, pal().accent, 0.10), sc(11));
                continue;
            }
            let Some(b) = btns.get(i as usize) else { continue };
            let on = hot == i;
            // while the copy stands over this cell it *is* the icon: the resting one underneath shows round its edges,
            // through its rounded corners and wherever the copy is translucent, and reads as a second, smaller icon
            // behind the big one. It comes back by itself when the copy goes (stop_mag asks for this paint). The hovered
            // cell keeps no tile either then: the lit square would stand round the enlarged icon as a box of its own.
            let magnified = on && MAG_CELL.get() == i;
            chip(r, on && !magnified);
            let act = b.wins.contains(&fg);
            // one size, always the resting one: what a hovered cell shows is a second copy of the icon, drawn bigger on a
            // window of its own above the pill (see update_mag), so nothing in the row is ever resampled
            let isz = icon_px();
            let ic = match b.pin {
                Some(p) => {
                    let i = PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| pin_icon_at(&p.lnk, &p.target, isz)));
                    if i.is_null() { PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)) } else { i }
                }
                None => {
                    let exe = b.wins.first().map_or(String::new(), |&w| exe_of(w));
                    let i = icon_at_path(&exe, isz);
                    if !i.is_null() {
                        i
                    } else {
                        let own = b.wins.first().map_or(b.icon, |&w| icon_of(w));
                        if own.is_null() { b.icon } else { own }
                    }
                }
            };
            if !ic.is_null() && !magnified {
                DrawIconEx(idc, (r.left + r.right) / 2 - isz / 2, (r.top + r.bottom) / 2 - isz / 2, ic, isz, isz, 0, null_mut(), DI_NORMAL);
            }
            // An app whose window asked for attention — a WeChat message arriving, say — wears a red badge on its icon's
            // corner until that window is opened. The request is the very thing Windows shows as a blinking taskbar button
            // (`HSHELL_FLASH` in `main.rs`), and it is dropped the moment the window is activated, so reading the message
            // takes the badge away by itself (#dock).
            if attention_of(b, fg) {
                let (bx, by, br) = badge_at(isz);
                let (bx, by) = ((r.left + r.right) / 2 - isz / 2 + bx, (r.top + r.bottom) / 2 - isz / 2 + by);
                if s.is_null() {
                    fill(idc, rect(bx - br, by - br, bx + br, by + br), ATTENTION, br * 2);
                } else {
                    disc((*s).glyph_at, cw, ch, bx, by, br, ATTENTION);
                }
            }
            if !b.wins.is_empty() {
                let d = sc(5);
                let cx = (r.left + r.right) / 2;
                let dot = if act { pal().accent } else { mix(pal().text, pill, 0.15) };
                fill(dc, rect(cx - d / 2, r.bottom + sc(2), cx + d / 2, r.bottom + sc(2) + d), dot, d);
            }
        }
    });

    // the hairline between the shortcuts and the apps that are only open, then the row's own cells
    let line = mix(pill, if light { pal().line } else { pal().dim }, 0.55);
    let cutn = pin_end();
    let two = cutn > 0 && cutn < m;
    if two {
        let px = pad + cutn * (cell + gap) - gap + sep_w() / 2;
        fill(dc, rect(px, top + sc(12), px + 1, top + cell - sc(12)), line, 0);
    }
    // the hairline, then the trash: the same chip, with the shell's icon for an empty or a full bin
    let sx = pad + m * (cell + gap) - gap + sep_w() / 2 + if two { sep_w() } else { 0 };
    fill(dc, rect(sx, top + sc(12), sx + 1, top + cell - sc(12)), line, 0);
    let tx = cell_at(m, m);
    let tr = rect(tx, top, tx + cell, top + cell);
    let on = hot == TRASH;
    chip(tr, on);
    let full = bin_full();
    let isz = icon_px();
    let ic = bin_icon(full);
    if !ic.is_null() {
        DrawIconEx(idc, (tr.left + tr.right) / 2 - isz / 2, (tr.top + tr.bottom) / 2 - isz / 2, ic, isz, isz, 0, null_mut(), DI_NORMAL);
    }
    // a hot-plug drive stands beside the trash, the way a mounted volume sits beside it on a Mac: its own icon, the same chip,
    // and a click that opens it (the right button offers "safely remove")
    for (j, d) in hotplug::list().iter().enumerate() {
        let dx = dev_x(j as i32);
        let dr = rect(dx, top, dx + cell, top + cell);
        chip(dr, hot == DEV - j as i32);
        let dic = icon_at_path(&d.root(), isz);
        if !dic.is_null() {
            DrawIconEx(idc, (dr.left + dr.right) / 2 - isz / 2, (dr.top + dr.bottom) / 2 - isz / 2, dic, isz, isz, 0, null_mut(), DI_NORMAL);
        }
        letter_badge(idc, dr, isz, d.letter);
    }

    // a drag in progress: the hole in the row shows where it lands, and the icon itself rides under the pointer
    if drag.0 != NONE {
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        let mut wr: RECT = zeroed();
        GetWindowRect(hwnd, &mut wr);
        let s = (icon_px() as f32 * 1.12) as i32;
        let ic = BTNS.with_borrow(|b| {
            b.get(drag.0 as usize).map(|b| match b.pin {
                Some(i) => PINS.with_borrow(|pins| pins.get(i).map_or(b.icon, |p| pin_icon_at(&p.lnk, &p.target, s))),
                None => b.icon,
            })
        });
        if let Some(ic) = ic.filter(|ic| !ic.is_null()) {
            DrawIconEx(idc, p.x - wr.left - s / 2, top + cell / 2 - s / 2, ic, s, s, 0, null_mut(), DI_NORMAL);
        }
    }
    // a pill that stepped down for a fullscreen app leaves only its top edge on screen: a tab as long as the pill itself marks
    // where to reach, and it stays readable on a white window as well as on a dark one
    if PEEK.get() {
        let hh = peek_h();
        let e = sc(4);
        fill(dc, rect(e, 0, cr.right - e, hh), mix(pal().bg, pal().text, 0.26), hh / 2);
    }
    if s.is_null() == false { compose(hwnd, &*s, pill, underlay()); }
    EndPaint(hwnd, &mut ps);
}

/// Puts the glass and the icons together and hands the result to the window manager in one call: the glass at `GLASS` of
/// full strength, every icon exactly as it was drawn. The shadow under the icons is taken from their own alpha channel, so
/// it follows their shape instead of boxing them; 个性化 › Dock 图标阴影 turns it off. With a 炫彩 look on, `pill`'s own flat
/// plate — and nothing else on the sheet — takes the rainbow underlay the bar above carries.
unsafe fn compose(hwnd: HWND, s: &Surf, pill: u32, under: u8) {
    let n = (s.w * s.h) as usize;
    let glass = std::slice::from_raw_parts(s.glass_at, n);
    let glyph = std::slice::from_raw_parts(s.glyph_at, n);
    let out = std::slice::from_raw_parts_mut(s.out_at, n);
    // the plate as it landed on the sheet: a DIB pixel is 0xRRGGBB, a palette colour is the other way round
    let plate = to_rgb(pill) & 0xffffff;
    let dark = i18n::style::palette_dark();
    let halo = if rustshell_common::style::dock_icon_shadow() { shadow_map(glyph, s.w, s.h) } else { vec![0u8; n] };
    for i in 0..n {
        let g = glyph[i];
        let ga = (g >> 24) & 0xff; // the icons are premultiplied by GDI: alpha is all that is needed from it
        // the glass: full-strength colour from GDI, premultiplied here by the one alpha the pill keeps
        let p = glass[i];
        // the rainbow goes under the plate only: a hover chip, the drag ring, the hairlines and the rim are drawn in colours
        // of their own and keep them, so nothing is washed out by the tint
        let p = if under > 0 && (p & 0xffffff) == plate {
            aurora_mix(p & 0xffffff, aurora_at(i as i32 % s.w, i as i32 / s.w, s.w, s.h), under, dark) | (p & 0xff000000)
        } else {
            p
        };
        let a = GLASS;
        let sh = halo[i] as u32; // the shadow lies on the glass, under the icon
        let t = 255 - sh;
        let (mut pr, mut pg, mut pb) = (((p >> 16) & 0xff) * a / 255, ((p >> 8) & 0xff) * a / 255, (p & 0xff) * a / 255);
        let mut pa = a;
        if sh > 0 {
            pr = pr * t / 255;
            pg = pg * t / 255;
            pb = pb * t / 255;
            pa = sh + pa * t / 255;
        }
        let k = 255 - ga; // and the icon on top of that, at its own 100 %
        let ra = ga + pa * k / 255;
        let rr = (((g >> 16) & 0xff) + pr * k / 255).min(ra);
        let rg = (((g >> 8) & 0xff) + pg * k / 255).min(ra);
        let rb = ((g & 0xff) + pb * k / 255).min(ra);
        out[i] = (ra << 24) | (rr << 16) | (rg << 8) | rb;
    }
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let screen = GetDC(null_mut());
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let at = POINT { x: wr.left, y: wr.top };
    let size = SIZE { cx: s.w, cy: s.h };
    let src = POINT { x: 0, y: 0 };
    UpdateLayeredWindow(hwnd, screen, &at, &size, s.out, &src, 0, &blend, ULW_ALPHA);
    ReleaseDC(null_mut(), screen);
}

/// The icons' own alpha, blurred and dropped a couple of pixels: a shadow in their shape. A box blur of radius `r` in each
/// direction (separable), scaled to a third of full black — anything closer to opaque reads as a box under every icon.
fn shadow_map(glyph: &[u32], w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let r = sc(3).max(1) as usize;
    let dy = sc(2).max(1) as usize; // below the icon: light comes from above, as everywhere else in the bar
    let mut alpha = vec![0u8; w * h];
    for (a, p) in alpha.iter_mut().zip(glyph) {
        *a = ((p >> 24) & 0xff) as u8;
    }
    let mut rows = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
            let mut sum = 0u32;
            for xx in lo..=hi {
                sum += alpha[y * w + xx] as u32;
            }
            rows[y * w + x] = (sum / (hi - lo + 1) as u32) as u8;
        }
    }
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let from = y.saturating_sub(dy);
        let (lo, hi) = (from.saturating_sub(r), (from + r).min(h - 1));
        for x in 0..w {
            let mut sum = 0u32;
            for yy in lo..=hi {
                sum += rows[yy * w + x] as u32;
            }
            out[y * w + x] = ((sum / (hi - lo + 1) as u32) * 130 / 255) as u8;
        }
    }
    out
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xffff) as i16 as i32;
    let y = (lp >> 16) as i16 as i32;
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return 1,
        // the slide's own frame timer: it runs only while the pill is moving
        WM_TIMER if wp == 9 => sync(),
        // the magnified icon's grow: a step every 12 ms until it has reached its full size
        WM_TIMER if wp == MAG_TIMER => update_mag(),
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let now = hit(hwnd, x);
            if HOT.replace(now) != now {
                InvalidateRect(hwnd, null(), 0);
                update_mag();
            }
            // moved with the button down: a click becomes a drag of that icon along the row
            let (p, x0, y0) = PRESS.get();
            let (d, _) = DRAG.get();
            if p != NONE && d == NONE && (x - x0).abs() + (y - y0).abs() > sc(6) && movable(p) {
                DRAG.set((p, x));
                stop_mag(); // the icon leaves the row: nothing stands above the pill for the length of the drag
                InvalidateRect(hwnd, null(), 0);
            } else if d != NONE {
                DRAG.set((d, x));
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            HOT.set(NONE);
            stop_mag();
            InvalidateRect(hwnd, null(), 0);
        }
        // the press only arms the cell: the click (or the drag) is decided on release. The sliver of a pill that stepped
        // down for a fullscreen app answers no click at all: there the pointer only asks it to come back up
        WM_LBUTTONDOWN => {
            if PEEK.get() {
                return 0;
            }
            let i = hit(hwnd, x);
            if i != NONE {
                PRESS.set((i, x, y));
                SetCapture(hwnd);
            }
        }
        WM_LBUTTONUP => {
            let (p, _, _) = PRESS.get();
            let (d, dx) = DRAG.get();
            PRESS.set((NONE, 0, 0));
            DRAG.set((NONE, 0));
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if d != NONE {
                reorder(d, drop_cell(dx) + 1);
                InvalidateRect(hwnd, null(), 0);
            } else if p == TRASH {
                open_bin();
            } else if is_dev(p) {
                if let Some(d) = hotplug::list().into_iter().nth(dev_j(p) as usize) {
                    hotplug::open_drive(&d);
                }
            } else if p != NONE {
                // the same click the menu bar's app button answers: launch the pin, or raise / minimize / step through windows
                let wins = BTNS.with_borrow(|b| b.get(p as usize).map_or(0, |b| b.wins.len()));
                if wins > 1 {
                    // several windows of one app: the picker opens above this very icon, not under the menu bar
                    let mut r: RECT = zeroed();
                    GetWindowRect(hwnd, &mut r);
                    let cx = r.left + cell_x(p - 1) + metrics().0 / 2;
                    app_menu_at(hwnd, p, Some((cx, r.top)), true, None);
                } else {
                    click(p, true, false);
                }
            }
        }
        WM_CAPTURECHANGED => {
            if PRESS.replace((NONE, 0, 0)) != (NONE, 0, 0) || DRAG.replace((NONE, 0)) != (NONE, 0) {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        // right: the app's own menu (windows, pin, open, close) above the dock, the trash's menu on the trash
        WM_RBUTTONDOWN => {
            if PEEK.get() {
                return 0;
            }
            // the label naming the cell stands exactly where this menu opens: it goes first, so the menu is not read
            // through a strip of text left hanging under it
            crate::hide_dock_tip();
            let i = hit(hwnd, x);
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            let (cell, _, _, _) = metrics();
            if i == TRASH {
                let cx = r.left + cell_at(apps(), apps()) + cell / 2;
                let full = bin_full();
                let items = vec![
                    fly::MItem::new(t!("Открыть корзину", "Open the Recycle Bin", ja: "ごみ箱を開く", pt: "Abrir a Lixeira", zh: "打开回收站")),
                    fly::MItem::new(t!("Очистить корзину", "Empty the Recycle Bin", ja: "ごみ箱を空にする", pt: "Esvaziar a Lixeira", zh: "清空回收站")).danger(),
                ];
                fly::menu_over(cx, r.top, None, items, move |k| {
                    if k == 0 {
                        open_bin();
                    } else if full {
                        // the shell's own confirmation (no silent wipe), then the icon turns empty at once
                        SHEmptyRecycleBinW(null_mut(), null(), 0);
                        BIN_N.store(0, Ordering::Relaxed);
                        BIN_AT.store(GetTickCount64(), Ordering::Relaxed);
                        InvalidateRect(hwnd, null(), 0);
                    }
                });
            } else if is_dev(i) {
                // a drive's own menu above its cell: a left click is what opens it, so what is left here is taking it out the
                // way "Safely Remove Hardware" does — the room on the volume is on the tip now, not in a menu row
                let j = dev_j(i);
                let Some(d) = hotplug::list().into_iter().nth(j as usize) else { return 0 };
                let cx = r.left + dev_x(j) + cell / 2;
                let items = vec![
                    fly::MItem::new(tf!("Безопасно извлечь {}", "Safely remove {}", ja: "{} を安全に取り出す", pt: "Remover {} com segurança", zh: "安全卸载 {}", d.title())),
                ];
                fly::menu_over(cx, r.top, None, items, move |_| unsafe { hotplug::eject(&d) });
            } else if i != NONE {
                let cx = r.left + cell_x(i - 1) + cell / 2;
                app_menu_at(hwnd, i, Some((cx, r.top)), true, None);
            }
        }
        // what was dropped on an icon, opened now that the shell's drag loop has returned
        OPEN_DROPPED => {
            let pending = PENDING.with_borrow_mut(std::mem::take);
            for (i, f) in pending {
                open_with(i, &f);
            }
        }
        // files dropped from a window: on an icon they open in that app, on the trash they are deleted to it, between the
        // icons an app joins the row, as on a Mac
        WM_DROPFILES => {
            // with the OLE target registered this never fires; kept for a source that still posts it
            if DROP.with_borrow(|d| d.is_some()) {
                return 0;
            }
            let hd = wp as HDROP;
            let mut pt: POINT = zeroed();
            DragQueryPoint(hd, &mut pt);
            let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
            let files: Vec<String> = (0..n)
                .map(|i| {
                    let len = DragQueryFileW(hd, i, null_mut(), 0) as usize;
                    let mut b = vec![0u16; len + 1];
                    DragQueryFileW(hd, i, b.as_mut_ptr(), b.len() as u32);
                    String::from_utf16_lossy(&b[..len])
                })
                .collect();
            DragFinish(hd);
            let i = match hit(hwnd, pt.x) {
                d if is_dev(d) => NONE, // a drive's cell takes no drop
                x => x,
            };
            note(&format!("legacy cell={i} files={files:?}"));
            if repeat(i, &files) {
                return 0;
            }
            if !files.is_empty() && files.iter().all(|f| is_app_file(f)) {
                pin_at_gap(&files, gap_at(pt.x));
            } else if i == TRASH {
                recycle(&files);
            } else if i != NONE {
                // the same deferral as the OLE target: a process started inside the drag loop never comes up
                PENDING.with_borrow_mut(|p| p.extend(files.iter().map(|f| (i, f.clone()))));
                PostMessageW(hwnd, OPEN_DROPPED, 0, 0);
            } else {
                files.iter().for_each(|f| pin_exe(f, ""));
                refresh_buttons();
            }
            InvalidateRect(hwnd, null(), 0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_holds_one_cell_per_app_and_the_trash() {
        let (cell, gap, pad, _) = metrics();
        assert_eq!(width(0), 0);
        assert_eq!(width(1), 2 * pad + 2 * cell + gap + sep_w());
        assert_eq!(width(3), 2 * pad + 4 * cell + 3 * gap + sep_w());
    }
}
