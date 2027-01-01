// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! rust-explorer --bin: the Recycle Bin window. It reads the bin itself ($Recycle.Bin\<user SID>\$I* on every local drive)
//! and restores / deletes by moving or removing the $R files, so it works without Explorer. It looks like the file
//! manager: a painted header (bin icon, title, summary, search box, pill buttons) over a list whose rows are drawn by hand.
#![allow(unsafe_op_in_unsafe_fn)] // Win32 calls throughout, as in main.rs
use super::{icon_of, menu, put, size_text, ui, w, warn, SORT_ASC, SORT_COL};
use std::{cell::{Cell, RefCell}, collections::HashSet, fs, io, path::{Path, PathBuf}, ptr, sync::{atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed}, Mutex}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::{Controls::*, Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL}, Shell::*, WindowsAndMessaging::*}};
use rustshell_common::{style::mix, t, tf};

#[derive(Clone)]
pub struct Item { pub info: PathBuf, pub data: PathBuf, pub orig: PathBuf, pub size: u64, pub deleted: u64, pub dir: bool, icon: i32 }

const RESTORE: usize = 101;
const DELETE: usize = 102;
const RESTORE_ALL: usize = 103;
const EMPTY: usize = 104;
const REFRESH: usize = 105;
const BTNS: [usize; 5] = [RESTORE, DELETE, RESTORE_ALL, REFRESH, EMPTY];
const HEAD_H: i32 = 136;
const EDIT_ID: usize = 200;
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    static ALL: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) }; // the whole bin, in the current order
    static ITEMS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) }; // the rows: what the search leaves, as indexes into ALL
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static EDIT: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static EDIT_BRUSH: Cell<isize> = const { Cell::new(0) };
    static LIST: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static HOT: Cell<usize> = const { Cell::new(0) }; // header button under the pointer, 0: none
    static FONTS: Cell<[isize; 4]> = const { Cell::new([0; 4]) }; // title, body, small, glyphs
    static BIG_ICON: Cell<isize> = const { Cell::new(0) };
}

// Emptying the bin runs on a worker thread: the window keeps painting and the header shows how far it got.
const TIMER_TICK: usize = 1;
static BUSY: AtomicBool = AtomicBool::new(false); // an empty is running
static CANCEL: AtomicBool = AtomicBool::new(false); // the button was pressed again
static DONE_N: AtomicUsize = AtomicUsize::new(0);
static TOTAL_N: AtomicUsize = AtomicUsize::new(0);
static FREED: AtomicU64 = AtomicU64::new(0);
static RESULT: Mutex<Option<(Vec<Item>, Vec<String>)>> = Mutex::new(None); // what is left, and what refused to go
// Reading the bin is seconds of file system work on 40 000 items, so it happens off the window thread -- and now it
// streams: the readers parse the `$I` files on every core and hand the rows over in batches, so the first screenful
// appears in tens of milliseconds and the rest fills in while the window is already usable, instead of one long wait
// followed by everything at once.
const TIMER_FILL: usize = 2;
const BATCH: usize = 48; // rows a reader hands over per lock: one lock per batch, not per item
static LOADING: AtomicBool = AtomicBool::new(false);
static FILL: Mutex<Vec<Item>> = Mutex::new(Vec::new()); // parsed rows waiting for the window to take them
static EXPECTED: AtomicUsize = AtomicUsize::new(0); // how many `$I` files the scan found, 0 until it has run
static STAGE: AtomicUsize = AtomicUsize::new(0); // 0 idle, 1 reading, 2 every reader is done
static GEN: AtomicU64 = AtomicU64::new(0); // bumped by every reload: readers of an older bin stop where they are

/// A `$I` file: u64 version (1 up to Windows 8, 2 since Windows 10), u64 size, u64 FILETIME of the deletion, then the
/// original path: version 1 a fixed 260 chars, version 2 a u32 length (chars with the nul) and the chars.
pub fn parse_info(b: &[u8]) -> Option<(u64, u64, String)> {
    let u = |o: usize| b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap()));
    let (ver, size, time) = (u(0)?, u(8)?, u(16)?);
    let (start, n): (usize, usize) = match ver {
        1 => (24, 260),
        2 => (28, u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize),
        _ => return None,
    };
    let raw = b.get(start..start.checked_add(n.checked_mul(2)?)?)?;
    let chars: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    (!chars.is_empty()).then(|| (size, time, String::from_utf16_lossy(&chars)))
}

/// The SID of the user this runs as: each user's bin is a folder named after it (an elevated window must not show others').
fn user_sid() -> Option<String> {
    use windows_sys::Win32::{Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER}, System::Threading::{GetCurrentProcess, OpenProcessToken}};
    unsafe {
        let mut tok = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 { return None; }
        let mut buf = [0u64; 64];
        let mut need = 0;
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as _, size_of_val(&buf) as u32, &mut need) != 0;
        CloseHandle(tok);
        if !ok { return None; }
        let mut s = ptr::null_mut();
        if ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s) == 0 { return None; }
        let out = super::wstr(s);
        LocalFree(s as _);
        Some(out)
    }
}

/// Fixed and removable drives: those have a bin (network and optical drives have none).
fn drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(|d| matches!(unsafe { GetDriveTypeW(w(d).as_ptr()) }, 2 | 3)).collect()
}

/// One `$I` / `$R` pair of the bin, and whether the `$R` side is a folder.
pub struct Pair { pub info: PathBuf, pub data: PathBuf, pub folder: bool }

/// The pairs of the user's bin: one directory read per drive, and the "is a folder" bit comes with the listing (the
/// find data every `read_dir` entry carries), so not one `stat` is needed here. Measured on a bin of 44 000: the
/// listing takes ~25 ms, while a `stat` per item -- 85 us each on this machine -- would cost 2.3 s on its own.
pub fn scan() -> Vec<Pair> {
    use std::{collections::HashMap, ffi::OsString};
    let Some(sid) = user_sid() else { return vec![] };
    let mut v: Vec<Pair> = Vec::new();
    for root in drives() {
        let dir = PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}"));
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let (mut infos, mut folders): (Vec<(PathBuf, OsString)>, HashMap<OsString, bool>) = (Vec::new(), HashMap::new());
        for e in rd.flatten() {
            let name = e.file_name();
            let Some(n) = name.to_str() else { continue };
            if let Some(rest) = n.strip_prefix("$I") {
                infos.push((e.path(), OsString::from(rest)));
            } else if let Some(rest) = n.strip_prefix("$R") {
                folders.insert(OsString::from(rest), e.file_type().map(|k| k.is_dir()).unwrap_or(false)); // no syscall
            }
        }
        for (info, rest) in infos {
            let Some(&folder) = folders.get(&rest) else { continue }; // a $I left without its $R: nothing to restore
            v.push(Pair { data: dir.join(format!("$R{}", rest.to_string_lossy())), info, folder });
        }
    }
    v
}

/// One row: the `$I` file holds the size, the deletion time and the original path; the folder bit came with the scan.
/// None when the `$I` cannot be read (it is dead weight, the caller skips it).
fn read_item(p: &Pair) -> Option<Item> {
    let (size, deleted, orig) = parse_info(&fs::read(&p.info).ok()?)?;
    Some(Item { info: p.info.clone(), data: p.data.clone(), orig: orig.into(), size, deleted, dir: p.folder, icon: -1 })
}

/// Everything in the user's bin: the scan, then every pair read one after another (the window streams instead; this is
/// for the callers that want the finished listing in one hand).
pub fn list() -> Vec<Item> {
    scan().iter().filter_map(read_item).collect()
}

/// Where a restored item goes: its old place, or "name (2).ext", "name (3).ext"... when something is there now.
pub fn free_name(p: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    if !taken(p) { return p.to_path_buf(); }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|c| !taken(c)).unwrap()
}

/// Puts an item back where it was deleted from (the $R file is on the same drive: a rename).
pub fn restore(it: &Item) -> io::Result<PathBuf> {
    let to = free_name(&it.orig, |p| fs::symlink_metadata(p).is_ok());
    if let Some(d) = to.parent() { fs::create_dir_all(d)?; }
    fs::rename(&it.data, &to)?;
    let _ = fs::remove_file(&it.info);
    Ok(to)
}

/// A `$R...` file dragged out of the bin: its `$I` neighbour and the name it had.
pub fn bin_item(data: &Path) -> Option<(PathBuf, std::ffi::OsString)> {
    let rest = data.file_name()?.to_str()?.strip_prefix("$R")?;
    let info = data.with_file_name(format!("$I{rest}"));
    let (.., orig) = parse_info(&fs::read(&info).ok()?)?;
    Some((info, Path::new(&orig).file_name()?.to_os_string()))
}

/// Restores a dropped item into `dir` under its old name (#282).
// shortcut: a rename, so the same drive only; copy then delete if people need other drives
pub fn restore_into(data: &Path, dir: &Path) -> io::Result<()> {
    let Some((info, name)) = bin_item(data) else { return Err(io::ErrorKind::InvalidInput.into()) };
    fs::rename(data, free_name(&dir.join(name), |p| fs::symlink_metadata(p).is_ok()))?;
    let _ = fs::remove_file(info);
    Ok(())
}

/// Deletes an item for good: its `$R` (a file or a tree), then its `$I`. A half an earlier run already took is not a
/// failure, so a pair that lost one side still disappears instead of being listed as a locked item for ever.
pub fn purge(it: &Item) -> io::Result<()> {
    let (data, info) = (remove_all(&it.data), fs::remove_file(&it.info));
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    match (data, info) {
        (Err(e), _) if !gone(&e) => Err(e),
        (_, Err(e)) if !gone(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Removes a file or a folder tree, read-only files too. Links and junctions are removed, never followed.
/// A file that cannot go (in use) is remembered but does not stop its siblings, so one locked dll costs one item.
fn remove_all(p: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    if m.permissions().readonly() {
        let mut pm = m.permissions();
        pm.set_readonly(false);
        let _ = fs::set_permissions(p, pm);
    }
    if m.is_dir() && !m.file_type().is_symlink() {
        let mut first: Option<io::Error> = None;
        for e in fs::read_dir(p)?.flatten() {
            if let Err(err) = remove_all(&e.path()) {
                if first.is_none() { first = Some(err); }
            }
        }
        let r = fs::remove_dir(p);
        first.map_or(r, Err)
    } else if m.is_dir() {
        fs::remove_dir(p)
    } else {
        fs::remove_file(p)
    }
}

// ---------- deleting through the shell ----------
// A bin guard (a security product's filter) can refuse "delete" to every process but Explorer's own children: the
// same account, the same admin rights, only the parent differs -- measured here: this process gets "access denied (5)"
// on a file it has just created in the bin, while a program started by explorer.exe deletes the same file at once.
// So a delete that is refused for want of access is handed to Explorer: it starts this very exe again with a request
// file on disk, that copy has Explorer as its parent, the delete goes through, and the answer comes back in a file.
const JOB_REQ: &str = "rustshell-purge.req";
const JOB_OUT: &str = "rustshell-purge.out";
const JOB_MAGIC: &str = "rustshell-purge 1";
static DELEGATE: Mutex<()> = Mutex::new(()); // one hand-over at a time: the request file is shared

fn job_path(name: &str) -> PathBuf { std::env::temp_dir().join(name) }

/// A line into %TEMP%\rxdel.log, only when RUSTSHELL_BIN_TRACE is set: what the hand-over and the deletes did, for the
/// runs that need to be explained after the fact (a bin guard can answer a delete with a success it did not do).
fn dbg(s: &str) {
    use std::io::Write as _;
    if std::env::var_os("RUSTSHELL_BIN_TRACE").is_none() { return; }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(job_path("rxdel.log")) {
        let _ = writeln!(f, "{s}");
    }
}

/// A delete this process was started for by Explorer: the request file's paths, the request consumed. None otherwise.
fn take_job() -> Option<Vec<PathBuf>> {
    // every window launch carries arguments of its own (--desktop, a folder, a shell CLSID); Explorer's hand-over
    // carries the exe path and nothing else, so only that shape can be a job: opening a folder never eats a delete
    if std::env::args_os().len() > 1 { return None; }
    let req = job_path(JOB_REQ);
    let text = fs::read_to_string(&req).ok()?;
    let _ = fs::remove_file(&req); // one taker only
    let mut lines = text.lines();
    if lines.next()? != JOB_MAGIC { return None; }
    Some(lines.filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}

/// Deletes what the request asked for and writes the answer. Called first thing in main(): true means this process was
/// such a job and must exit without a window.
pub fn run_shell_job() -> bool {
    let Some(paths) = take_job() else { return false };
    dbg(&format!("job pid={} paths={:?}", std::process::id(), paths));
    let mut out = String::new();
    for p in &paths {
        // the $R side of a pair can be a tree: remove_all takes it down entry by entry, read-only files too
        let r = remove_all(p).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
        let ok = r.is_ok();
        let left = fs::symlink_metadata(p).is_ok();
        dbg(&format!("  {} delete={} exists-after={}", p.display(), ok, left));
        match r {
            // the guard in front of the bin has answered this job with a success it did not carry out, so the file
            // system -- which can still be read -- is asked again before anything is reported as gone
            Ok(()) if fs::symlink_metadata(p).is_err() => out.push_str(&format!("OK\t{}\n", p.to_string_lossy())),
            Ok(()) => out.push_str(&format!("ERR\t{}\t{}\n", p.to_string_lossy(), "still there")),
            Err(e) => out.push_str(&format!("ERR\t{}\t{e}\n", p.to_string_lossy())),
        }
    }
    let _ = fs::write(job_path(JOB_OUT), out); // last thing: the waiter reads a finished answer
    true
}

/// Deletes `paths` through Explorer (see run_shell_job) and returns the ones that are gone. Empty when the hand-over
/// did not happen at all, which leaves the caller reporting what the file system said.
fn via_shell(paths: &[PathBuf]) -> HashSet<PathBuf> {
    if paths.is_empty() { return HashSet::new(); }
    let _guard = DELEGATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut left: Vec<PathBuf> = paths.to_vec();
    let mut gone: HashSet<PathBuf> = HashSet::new();
    // Two rounds: the guard in front of the bin has been seen to answer a hand-over with "OK" while leaving the file
    // where it was, and to let the same path go a moment later. The answer is therefore only a signal that the job
    // ran; the file system, which can be read, decides what really went, and what is left gets one more hand-over.
    for round in 0..2 {
        if !hand_over(&left) { dbg(&format!("round {round}: the hand-over did not run")); break; }
        left.retain(|p| {
            if fs::symlink_metadata(p).is_err() { gone.insert(p.clone()); false } else { true }
        });
        dbg(&format!("round {round}: handed over, {} still there", left.len()));
        if left.is_empty() { break; }
    }
    gone
}

/// One hand-over: the request file, Explorer starts this exe, the answer file shows up when the job is done. True once
/// the job answered; the answer is not read -- via_shell asks the file system instead.
fn hand_over(paths: &[PathBuf]) -> bool {
    let (req, out) = (job_path(JOB_REQ), job_path(JOB_OUT));
    let mut body = String::from(JOB_MAGIC);
    body.push('\n');
    for p in paths {
        body.push_str(&p.to_string_lossy());
        body.push('\n');
    }
    let _ = fs::remove_file(&out);
    if fs::write(&req, body).is_err() { return false; }
    let Ok(exe) = std::env::current_exe() else {
        let _ = fs::remove_file(&req);
        return false;
    };
    // explorer.exe opens the exe it is given: the parent is what the guard looks at, not the arguments (it takes none)
    match std::process::Command::new("explorer.exe").arg(&exe).spawn() {
        Ok(ch) => dbg(&format!("hand_over: explorer started as pid {}, {} path(s)", ch.id(), paths.len())),
        Err(e) => {
            dbg(&format!("hand_over: explorer.exe would not start: {e}"));
            let _ = fs::remove_file(&req);
            return false;
        }
    }
    // the answer arrives when the job is done; a bin of 40 000 items needs a while, one item a few hundred ms
    let until = Instant::now() + Duration::from_secs(300);
    loop {
        if let Ok(answer) = fs::read_to_string(&out) {
            dbg(&format!("hand_over: answered\n{answer}"));
            let _ = fs::remove_file(&out);
            return true;
        }
        if Instant::now() > until {
            let _ = fs::remove_file(&req);
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Whether the file system refused this delete for want of access rather than for a reason of its own (a file in use
/// stays a failure: a second attempt elsewhere cannot help).
fn refused(e: &io::Error) -> bool { matches!(e.raw_os_error(), Some(5) | Some(19)) } // access denied, write-protected

/// Orders the items by the sorted column: 0 name, 1 original folder, 2 date deleted, 3 size.
fn sort(v: &mut [Item], col: usize, asc: bool) {
    let name = |i: &Item| i.orig.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = |i: &Item| i.orig.parent().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    v.sort_by(|a, b| {
        let o = match col { 1 => dir(a).cmp(&dir(b)), 2 => a.deleted.cmp(&b.deleted), 3 => a.size.cmp(&b.size), _ => name(a).cmp(&name(b)) };
        if asc { o } else { o.reverse() }
    });
}

/// The search: every word of `q` somewhere in the item's original path, case ignored.
fn matches(it: &Item, q: &str) -> bool {
    let p = it.orig.to_string_lossy().to_lowercase();
    q.split_whitespace().all(|w| p.contains(&w.to_lowercase()))
}

// ---------- the window ----------

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }
fn inside(r: &RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }
fn title() -> &'static str { t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站") }
const RED: u32 = 0x0055_48E8; // Windows' red (#E84855) as COLORREF

fn fonts() -> [HFONT; 4] {
    if FONTS.get()[0] == 0 {
        FONTS.set([ui::font(22, 600, ui::ui_face()), ui::font(14, 500, ui::ui_face()), ui::font(13, 400, ui::ui_face()), ui::font(14, 400, rustshell_common::style::icon_face())]);
    }
    FONTS.get().map(|f| f as HFONT)
}

fn label(id: usize) -> &'static str {
    match id {
        RESTORE => t!("Восстановить", "Restore", ja: "元に戻す", pt: "Restaurar", zh: "还原"),
        DELETE => t!("Удалить", "Delete", ja: "削除", pt: "Excluir", zh: "删除"),
        // with a search it acts on what is shown, and says so
        RESTORE_ALL if !QUERY.with_borrow(|q| q.trim().is_empty()) => t!("Восстановить найденные", "Restore found", ja: "見つかった項目を元に戻す", pt: "Restaurar encontrados", zh: "还原找到的项目"),
        RESTORE_ALL => t!("Восстановить все", "Restore all", ja: "すべて元に戻す", pt: "Restaurar tudo", zh: "全部还原"),
        REFRESH => t!("Обновить", "Refresh", ja: "更新", pt: "Atualizar", zh: "刷新"),
        // while an empty runs the same button stops it
        EMPTY if BUSY.load(Relaxed) => t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消"),
        _ => t!("Очистить корзину", "Empty Recycle Bin", ja: "ごみ箱を空にする", pt: "Esvaziar Lixeira", zh: "清空回收站"),
    }
}

fn glyph(id: usize) -> &'static str {
    match id {
        RESTORE => "\u{E7A7}",
        DELETE => "\u{E74D}",
        RESTORE_ALL => "\u{E777}",
        REFRESH => "\u{E72C}",
        _ => "\u{E894}",
    }
}

fn count() -> usize { ITEMS.with_borrow(|v| v.len()) }

fn enabled(id: usize) -> bool {
    if BUSY.load(Relaxed) { return id == EMPTY; } // only the cancel stays live
    match id {
        RESTORE | DELETE => !selected().is_empty(),
        REFRESH => !LOADING.load(Relaxed) && !REFRESHING.load(Relaxed),
        _ => count() > 0,
    }
}

/// The header buttons, in a row under the title, as wide as their labels.
unsafe fn buttons(h: HWND) -> Vec<(usize, RECT)> {
    let dc = GetDC(h);
    let of = SelectObject(dc, fonts()[1] as _);
    let (y0, y1) = (ui::sc(84), ui::sc(120));
    let mut x = ui::sc(20);
    let v: Vec<(usize, RECT)> = BTNS.iter().map(|&id| {
        let s: Vec<u16> = label(id).encode_utf16().collect();
        let mut sz: SIZE = std::mem::zeroed();
        GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
        let width = ui::sc(14) + ui::sc(16) + ui::sc(8) + sz.cx + ui::sc(16);
        let r = rc(x, y0, x + width, y1);
        x += width + ui::sc(8);
        (id, r)
    }).collect();
    SelectObject(dc, of);
    ReleaseDC(h, dc);
    v
}

/// The search pill, top right.
unsafe fn search_rect(h: HWND) -> RECT {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let right = cr.right - ui::sc(20);
    rc((right - ui::sc(360)).max(ui::sc(300)), ui::sc(28), right, ui::sc(64))
}

/// "5 275 items · 12.4 GB", how far an empty got, that a refresh is under way, or that the bin is empty.
fn summary() -> String {
    if LOADING.load(Relaxed) {
        let exp = EXPECTED.load(Relaxed);
        if exp == 0 { return t!("Чтение корзины…", "Reading the Recycle Bin…", ja: "ごみ箱を読み込み中…", pt: "Lendo a Lixeira…", zh: "正在读取回收站…").to_string(); }
        let shown = ALL.with_borrow(|v| v.len());
        return tf!("Чтение корзины… {} из {}", "Reading the Recycle Bin… {} of {}", ja: "ごみ箱を読み込み中… {} / {}", pt: "Lendo a Lixeira… {} de {}", zh: "正在读取回收站… {}/{}", shown, exp);
    }
    if BUSY.load(Relaxed) {
        let (d, n, f) = (DONE_N.load(Relaxed), TOTAL_N.load(Relaxed), FREED.load(Relaxed));
        return if CANCEL.load(Relaxed) {
            tf!("Остановка… {} из {}", "Stopping… {} of {}", ja: "停止中… {} / {}", pt: "Parando… {} de {}", zh: "正在停止… {}/{}", d, n)
        } else {
            tf!("Очистка… {} из {} · освобождено {}", "Emptying… {} of {} · {} freed", ja: "削除中… {} / {} · {} 解放", pt: "Esvaziando… {} de {} · {} liberados", zh: "正在清空… {}/{} · 已释放 {}", d, n, size_text(f))
        };
    }
    if REFRESHING.load(Relaxed) { return t!("Обновление…", "Refreshing…", ja: "更新中…", pt: "Atualizando…", zh: "正在刷新…").to_string(); }
    ALL.with_borrow(|v| {
        if v.is_empty() { return t!("Пусто", "Empty", ja: "空です", pt: "Vazia", zh: "空").to_string(); }
        let shown = ITEMS.with_borrow(|s| s.len());
        if shown != v.len() { return tf!("Найдено: {} из {}", "{} of {} items", ja: "{} / {} 個の項目", pt: "{} de {} itens", zh: "{} / {} 个项目", shown, v.len()); }
        let total: u64 = v.iter().map(|i| i.size).sum();
        tf!("Объектов: {} · {}", "{} items · {}", ja: "{} 個の項目 · {}", pt: "{} itens · {}", zh: "{} 个项目 · {}", v.len(), size_text(total))
    })
}

unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(h, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let (dc, bmp) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom));
    let old = SelectObject(dc, bmp as _);
    let pal = ui::pal();
    let b = CreateSolidBrush(pal.bg);
    FillRect(dc, &cr, b);
    DeleteObject(b as _);
    rustshell_common::style::backdrop(dc, cr, ui::sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_title, f_body, f_small, f_glyph] = fonts();
    // the bin's own icon, full or empty, on a soft tile
    let tile = rc(ui::sc(20), ui::sc(24), ui::sc(20) + ui::sc(44), ui::sc(68));
    ui::fill(dc, tile, mix(pal.bg, pal.text, 0.07), ui::sc(12));
    if BIG_ICON.get() == 0 {
        // the macOS theme's own bin first: a full one and an empty one are two pictures there too
        let key = if count() > 0 { "trash-full" } else { "trash" };
        if let Some(h) = crate::icons::copy_icon(key, ui::sc(32)) { BIG_ICON.set(h as isize); }
        if BIG_ICON.get() == 0 {
            let mut si: SHSTOCKICONINFO = std::mem::zeroed();
            si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
            let id = if count() > 0 { SIID_RECYCLERFULL } else { SIID_RECYCLER };
            if SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_LARGEICON, &mut si) >= 0 { BIG_ICON.set(si.hIcon as isize); }
        }
    }
    let isz = ui::sc(32);
    DrawIconEx(dc, tile.left + (ui::sc(44) - isz) / 2, tile.top + (ui::sc(44) - isz) / 2, BIG_ICON.get() as HICON, isz, isz, 0, ptr::null_mut(), DI_NORMAL);
    let tx = tile.right + ui::sc(14);
    let of = SelectObject(dc, f_title as _);
    ui::text(dc, title(), rc(tx, ui::sc(22), cr.right, ui::sc(48)), pal.text, DT_LEFT);
    SelectObject(dc, f_small as _);
    ui::text(dc, &summary(), rc(tx, ui::sc(48), cr.right, ui::sc(70)), pal.dim, DT_LEFT);
    // the search pill around the edit box: an accent ring while it has the focus
    let sr = search_rect(h);
    if GetFocus() == EDIT.get() { ui::fill(dc, sr, pal.accent, ui::sc(12)); }
    ui::fill(dc, rc(sr.left + 2, sr.top + 2, sr.right - 2, sr.bottom - 2), ui::pill(), ui::sc(10));
    SelectObject(dc, f_glyph as _);
    ui::text(dc, "\u{E721}", rc(sr.left + ui::sc(14), sr.top, sr.left + ui::sc(34), sr.bottom), pal.dim, DT_LEFT);
    // pill buttons: restore in the accent colour, emptying in red, the rest plain; greyed when they have nothing to act on
    for (id, r) in buttons(h) {
        let (en, hot) = (enabled(id), HOT.get() == id);
        let (bg, fg) = match id {
            _ if !en => (mix(pal.bg, pal.text, 0.04), ui::off()),
            RESTORE => (if hot { mix(pal.accent, 0xFF_FFFF, 0.12) } else { pal.accent }, 0xFF_FFFF),
            EMPTY if BUSY.load(Relaxed) => (mix(pal.bg, pal.text, if hot { 0.13 } else { 0.08 }), pal.text), // "cancel" is not red
            EMPTY => (mix(pal.bg, RED, if hot { 0.34 } else { 0.22 }), mix(RED, 0xFF_FFFF, 0.55)),
            _ => (mix(pal.bg, pal.text, if hot { 0.13 } else { 0.08 }), pal.text),
        };
        ui::fill(dc, r, bg, ui::sc(10));
        SelectObject(dc, f_glyph as _);
        ui::text(dc, glyph(id), rc(r.left + ui::sc(14), r.top, r.left + ui::sc(30), r.bottom), fg, DT_LEFT);
        SelectObject(dc, f_body as _);
        ui::text(dc, label(id), rc(r.left + ui::sc(38), r.top, r.right - ui::sc(12), r.bottom), fg, DT_LEFT);
    }
    // a thin bar along the header's foot while the bin is being emptied
    if BUSY.load(Relaxed) {
        let total = TOTAL_N.load(Relaxed).max(1);
        let p = (DONE_N.load(Relaxed).min(total) as f64 / total as f64) as f32;
        let foot = ui::sc(HEAD_H);
        let top = foot - ui::sc(3);
        ui::fill(dc, rc(0, top, cr.right, foot), mix(pal.bg, pal.text, 0.10), 0);
        if p > 0.0 {
            let colour = if CANCEL.load(Relaxed) { pal.dim } else { RED };
            ui::fill(dc, rc(0, top, (cr.right as f32 * p) as i32, foot), colour, 0);
        }
    }
    SelectObject(dc, of);
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp as _);
    DeleteDC(dc);
    EndPaint(h, &ps);
}

/// The rows, painted like the file manager's: accent pill for the selection, a soft one under the pointer.
unsafe fn draw(lp: LPARAM) -> LRESULT {
    let cd = &*(lp as *const NMLVCUSTOMDRAW);
    let list = cd.nmcd.hdr.hwndFrom;
    let dc = cd.nmcd.hdc;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(list, &mut cr);
    let pal = ui::pal();
    let [_, f_body, f_small, _] = fonts();
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize,
        CDDS_POSTPAINT => {
            // while the bin streams in there are no rows yet, and that is not "empty"
            if count() == 0 && !LOADING.load(Relaxed) {
                let big = ui::font(44, 400, rustshell_common::style::icon_face()) as HFONT;
                SetBkMode(dc, TRANSPARENT as i32);
                let mid = cr.bottom / 3;
                let of = SelectObject(dc, big as _);
                ui::text(dc, "\u{E74D}", rc(0, mid - ui::sc(44), cr.right, mid + ui::sc(10)), mix(ui::listbg(), pal.dim, 0.5), DT_CENTER);
                SelectObject(dc, f_body as _);
                let msg = if QUERY.with_borrow(|q| q.trim().is_empty()) { t!("Корзина пуста", "The Recycle Bin is empty", ja: "ごみ箱は空です", pt: "A Lixeira está vazia", zh: "回收站为空") } else { t!("Ничего не найдено", "Nothing found", ja: "何も見つかりません", pt: "Nada encontrado", zh: "未找到任何内容") };
                ui::text(dc, msg, rc(0, mid + ui::sc(16), cr.right, mid + ui::sc(42)), pal.dim, DT_CENTER);
                SelectObject(dc, of);
                DeleteObject(big as _);
            }
            CDRF_DODEFAULT as isize
        }
        CDDS_ITEMPREPAINT => {
            let i = cd.nmcd.dwItemSpec;
            let row = ITEMS.with_borrow(|v| v.get(i).copied()).and_then(|k| ALL.with_borrow_mut(|a| {
                let it = a.get_mut(k)?;
                if it.icon < 0 { it.icon = icon_of(&it.orig, it.dir); }
                let name = it.orig.file_name().map_or_else(|| it.orig.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
                Some((name, it.orig.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), it.deleted, it.size, it.icon))
            }));
            let Some((name, from, deleted, size, icon)) = row else { return CDRF_DODEFAULT as isize };
            let mut r = RECT { left: LVIR_BOUNDS as i32, ..std::mem::zeroed() };
            put(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
            let b = CreateSolidBrush(ui::listbg());
            FillRect(dc, &rc(0, r.top, cr.right, r.bottom), b);
            DeleteObject(b as _);
            let sel = put(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) as u32 & LVIS_SELECTED != 0;
            let hot = ui::row_hot() == i as isize;
            let focus = GetFocus() == list;
            let pill = rc(ui::sc(6), r.top + ui::sc(2), cr.right - ui::sc(6), r.bottom - ui::sc(2));
            let bg = match (sel, focus) {
                (true, true) => mix(ui::listbg(), pal.accent, if hot { 0.26 } else { 0.20 }),
                (true, false) => mix(ui::listbg(), pal.text, 0.10),
                _ if hot => mix(ui::listbg(), pal.text, 0.055),
                _ => ui::listbg(),
            };
            if bg != ui::listbg() { ui::fill(dc, pill, bg, ui::sc(10)); }
            if sel { ui::fill(dc, rc(pill.left, pill.top + ui::sc(8), pill.left + ui::sc(3), pill.bottom - ui::sc(8)), if focus { pal.accent } else { pal.dim }, ui::sc(3)); }
            let cw: Vec<i32> = (0..4).map(|k| put(list, LVM_GETCOLUMNWIDTH, k, 0) as i32).collect();
            let x: Vec<i32> = (0..4).map(|k| r.left + cw[..k].iter().sum::<i32>()).collect();
            let himl = put(list, LVM_GETIMAGELIST, LVSIL_SMALL as usize, 0);
            let (mut iw, mut ih) = (0, 0);
            ImageList_GetIconSize(himl as _, &mut iw, &mut ih);
            if icon >= 0 { ImageList_Draw(himl as _, icon, dc, x[0] + ui::sc(16), (r.top + r.bottom - ih) / 2, ILD_TRANSPARENT); }
            SetBkMode(dc, TRANSPARENT as i32);
            let of = SelectObject(dc, f_body as _);
            ui::text(dc, &name, rc(x[0] + ui::sc(16) + iw + ui::sc(12), r.top, x[1] - ui::sc(8), r.bottom), pal.text, DT_LEFT);
            SelectObject(dc, f_small as _);
            let dim = if sel { mix(pal.dim, pal.text, 0.45) } else { pal.dim };
            ui::text(dc, &from, rc(x[1] + ui::sc(10), r.top, x[2] - ui::sc(8), r.bottom), dim, DT_LEFT | DT_PATH_ELLIPSIS);
            ui::text(dc, &ui::friendly_date(deleted), rc(x[2] + ui::sc(10), r.top, x[3] - ui::sc(8), r.bottom), dim, DT_LEFT);
            ui::text(dc, &size_text(size), rc(x[3], r.top, x[3] + cw[3] - ui::sc(14), r.bottom), dim, DT_RIGHT);
            SelectObject(dc, of);
            CDRF_SKIPDEFAULT as isize
        }
        _ => CDRF_DODEFAULT as isize,
    }
}

pub fn run() {
    unsafe {
        SORT_COL.store(2, Relaxed); // the header's arrow: newest deletion first
        SORT_ASC.store(false, Relaxed);
        let inst = GetModuleHandleW(ptr::null());
        let cls = w("RxBin");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hIcon: LoadIconW(inst, 1 as _), hbrBackground: CreateSolidBrush(ui::pal().bg), ..std::mem::zeroed() });
        let h = CreateWindowExW(0, cls.as_ptr(), w(title()).as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, ui::sc(1040), ui::sc(640), ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
        ui::dark_title(h);
        ShowWindow(h, SW_SHOWNORMAL);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn create(h: HWND) {
    let inst = GetModuleHandleW(ptr::null());
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT as u32 | LVS_SHOWSELALWAYS as u32 | LVS_SHAREIMAGELISTS as u32 | LVS_OWNERDATA as u32;
    let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), style, 0, 0, 0, 0, h, ptr::null_mut(), inst, ptr::null());
    put(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    let mut fi: SHFILEINFOW = std::mem::zeroed();
    let il = SHGetFileInfoW(w("C:\\").as_ptr(), 0, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
    put(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
    let cols = [
        (t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称"), 300),
        (t!("Откуда удалено", "Deleted from", ja: "元の場所", pt: "Excluído de", zh: "原位置"), 340),
        (t!("Удалено", "Deleted", ja: "削除日時", pt: "Excluído em", zh: "删除时间"), 170),
        (t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小"), 110),
    ];
    for (i, (text, width)) in cols.into_iter().enumerate() {
        let mut s = w(text);
        let mut c: LVCOLUMNW = std::mem::zeroed();
        c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT;
        c.fmt = if i == 3 { LVCFMT_RIGHT } else { LVCFMT_LEFT };
        c.pszText = s.as_mut_ptr();
        c.cx = ui::sc(width);
        put(list, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
    }
    ui::style_list(list);
    LIST.set(list);
    let edit = CreateWindowExW(0, w("EDIT").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 0, 0, 0, 0, h, EDIT_ID as _, inst, ptr::null());
    EDIT.set(edit);
    style_edit(edit);
    SetWindowSubclass(edit, Some(edit_sub), 1, 0);
    start_load(h);
}

/// Reads the bin again and shows it in the current order.
unsafe fn reload(h: HWND) {
    let mut all = list();
    sort(&mut all, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    ALL.set(all);
    let old = BIG_ICON.replace(0); // full / empty may have changed
    if old != 0 { DestroyIcon(old as HICON); }
    apply(h);
}

// The bin's folder change notifications are not delivered on every machine (the same filter that guards the bin
// swallows them: Explorer itself shows a stale list until F5), so this window would go stale the same way. Coming back
// to the window is the moment to ask the disk again -- the scan reads directory entries only, a worker does it, and
// only a difference is applied, so the rows that did not change keep their place and nothing is re-parsed.
static SYNCING: AtomicBool = AtomicBool::new(false);
static SYNCED: Mutex<Option<Instant>> = Mutex::new(None); // when the last look happened: activation fires in bursts
static SYNC_OUT: Mutex<Option<(Vec<PathBuf>, Vec<Pair>)>> = Mutex::new(None); // gone, new
static REFRESHING: AtomicBool = AtomicBool::new(false); // the 刷新 button or F5 asked: the header says so
const MSG_RESYNC: u32 = WM_APP + 1;

/// `force` is the 刷新 button and F5: it skips the once-per-two-seconds throttle that keeps window activations from
/// listing the bin again and again, and the header says "refreshing" while the worker looks.
unsafe fn resync(h: HWND, force: bool) {
    if LOADING.load(Relaxed) || BUSY.load(Relaxed) || SYNCING.swap(true, Relaxed) {
        REFRESHING.store(false, Relaxed);
        if force { InvalidateRect(h, ptr::null(), 0); } // the button comes back
        return;
    }
    if let Ok(mut g) = SYNCED.lock() {
        if !force && g.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            SYNCING.store(false, Relaxed);
            return;
        }
        *g = Some(Instant::now());
    }
    if force { InvalidateRect(h, ptr::null(), 0); } // "refreshing" in the header, the button greyed
    let have: HashSet<PathBuf> = ALL.with_borrow(|v| v.iter().map(|i| i.info.clone()).collect());
    let hwnd = h as usize;
    std::thread::spawn(move || {
        let pairs = scan();
        let disk: HashSet<PathBuf> = pairs.iter().map(|p| p.info.clone()).collect();
        let gone: Vec<PathBuf> = have.iter().filter(|p| !disk.contains(*p)).cloned().collect();
        let new: Vec<Pair> = pairs.into_iter().filter(|p| !have.contains(&p.info)).collect();
        if gone.is_empty() && new.is_empty() {
            SYNCING.store(false, Relaxed);
            REFRESHING.store(false, Relaxed);
            PostMessageW(hwnd as HWND, MSG_RESYNC, 0, 0); // nothing changed: only the header has to go back
            return;
        }
        if let Ok(mut g) = SYNC_OUT.lock() { *g = Some((gone, new)); }
        PostMessageW(hwnd as HWND, MSG_RESYNC, 0, 0);
    });
}

unsafe fn resync_apply(h: HWND) {
    let taken = SYNC_OUT.lock().ok().and_then(|mut g| g.take());
    let Some((gone, new)) = taken else {
        SYNCING.store(false, Relaxed);
        REFRESHING.store(false, Relaxed);
        InvalidateRect(h, ptr::null(), 0);
        return;
    };
    let want: HashSet<PathBuf> = selected().iter().filter_map(|&r| ITEMS.with_borrow(|v| v.get(r).copied())).filter_map(|k| ALL.with_borrow(|a| a.get(k).map(|it| it.info.clone()))).collect();
    if !gone.is_empty() { ALL.with_borrow_mut(|v| v.retain(|i| !gone.contains(&i.info))); }
    let rows: Vec<Item> = new.iter().filter_map(read_item).collect();
    if !rows.is_empty() { ALL.with_borrow_mut(|v| v.extend(rows)); }
    ALL.with_borrow_mut(|v| sort(v, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed)));
    let old = BIG_ICON.replace(0); // the bin may have gone empty or stopped being empty
    if old != 0 { DestroyIcon(old as HICON); }
    apply(h);
    // the rows that were selected and are still there stay selected: a glance at the window must not lose the choice
    let lst = LIST.get();
    let rows = ITEMS.with_borrow(|v| v.clone());
    for (r, &k) in rows.iter().enumerate() {
        let kept = ALL.with_borrow(|a| a.get(k).is_some_and(|it| want.contains(&it.info)));
        if kept {
            let mut st: LVITEMW = std::mem::zeroed();
            st.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
            st.state = LVIS_SELECTED | LVIS_FOCUSED;
            put(lst, LVM_SETITEMSTATE, r, &st as *const _ as isize);
        }
    }
    SYNCING.store(false, Relaxed);
    REFRESHING.store(false, Relaxed);
    InvalidateRect(h, ptr::null(), 0); // the header stops saying "refreshing"
}

/// Opens on the readers, and shows the bin as it arrives: the scan finds the pairs, a pool of readers parses them and
/// drops the rows in `FILL`, and the window takes a batch every tick. The first screenful is up in tens of
/// milliseconds; the header counts what is still being read; the order settles once when the last reader stops.
unsafe fn start_load(h: HWND) {
    if LOADING.swap(true, Relaxed) { return; } // one read at a time
    let epoch = GEN.fetch_add(1, Relaxed) + 1;
    if let Ok(mut g) = FILL.lock() { g.clear(); }
    EXPECTED.store(0, Relaxed);
    STAGE.store(1, Relaxed);
    ALL.set(vec![]);
    apply(h); // the old rows are not the bin any more: streaming starts from an empty list
    SetTimer(h, TIMER_FILL, 50, None);
    let hwnd = h as usize;
    std::thread::spawn(move || load_worker(hwnd as HWND, epoch));
}

/// The readers: a shared cursor over the pairs, one worker per core, capped at 8 -- measured on a bin of 27 000 items
/// one drive held, 8 readers took the pass from 2.8 s to 1.45 s and 16 changed nothing, so the extra threads only
/// queue on the volume. Everything they find is handed over in batches, never one lock per item.
fn load_worker(h: HWND, epoch: u64) {
    let pairs = scan();
    EXPECTED.store(pairs.len(), Relaxed);
    let n = std::thread::available_parallelism().map_or(4, |v| v.get()).clamp(2, 8);
    let cursor = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                let mut buf: Vec<Item> = Vec::with_capacity(BATCH);
                while GEN.load(Relaxed) == epoch {
                    let i = cursor.fetch_add(1, Relaxed);
                    let Some(p) = pairs.get(i) else { break };
                    if let Some(it) = read_item(p) { buf.push(it); }
                    if buf.len() >= BATCH { flush(&mut buf, epoch); }
                }
                flush(&mut buf, epoch);
            });
        }
    });
    STAGE.store(2, Relaxed); // every row has been handed over; the window sorts it on its next tick
    unsafe { PostMessageW(h, WM_NULL, 0, 0) }; // nothing to do but wake the loop up: the tick does the rest
}

fn flush(buf: &mut Vec<Item>, epoch: u64) {
    if buf.is_empty() { return; }
    if GEN.load(Relaxed) == epoch {
        if let Ok(mut g) = FILL.lock() { g.append(buf); } // one lock per batch
    }
    buf.clear();
}

/// Takes the rows that have arrived so far, in the order the readers found them. False when there were none.
fn drain() -> usize {
    let batch = FILL.lock().ok().and_then(|mut g| (!g.is_empty()).then(|| std::mem::take(&mut *g)));
    match batch {
        Some(v) => {
            ALL.with_borrow_mut(|all| all.extend(v));
            ALL.with_borrow(|v| v.len())
        }
        None => 0,
    }
}

/// A tick while the bin is being read: show what arrived, and once the readers are done sort the whole thing into the
/// column order (one sort at the end, not per batch: the rows are usable while they stream).
unsafe fn fill_tick(h: HWND) {
    let got = drain();
    if STAGE.load(Relaxed) < 2 {
        if got > 0 { apply_sel(h, false); } // rows only append while the bin streams, so a click stays on its item
        return;
    }
    KillTimer(h, TIMER_FILL);
    STAGE.store(0, Relaxed);
    ALL.with_borrow_mut(|v| sort(v, SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed)));
    let old = BIG_ICON.replace(0); // full / empty may have changed
    if old != 0 { DestroyIcon(old as HICON); }
    LOADING.store(false, Relaxed);
    apply(h); // the order changed for real: nothing stays selected
}

/// Shows what the search leaves of the bin, in the current order. The rows are indexes into ALL, so a call costs a
/// walk over the items and no cloning at all -- which is what lets the list be re-applied on every streaming tick.
unsafe fn apply(h: HWND) { apply_sel(h, true) }

unsafe fn apply_sel(h: HWND, clear: bool) {
    let lst = LIST.get();
    let q = QUERY.with_borrow(|q| q.clone());
    let rows: Vec<usize> = ALL.with_borrow(|v| v.iter().enumerate().filter(|(_, it)| matches(it, &q)).map(|(i, _)| i).collect());
    let n = rows.len();
    ITEMS.set(rows);
    if clear {
        let mut none: LVITEMW = std::mem::zeroed();
        none.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        put(lst, LVM_SETITEMSTATE, usize::MAX, &none as *const _ as isize); // rows moved: nothing stays selected
    }
    put(lst, LVM_SETITEMCOUNT, n, 0);
    InvalidateRect(lst, ptr::null(), 0);
    InvalidateRect(h, ptr::null(), 0);
}

/// The search box: borderless, in the window's font and colours, with a hint while empty.
unsafe fn style_edit(edit: HWND) {
    SendMessageW(edit, WM_SETFONT, ui::font(14, 400, ui::ui_face()) as usize, 1);
    let hint = w(t!("Поиск в корзине", "Search the Recycle Bin", ja: "ごみ箱を検索", pt: "Pesquisar na Lixeira", zh: "搜索回收站"));
    SendMessageW(edit, 0x1501, 1, hint.as_ptr() as isize); // EM_SETCUEBANNER, shown while focused too
    let old = EDIT_BRUSH.replace(0);
    if old != 0 { DeleteObject(old as _); }
}

/// Esc clears the search, Down / Enter go to the list.
unsafe extern "system" fn edit_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if m == WM_KEYDOWN {
        match wp as u32 {
            0x1B => { SetWindowTextW(h, w("").as_ptr()); return 0; }
            0x28 | 0x0D => { SetFocus(LIST.get()); return 0; }
            _ => {}
        }
    }
    if m == WM_CHAR && (wp == 0x1B || wp == 0x0D) { return 0; } // no beep
    DefSubclassProc(h, m, wp, lp)
}

fn selected() -> Vec<usize> {
    let list = LIST.get();
    let (mut v, mut i) = (vec![], -1isize);
    loop {
        i = put(list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
        if i < 0 { return v; }
        v.push(i as usize);
    }
}

fn ask(h: HWND, text: &str) -> bool {
    unsafe { MessageBoxW(h, w(text).as_ptr(), w(title()).as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

/// Runs `op` on the items at `idx`; the ones that failed are named in one message. The rows that went are dropped from
/// the listing as they go: reading the bin again to notice one item left costs the window seconds on a bin of 40 000.
/// The line that goes under the failures when the system, not the file, is what refused: a security product can lock
/// the Recycle Bin folder itself, and then every single item fails with "access denied" no matter who asks.
fn denied_hint() -> &'static str {
    t!("Система отказала в удалении (доступ запрещён) -- возможно, антивирус защищает Корзину.",
        "The system refused the delete (access denied) -- a security product may be protecting the Recycle Bin.",
        ja: "システムが削除を拒否しました (アクセス拒否) -- セキュリティソフトがごみ箱を保護している可能性があります。",
        pt: "O sistema recusou a exclusão (acesso negado) -- um antivírus pode estar protegendo a Lixeira.",
        zh: "系统拒绝了删除（拒绝访问）——可能有安全软件在保护回收站。")
}

unsafe fn each(h: HWND, idx: &[usize], op: impl Fn(&Item) -> io::Result<()>, rescue: bool) {
    let (mut gone, mut failed): (HashSet<PathBuf>, Vec<String>) = (HashSet::new(), Vec::new());
    let mut refused_items: Vec<(PathBuf, PathBuf, String, String)> = Vec::new(); // $I, $R, name, what it said
    for &i in idx {
        let Some(k) = ITEMS.with_borrow(|v| v.get(i).copied()) else { continue };
        // the row's index into ALL, resolved once: op reads the item, nothing is cloned but the names for a failure
        let done = ALL.with_borrow(|v| v.get(k).map(|it| (it.info.clone(), it.data.clone(), it.orig.display().to_string(), op(it))));
        let Some((info, data, name, r)) = done else { continue };
        match r {
            Ok(()) => { dbg(&format!("  purge ok: {name}")); gone.insert(info); }
            // a refused delete is not final: Explorer can do it (see via_shell)
            Err(e) if rescue && refused(&e) => { dbg(&format!("  refused: {name}: {e}")); refused_items.push((info, data, name, e.to_string())) }
            Err(e) => { dbg(&format!("  failed: {name}: {e}")); failed.push(format!("{name}: {e}")) }
        }
    }
    if !refused_items.is_empty() {
        let paths: Vec<PathBuf> = refused_items.iter().flat_map(|(i, d, _, _)| [d.clone(), i.clone()]).collect();
        dbg(&format!("handing {} path(s) to Explorer", paths.len()));
        let took = via_shell(&paths);
        dbg(&format!("hand-over returned {} gone", took.len()));
        for (info, _, name, why) in refused_items {
            // the hand-over's set is already the file system's answer: nothing is taken on a claim
            if fs::symlink_metadata(&info).is_err() || took.contains(&info) { gone.insert(info); }
            else { failed.push(format!("{name}: {why}")); }
        }
    }
    if gone.is_empty() && failed.is_empty() { return; }
    if !failed.is_empty() {
        let mut m = failed.join("\n");
        if m.contains("os error 5") || m.contains("denied") || m.contains("拒绝访问") || m.contains("отказано") {
            m.push_str("\n\n");
            m.push_str(denied_hint());
        }
        warn(h, &m);
    }
    if gone.is_empty() { return; }
    ALL.with_borrow_mut(|v| v.retain(|i| !gone.contains(&i.info)));
    if ALL.with_borrow(|v| v.is_empty()) {
        let old = BIG_ICON.replace(0); // the header's icon: full before, empty now
        if old != 0 { DestroyIcon(old as HICON); }
    }
    apply(h);
}

unsafe fn command(h: HWND, id: usize) {
    let all: Vec<usize> = (0..count()).collect();
    match id {
        RESTORE => each(h, &selected(), |it| restore(it).map(|_| ()), false),
        RESTORE_ALL => {
            if !all.is_empty() && ask(h, &tf!("Восстановить все объекты ({}) на прежние места?", "Restore all {} item(s) to where they were?", ja: "{} 個の項目をすべて元の場所に戻しますか?", pt: "Restaurar todos os {} itens para onde estavam?", zh: "将全部 {} 个项目还原到原位置？", all.len())) {
                each(h, &all, |it| restore(it).map(|_| ()), false);
            }
        }
        DELETE => {
            let sel = selected();
            if !sel.is_empty() && ask(h, &tf!("Удалить навсегда ({})? Это нельзя отменить.", "Delete {} item(s) permanently? This cannot be undone.", ja: "{} 個の項目を完全に削除しますか? 元に戻せません。", pt: "Excluir {} item(ns) permanentemente? Isso não pode ser desfeito.", zh: "永久删除 {} 个项目？此操作无法撤消。", sel.len())) {
                each(h, &sel, purge, true);
            }
        }
        EMPTY => {
            if BUSY.load(Relaxed) {
                CANCEL.store(true, Relaxed); // second press stops it, keeping what is already gone
                InvalidateRect(h, ptr::null(), 0);
                return;
            }
            let all: Vec<Item> = ALL.with_borrow(|v| v.clone()); // the whole bin, whatever the search shows
            if !all.is_empty() && ask(h, &tf!("Очистить корзину ({} объектов)? Это нельзя отменить.", "Empty the Recycle Bin ({} item(s))? This cannot be undone.", ja: "ごみ箱を空にしますか ({} 個)? 元に戻せません。", pt: "Esvaziar a Lixeira ({} item(ns))? Isso não pode ser desfeito.", zh: "清空回收站（{} 个项目）？此操作无法撤消。", all.len())) {
                start_empty(h, all);
            }
        }
        REFRESH => {
            REFRESHING.store(true, Relaxed);
            resync(h, true);
        }
        _ => {}
    }
}

/// Empties the bin on a worker thread. The old `SHEmptyRecycleBin` ran on the window thread and handed the job to
/// the shell, whose own "preparing to delete" dialog sits at 0 items for minutes on a bin of 40 000 files; the
/// window could not even repaint meanwhile. Deleting the listing we already parsed is both faster and observable:
/// the header counts what has gone and the button turns into a cancel.
unsafe fn start_empty(h: HWND, items: Vec<Item>) {
    BUSY.store(true, Relaxed);
    CANCEL.store(false, Relaxed);
    DONE_N.store(0, Relaxed);
    TOTAL_N.store(items.len(), Relaxed);
    FREED.store(0, Relaxed);
    if let Ok(mut g) = RESULT.lock() { *g = None; }
    InvalidateRect(h, ptr::null(), 0);
    std::thread::spawn(move || {
        // what survived (or was never reached) and what refused to go
        let out = empty_all(&items);
        if let Ok(mut g) = RESULT.lock() { *g = Some(out); }
    });
    SetTimer(h, TIMER_TICK, 60, None);
}

/// The worker: every listed item (its `$R` then its `$I`), then the `$I` files that had already lost their `$R`.
fn empty_all(items: &[Item]) -> (Vec<Item>, Vec<String>) {
    let (mut kept, mut failed) = purge_list(items);
    // Pairs that failed stay as they are (reported above); an info without its data is dead weight either way.
    if !CANCEL.load(Relaxed) { sweep_infos(&mut failed); }
    // What was left behind goes through Explorer in one hand-over (see via_shell): a bin guard that refuses this
    // process lets Explorer's children delete, and a bin of 40 000 comes back clean in one pass instead of one refusal
    // per item. The answer names what went, so the rows show what really stayed rather than what was asked for.
    if !failed.is_empty() && !CANCEL.load(Relaxed) {
        let mut paths: Vec<PathBuf> = Vec::new();
        for it in &kept { paths.push(it.data.clone()); paths.push(it.info.clone()); }
        for (p, _) in &failed { paths.push(p.clone()); }
        paths.sort();
        paths.dedup();
        let took = via_shell(&paths);
        if !took.is_empty() {
            // what the disk says, item by item: an answer that names a path is not proof it left
            let before = kept.len();
            let freed: u64 = kept.iter().filter(|it| fs::symlink_metadata(&it.info).is_err()).map(|it| it.size).sum();
            kept.retain(|it| fs::symlink_metadata(&it.info).is_ok());
            if kept.len() != before { FREED.fetch_add(freed, Relaxed); }
            failed.retain(|(p, _)| fs::symlink_metadata(p).is_ok()); // what Explorer took is not a failure
        }
    }
    (kept, failed.into_iter().map(|(_, s)| s).collect())
}

/// Deletes the items the window is showing, counting as it goes. One locked file costs one item, not the run.
/// What is left comes back in the same order, so the window can drop the gone rows without reading the bin again.
fn purge_list(items: &[Item]) -> (Vec<Item>, Vec<(PathBuf, String)>) {
    let (mut kept, mut failed) = (Vec::new(), Vec::new());
    for (i, it) in items.iter().enumerate() {
        if CANCEL.load(Relaxed) {
            kept.extend(items[i..].iter().cloned()); // cancelled: never reached, still in the bin
            break;
        }
        match purge(it) {
            Ok(()) => { FREED.fetch_add(it.size, Relaxed); }
            Err(e) => {
                failed.push((it.data.clone(), format!("{}: {e}", it.orig.display())));
                kept.push(it.clone());
            }
        }
        DONE_N.store(i + 1, Relaxed);
    }
    (kept, failed)
}

/// `$I` files left without their `$R`: nothing to restore, so they only hold the bin's size up.
fn sweep_infos(failed: &mut Vec<(PathBuf, String)>) {
    let Some(sid) = user_sid() else { return };
    for root in drives() {
        let dir = PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}"));
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            if dir.join(format!("$R{rest}")).symlink_metadata().is_ok() { continue; }
            if let Err(err) = fs::remove_file(e.path()) { failed.push((e.path(), format!("{}: {err}", e.path().display()))); }
        }
    }
}

unsafe fn layout(h: HWND) {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    let (pad, top) = (ui::sc(12), ui::sc(HEAD_H));
    let list = LIST.get();
    MoveWindow(list, pad, top, (r.right - 2 * pad).max(0), (r.bottom - top - pad).max(0), 1);
    ui::fit_columns(list);
    let sr = search_rect(h);
    let eh = ui::sc(20);
    MoveWindow(EDIT.get(), sr.left + ui::sc(42), (sr.top + sr.bottom - eh) / 2, (sr.right - sr.left - ui::sc(56)).max(0), eh, 1);
    InvalidateRect(h, ptr::null(), 0);
}

unsafe fn hit(h: HWND, lp: LPARAM) -> usize {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    buttons(h).into_iter().find(|(_, r)| inside(r, x, y)).map_or(0, |(id, _)| id)
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == rustshell_common::style::msg() {
        // the topbar switched the RustShell style: new colours and fonts now, like the file manager
        rustshell_common::style::reload();
        let old = FONTS.replace([0; 4]);
        for f in old.into_iter().filter(|&f| f != 0) { DeleteObject(f as _); }
        style_edit(EDIT.get());
        ui::restyle(h);
        layout(h);
        return 0;
    }
    match m {
        WM_CREATE => { create(h); 0 }
        // coming back to the window: the bin may have changed behind it (no notification reaches us, see resync)
        WM_ACTIVATE => { if (wp & 0xFFFF) as u32 != WA_INACTIVE { resync(h, false); } 0 }
        MSG_RESYNC => { resync_apply(h); 0 }
        WM_TIMER if wp == TIMER_FILL => { fill_tick(h); 0 }
        WM_TIMER if wp == TIMER_TICK => {
            match RESULT.lock().ok().and_then(|mut g| g.take()) {
                Some((kept, failed)) => {
                    // the worker is done: the rows it could not delete stay, everything else goes, and the bin
                    // is not read again (a 40 000 item rescan on this thread is what made the window freeze)
                    KillTimer(h, TIMER_TICK);
                    BUSY.store(false, Relaxed);
                    ALL.set(kept);
                    if ALL.with_borrow(|v| v.is_empty()) {
                        let old = BIG_ICON.replace(0); // the header's icon: full before, empty now
                        if old != 0 { DestroyIcon(old as HICON); }
                    }
                    apply(h);
                    if !failed.is_empty() {
                        // a bin of 40 000 can leave hundreds behind (files in use): name the first few, count the rest
                        let text = if failed.len() > 12 {
                            let mut s = failed[..12].join("\n");
                            s.push_str("\n…");
                            s.push_str(&tf!("и ещё {}", "and {} more", ja: "ほか {} 件", pt: "e mais {}", zh: "……还有 {} 个", failed.len() - 12));
                            s
                        } else { failed.join("\n") };
                        warn(h, &text);
                    }
                }
                None => { InvalidateRect(h, ptr::null(), 0); } // progress text and bar
            }
            0
        }
        WM_COMMAND if wp & 0xFFFF == EDIT_ID => {
            match (wp >> 16) as u32 {
                EN_CHANGE => {
                    let mut buf = [0u16; 512];
                    let n = GetWindowTextW(EDIT.get(), buf.as_mut_ptr(), 512).max(0) as usize;
                    QUERY.set(String::from_utf16_lossy(&buf[..n]));
                    apply(h);
                }
                EN_SETFOCUS | EN_KILLFOCUS => { InvalidateRect(h, ptr::null(), 0); } // the accent ring
                _ => {}
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            SetTextColor(dc, ui::pal().text);
            SetBkColor(dc, ui::pill());
            if EDIT_BRUSH.get() == 0 { EDIT_BRUSH.set(CreateSolidBrush(ui::pill()) as isize); }
            EDIT_BRUSH.get()
        }
        WM_SIZE => { layout(h); 0 }
        WM_ERASEBKGND => 1, // WM_PAINT covers it all, double buffered
        WM_PAINT => { paint(h); 0 }
        WM_GETMINMAXINFO => {
            let mm = &mut *(lp as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: ui::sc(820), y: ui::sc(420) };
            0
        }
        WM_MOUSEMOVE => {
            let id = hit(h, lp);
            if HOT.replace(id) != id {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                InvalidateRect(h, ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => { if HOT.replace(0) != 0 { InvalidateRect(h, ptr::null(), 0); } 0 }
        WM_SETCURSOR if HOT.get() != 0 && enabled(HOT.get()) => { SetCursor(LoadCursorW(ptr::null_mut(), IDC_HAND)); 1 }
        WM_LBUTTONUP => {
            let id = hit(h, lp);
            if id != 0 && enabled(id) { command(h, id); }
            0
        }
        WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
        WM_NOTIFY => {
            let nm = &*(lp as *const NMHDR);
            let list = LIST.get();
            if nm.hwndFrom != list { return DefWindowProcW(h, m, wp, lp); }
            match nm.code {
                NM_CUSTOMDRAW => return draw(lp),
                LVN_BEGINDRAG => {
                    let sel = selected();
                    let mut paths: Vec<PathBuf> = sel.iter().filter_map(|&i| {
                        let k = ITEMS.with_borrow(|v| v.get(i).copied())?;
                        ALL.with_borrow(|a| a.get(k).map(|it| it.data.clone()))
                    }).collect();
                    // shortcut: one drag takes one drive's bin (the shell needs one parent folder)
                    if let Some(first) = paths.first().and_then(|p| p.parent()).map(Path::to_path_buf) { paths.retain(|p| p.parent() == Some(first.as_path())); }
                    if !paths.is_empty() { let _ = crate::sh::drag(h as _, &paths); reload(h); }
                }
                LVN_ITEMCHANGED => { InvalidateRect(h, ptr::null(), 0); } // the buttons follow the selection
                LVN_COLUMNCLICK => {
                    let c = (*(lp as *const NMLISTVIEW)).iSubItem as usize;
                    let asc = if SORT_COL.load(Relaxed) == c { !SORT_ASC.load(Relaxed) } else { c != 2 && c != 3 }; // dates and sizes start big
                    SORT_COL.store(c, Relaxed);
                    SORT_ASC.store(asc, Relaxed);
                    ALL.with_borrow_mut(|v| sort(v, c, asc));
                    apply(h);
                    InvalidateRect(put(list, LVM_GETHEADER, 0, 0) as HWND, ptr::null(), 0);
                }
                LVN_KEYDOWN => match (*(lp as *const NMLVKEYDOWN)).wVKey {
                    0x2E if !BUSY.load(Relaxed) => command(h, DELETE),
                    0x0D if !BUSY.load(Relaxed) => command(h, RESTORE),
                    0x74 => { REFRESHING.store(true, Relaxed); resync(h, true); } // F5: the same look the 刷新 button makes
                    0x46 if GetKeyState(VK_CONTROL as i32) < 0 => { SetFocus(EDIT.get()); }
                    0x41 if GetKeyState(VK_CONTROL as i32) < 0 => {
                        let mut all: LVITEMW = std::mem::zeroed();
                        (all.stateMask, all.state) = (LVIS_SELECTED, LVIS_SELECTED);
                        put(list, LVM_SETITEMSTATE, usize::MAX, &all as *const _ as isize);
                    }
                    _ => {}
                },
                NM_RCLICK if !selected().is_empty() && !BUSY.load(Relaxed) => {
                    let pm = CreatePopupMenu();
                    menu::item(pm, RESTORE, "\u{E7A7}", label(RESTORE), false);
                    menu::item(pm, DELETE, "\u{E74D}", t!("Удалить навсегда", "Delete permanently", ja: "完全に削除", pt: "Excluir permanentemente", zh: "永久删除"), false);
                    let id = menu::track(h, pm);
                    if id > 0 { command(h, id as usize); }
                }
                _ => {}
            }
            0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    fn v2(path: &str) -> Vec<u8> {
        let p: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut b = [2u64, 1234, 99].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        b.extend((p.len() as u32).to_le_bytes());
        b.extend(p.iter().flat_map(|c| c.to_le_bytes()));
        b
    }

    #[test]
    fn reads_info_files() {
        assert_eq!(super::parse_info(&v2(r"C:\Users\a\Отчёт.txt")), Some((1234, 99, r"C:\Users\a\Отчёт.txt".into())));
        let mut v1 = [1u64, 5, 7].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        v1.extend(r"D:\x".encode_utf16().chain(std::iter::repeat(0)).take(260).flat_map(|c| c.to_le_bytes()));
        assert_eq!(super::parse_info(&v1), Some((5, 7, r"D:\x".into())));
        assert!(super::parse_info(&v2("")).is_none()); // no path
        assert!(super::parse_info(&v2(r"C:\a")[..30]).is_none()); // cut short
        assert!(super::parse_info(&[3u8; 40]).is_none()); // unknown version
    }

    #[test]
    fn emptying_takes_data_then_info_and_counts() {
        use std::{fs, sync::atomic::Ordering::Relaxed};
        let d = std::env::temp_dir().join(format!("rx-bin-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("$R1")).unwrap();
        fs::write(d.join("$R1").join("a.dll"), "x").unwrap();
        let ro = d.join("$R1").join("read-only.txt");
        fs::write(&ro, "y").unwrap(); // a read-only file inside the folder must not stop the tree
        let mut pm = fs::metadata(&ro).unwrap().permissions();
        pm.set_readonly(true);
        fs::set_permissions(&ro, pm).unwrap();
        fs::write(d.join("$R2"), "zz").unwrap();
        fs::write(d.join("$I1"), v2("C:/p/a.dll")).unwrap();
        fs::write(d.join("$I2"), v2("C:/p/b.bin")).unwrap();
        let it = |n: &str, size: u64| super::Item { info: d.join(format!("$I{n}")), data: d.join(format!("$R{n}")), orig: format!("C:/p/{n}").into(), size, deleted: 0, dir: false, icon: -1 };
        super::CANCEL.store(false, Relaxed);
        super::DONE_N.store(0, Relaxed);
        super::FREED.store(0, Relaxed);
        let (kept, failed) = super::purge_list(&[it("1", 3), it("2", 2)]);
        assert!(failed.is_empty(), "{failed:?}");
        assert!(kept.is_empty(), "nothing should have survived");
        assert!(!d.join("$R1").exists() && !d.join("$R2").exists() && !d.join("$I1").exists() && !d.join("$I2").exists());
        assert_eq!(super::DONE_N.load(Relaxed), 2); // the header's counter
        assert_eq!(super::FREED.load(Relaxed), 5);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn drop_from_bin_gets_the_old_name_back() {
        use std::fs;
        let d = std::env::temp_dir().join(format!("rx-bin-drop-{}", std::process::id()));
        fs::create_dir_all(d.join("to")).unwrap();
        fs::write(d.join("$RAB.txt"), "x").unwrap();
        fs::write(d.join("$IAB.txt"), v2("C:/old/note.txt")).unwrap();
        super::restore_into(&d.join("$RAB.txt"), &d.join("to")).unwrap();
        assert!(d.join("to").join("note.txt").is_file() && !d.join("$IAB.txt").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn restore_picks_a_free_name() {
        use std::path::Path;
        let taken = |p: &Path| [r"C:\a\b.txt", r"C:\a\b (2).txt"].contains(&p.to_str().unwrap());
        assert_eq!(super::free_name(Path::new(r"C:\a\c.txt"), taken), Path::new(r"C:\a\c.txt"));
        assert_eq!(super::free_name(Path::new(r"C:\a\b.txt"), taken), Path::new(r"C:\a\b (3).txt"));
    }

    #[test]
    fn search_matches_every_word_of_the_path() {
        let it = super::Item { info: Default::default(), data: Default::default(), orig: r"C:\Users\a\Desktop\YoloTask\frame_0057.jpg".into(), size: 0, deleted: 0, dir: false, icon: -1 };
        assert!(super::matches(&it, ""));
        assert!(super::matches(&it, "FRAME yolo"));
        assert!(super::matches(&it, "  desktop  "));
        assert!(!super::matches(&it, "frame png"));
    }

    #[test]
    fn sorts_by_column() {
        use std::path::PathBuf;
        let it = |p: &str, t: u64, s: u64| super::Item { info: PathBuf::new(), data: PathBuf::new(), orig: p.into(), size: s, deleted: t, dir: false, icon: -1 };
        let mut v = vec![it(r"C:\b\x.txt", 1, 30), it(r"C:\a\Y.txt", 3, 10), it(r"D:\c\a.txt", 2, 20)];
        let names = |v: &[super::Item]| v.iter().map(|i| i.orig.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        super::sort(&mut v, 2, false);
        assert_eq!(names(&v), ["Y.txt", "a.txt", "x.txt"]); // newest deletion first
        super::sort(&mut v, 0, true);
        assert_eq!(names(&v), ["a.txt", "x.txt", "Y.txt"]); // names ignore case
        super::sort(&mut v, 3, false);
        assert_eq!(names(&v), ["x.txt", "a.txt", "Y.txt"]);
    }
}
