// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
// Own flyouts instead of the stock Windows ones: Start (search + all apps + power), Wi-Fi, volume, battery
// (+ brightness), calendar. One popup window; what it shows depends on `Kind`.
use super::*;
use std::sync::Mutex;
use std::{
    collections::HashMap,
    sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Quick,
    Wifi,
    Cal,
    Start,
    Menu, // right-click menu of the bar
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    VolSlide,
    BrightSlide,
    Mute,
    WifiSwitch,
    Tile(u8),
    WifiMore,
    Net(usize),
    NetOff, // the connected network's Disconnect button (shown on hover)
    Ctx(u8), // an item of the Wi-Fi panel's right-click menu
    Settings(&'static str),
    Menu(u8),
    CalPrev,
    CalNext,
    CalToday,
    Note(u32), // dismiss this notification
    NoteClear,
    App(usize), // a row of the filtered list: index into that list (an app row or one of a folder's apps)
    Grp(usize), // a folder row of the filtered list, by its index there: opens into its apps
    Power(u8),  // 0 lock, 1 sleep, 2 restart, 3 shut down
    Media(u8),  // quick settings' player: 0 previous, 1 play / pause, 2 next
    Keyboard,   // the on-screen keyboard button in the Start search field
    Store,      // the mod store banner, always at the top of Start
    Recent(usize), // a tile of Start's recent pane: index into RECENT
    Scroll,       // the Start list's own scrollbar: pressing or dragging it moves the list
}

/// Start's banner: the mod store lives in the search card (rs-launcher), opened on its "mods" page (hotkey id 3).
unsafe fn open_store() -> bool {
    let h = FindWindowW(wide("rs_launcher").as_ptr(), null());
    if h.is_null() {
        return false;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    AllowSetForegroundWindow(pid); // the card must take the keyboard
    PostMessageW(h, WM_HOTKEY, 3, 0);
    true
}

/// The touch keyboard (TabTip), else the classic on-screen keyboard. Windows opens it by itself only for the Explorer shell.
fn touch_keyboard() {
    let tip = std::env::var_os("CommonProgramFiles").map(|p| std::path::PathBuf::from(p).join(r"microsoft shared\ink\TabTip.exe"));
    let exe = tip.filter(|p| p.is_file()).unwrap_or_else(|| "osk.exe".into());
    let _ = std::process::Command::new(exe).spawn();
}

struct Net {
    ssid: String,
    q: i32,
    secure: bool,
    profile: Option<String>,
    connected: bool,
    auth: i32,
    g: windows_sys::core::GUID, // the adapter that sees it
}

struct Conn {
    ssid: String,
    auth: i32,
    q: i32,
    rx: u32, // Mbps
    tx: u32,
    phy: &'static str,
}

fn auth_name(a: i32) -> &'static str {
    match a {
        1 => t!("Открытая", "Open", ja: "オープン", pt: "Aberta", zh: "开放"),
        2 => "WEP",
        3 => "WPA",
        4 => "WPA‑Personal",
        6 => "WPA2",
        7 => "WPA2‑Personal",
        8 => "WPA3",
        9 => "WPA3‑Personal",
        _ => t!("Защищено", "Secured", ja: "保護あり", pt: "Protegida", zh: "已加密"),
    }
}

fn phy_name(t: i32) -> &'static str {
    match t {
        7 => "Wi‑Fi 4",
        8 => "Wi‑Fi 5",
        10 => "Wi‑Fi 6",
        11 => "Wi‑Fi 7",
        4..=6 => "802.11a/b/g",
        _ => "Wi‑Fi",
    }
}

/// One Start menu shortcut: what the row says, what it opens, and the folder row it is folded under (`NO_GROUP`: it stands
/// on its own).
struct App {
    name: String,
    target: Vec<u16>,
    group: usize,
    stamp: u64, // the shortcut file's creation time: the newest three are the ones the list opens with
}
const NO_GROUP: usize = usize::MAX;

/// One line of the app list that stands for several shortcuts of one folder — a folder of the Start menu tree, or a set of
/// shortcuts that point into one program's own folder. Windows folds the same way; a list that repeats one program four
/// times (360压缩, 360压缩官网, ...) is a list nobody reads.
struct Grp {
    name: String,
    icon: Vec<u16>,   // the folder to take the icon from; empty = the first app's own icon
    apps: Vec<usize>, // indices into APPS, in name order
}

/// A row of the app list: a shortcut that stands on its own, a folder row, or a shortcut shown under the folder row that
/// was just opened.
#[derive(Clone, Copy, PartialEq)]
enum Entry {
    App(usize),
    Grp(usize),
    Sub(usize),
    Sep, // the rule between the newest installs and the rest of the list: a row of height, no row to click
}

static APPS: Mutex<Vec<App>> = Mutex::new(Vec::new());
static GROUPS: Mutex<Vec<Grp>> = Mutex::new(Vec::new());
// bumped whenever the query or what the list is made of changes. Global, not per-thread: `load_apps` rescans on a worker
// thread and replaces APPS/GROUPS, and a bump it made in its own thread-local left this thread's cached list "valid" while
// its indices already stood for other apps — the Start list then read in no order at all.
static FILT_GEN: AtomicU64 = AtomicU64::new(0);
pub static PREVIEW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // `--preview`: stays open without focus
static BRIGHT: AtomicI32 = AtomicI32::new(-1); // -1 = no controllable display (desktop PC)
const ROWS: usize = 16; // 64 + 16 × 32 = 576: the list ends level with the bottom of the recent pane
const ROW_H: i32 = 32; // the pitch of a row in the app list
const LIST_Y: i32 = 64; // the app list starts right under the search field: the store banner moved to the right column
const LIST_R: i32 = 412; // the app list's right edge: the recent pane takes the rest of the panel
const RECENT_X: i32 = 428; // where that pane starts
const STORE_Y: i32 = 64; // the mod store banner heads the right column
const STORE_H: i32 = 52;
const RECENT_MAX: usize = 12;
const RECENT_COLS: i32 = 3;
const NEWEST_ROWS: usize = 3; // how many freshly installed apps the list opens with, before its rule
const SB_X: i32 = LIST_R + 4; // the list's own scrollbar stands in the gutter before the recent pane
const SB_W: i32 = 5;

/// The track of the Start list's scrollbar, top and bottom — in screen pixels, since a press lands in that space.
fn sb_track() -> (i32, i32) {
    (sc(LIST_Y), sc(LIST_Y + ROW_H * ROWS as i32))
}

/// The scrollbar's thumb — top and height — or None when every row already fits and there is nothing to drag.
fn sb_thumb() -> Option<(i32, i32)> {
    let n = filtered().len();
    let max = n.saturating_sub(ROWS);
    if max == 0 {
        return None;
    }
    let (t, b) = sb_track();
    let h = ((b - t) * ROWS as i32 / n as i32).max(sc(34));
    let travel = (b - t - h).max(1);
    Some((t + (travel as f32 * SCROLL.get() as f32 / max as f32).round() as i32, h))
}

/// Puts the list where a press on the scrollbar points: the thumb's middle follows the pointer.
fn sb_jump(y: i32) {
    let max = filtered().len().saturating_sub(ROWS);
    let (t, b) = sb_track();
    let Some((_, h)) = sb_thumb() else { return };
    let travel = (b - t - h).max(1);
    let f = ((y - t - h / 2) as f32 / travel as f32).clamp(0.0, 1.0);
    SCROLL.set((f * max as f32).round() as usize);
}

/// GB2312 lays its first block of everyday characters out in pinyin order, so the code alone names the letter: each letter's
/// block starts at the code on the left. A character outside that block (a rare one, level two's radical order) gets no letter.
const PY_ROWS: [(u16, char); 23] = [
    (0xB0A1, 'A'),
    (0xB0C5, 'B'),
    (0xB2C1, 'C'),
    (0xB4EE, 'D'),
    (0xB6EA, 'E'),
    (0xB7A2, 'F'),
    (0xB8C1, 'G'),
    (0xB9FE, 'H'),
    (0xBBF7, 'J'),
    (0xBFA6, 'K'),
    (0xC0AC, 'L'),
    (0xC2E8, 'M'),
    (0xC4C3, 'N'),
    (0xC5B6, 'O'),
    (0xC5BE, 'P'),
    (0xC6DA, 'Q'),
    (0xC8BB, 'R'),
    (0xC8F6, 'S'),
    (0xCBFA, 'T'),
    (0xCDDA, 'W'),
    (0xCEF4, 'X'),
    (0xD1B9, 'Y'),
    (0xD4D1, 'Z'),
];

/// One character's GB2312 code (code page 936 keeps that layout), the table both the letter and the inner order are read out
/// of. None for a character that code page has no place for.
fn gb_code(c: char) -> Option<u16> {
    let w = wide(&c.to_string());
    let mut b = [0u8; 2];
    let n = unsafe { windows_sys::Win32::Globalization::WideCharToMultiByte(936, 0, w.as_ptr(), 1, b.as_mut_ptr(), 2, null(), null_mut()) };
    if n != 2 {
        return None;
    }
    Some(((b[0] as u16) << 8) | b[1] as u16)
}

/// The pinyin initial of one Chinese character, read out of its GB2312 code. None for anything the everyday block does not
/// cover (a rare character, or one of the radical-ordered rows after it).
fn pinyin_initial(c: char) -> Option<char> {
    let code = gb_code(c)?;
    if !(0xB0A1..=0xD7F9).contains(&code) {
        return None;
    }
    PY_ROWS.iter().rev().find(|(start, _)| code >= *start).map(|(_, l)| *l)
}

/// The letter a row answers to in the index down the list's left edge: A–Z for a Latin name, the pinyin initial of its first
/// character for a Chinese one, `#` for a name that starts with a digit, a symbol or a character without a letter.
fn index_letter(name: &str) -> char {
    match name.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
        Some(c) if !c.is_ascii() => pinyin_initial(c).unwrap_or('#'),
        _ => '#',
    }
}

/// Days since 1970-01-01 for a civil date, and back again: Howard Hinnant's two algorithms, so the date needs no time API.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The local wall clock's distance from UTC, in seconds: the two clocks the bar already links differ by exactly that.
fn utc_offset() -> i64 {
    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let local = unsafe {
        let mut st: SYSTEMTIME = zeroed();
        GetLocalTime(&mut st);
        days_from_civil(st.wYear as i64, st.wMonth as i64, st.wDay as i64) * 86400
            + st.wHour as i64 * 3600
            + st.wMinute as i64 * 60
            + st.wSecond as i64
    };
    local - utc
}

/// The day a shortcut was created, "2027-01-01", the way the newest rows date themselves in the list. Empty when unknown.
fn install_day(stamp: u64) -> String {
    if stamp == 0 {
        return String::new();
    }
    let local = stamp as i64 + utc_offset();
    let (y, m, d) = civil_from_days(local.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// The key the A–Z body sorts by: the letter, then the name. A Chinese name carries its first character's GB2312 code there,
/// because that block runs in pinyin order (百度 before 帮助 before 步骤); the code also lands after the Latin names of the
/// same letter, so each block reads Latin first, then Chinese — and a Chinese row called 安全中心 stands in A beside
/// Accessibility instead of after every Latin name, the way a raw character order put it.
fn sort_key(name: &str) -> String {
    let letter = index_letter(name);
    match name.chars().next().filter(|c| !c.is_ascii()).and_then(gb_code) {
        // `~` sorts after every lower-case letter, so the Chinese of a block always follow its Latin rows
        Some(code) => format!("{letter}~{code:04x}{}", name.to_lowercase()),
        None => format!("{letter}{}", name.to_lowercase()),
    }
}

thread_local! {
    static FLY: Cell<Option<Kind>> = const { Cell::new(None) };
    static FH: Cell<HWND> = const { Cell::new(null_mut()) };
    static DEACT: Cell<(Option<Kind>, u64)> = const { Cell::new((None, 0)) }; // panel closed by losing focus, and when
    static CAL: Cell<(i32, i32)> = const { Cell::new((2026, 1)) };
    static NETS: RefCell<Vec<Net>> = const { RefCell::new(Vec::new()) };
    static CONN: RefCell<Option<Conn>> = const { RefCell::new(None) };
    static PASS: RefCell<Option<(usize, String)>> = const { RefCell::new(None) };
    static NOTE: RefCell<String> = const { RefCell::new(String::new()) };
    static CONNECTING: RefCell<Option<(String, u64)>> = const { RefCell::new(None) }; // the network being joined and since when: its row animates
    static CTX: RefCell<Option<(String, i32, i32, u64)>> = const { RefCell::new(None) }; // Wi-Fi right-click menu: network (by name: the list reorders), x, y (px), opened at
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static SELALL: Cell<bool> = const { Cell::new(false) }; // Ctrl+A in the search: the next key replaces the query
    static ICONS: RefCell<HashMap<Vec<u16>, HICON>> = RefCell::new(HashMap::new()); // by path: the app list is reloaded and reordered
    static SEL: Cell<usize> = const { Cell::new(0) }; // Start: the row Enter opens (arrow keys move it)
    static OVER: Cell<Option<Act>> = const { Cell::new(None) };
    static DRAG: Cell<u8> = const { Cell::new(0) }; // 0 none, 1 volume slider, 2 brightness slider
    static MENU_X: Cell<i32> = const { Cell::new(0) };
    static CONFIRM: Cell<i32> = const { Cell::new(-1) };
    static FIN: Cell<(i32, i32)> = const { Cell::new((0, 0)) }; // where the open flyout rests
    static T0: Cell<u64> = const { Cell::new(0) }; // when it started opening
    static JUST: RefCell<(String, u64)> = const { RefCell::new((String::new(), 0)) }; // the app pinned last and when: its row pulses
    static GHOST: Cell<(HWND, u64, (i32, i32))> = const { Cell::new((null_mut(), 0, (0, 0))) }; // the closing flyout: window, start, position
    static BOX: Cell<bool> = const { Cell::new(true) }; // Start: the search field has the keyboard focus (an accent ring and a caret)
    static CARET: Cell<bool> = const { Cell::new(true) }; // the caret's blink phase
    // What the last filtered() answered, with the state it was computed for. A paint asks three or four times (the rows,
    // the hit rects, the selected app): the list is only rebuilt when the query, the pinned set or the app list changed.
    static FILT: RefCell<Option<(u64, usize, usize, std::rc::Rc<Vec<Entry>>)>> = const { RefCell::new(None) };
    static OPENED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) }; // Start: the folder rows opened, by GROUPS index
    static PAINTER: RefCell<Option<Painter>> = RefCell::new(None); // the panel's bitmap, DC and fonts, kept between paints
    static IN_PAINT: Cell<bool> = const { Cell::new(false) }; // a paint is on the stack: a shell call inside it pumped a message
    static SBAR: Cell<bool> = const { Cell::new(false) }; // the Start list's scrollbar is being dragged
    // what the screen showed behind the open panel before it appeared: the pixels its corners fade into
    static SHOT: RefCell<Option<rustshell_common::style::Shot>> = const { RefCell::new(None) };
}

/// The corner diameter a flyout card is drawn with.
fn card_rad() -> i32 {
    if style().square() { 0 } else { rr(16) }
}

/// Cuts the window of a card to its rounded shape. The region is concentric with the drawn arc and a couple of px wider, so
/// the pixels that carry the corner fade are never clipped away, and the region's own staircase falls past them where the
/// card has already painted the desktop.
unsafe fn apply_cut(hw: HWND, w: i32, h: i32) {
    let rad = card_rad();
    if rad <= 0 {
        SetWindowRgn(hw, null_mut(), 1);
        return;
    }
    let m = sc(2);
    let d = rad + 2 * m;
    SetWindowRgn(hw, CreateRoundRectRgn(-m, -m, w + m + 1, h + m + 1, d, d), 1);
}

/// Takes what the screen shows behind `r` (with a margin), the pixels the card's corners are blended into. It has to be
/// taken while the panel is still invisible or still the old one, or the shot would hold the panel itself.
unsafe fn grab_backdrop(r: RECT) {
    let pad = sc(24);
    let (vx, vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
    let (vw, vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    let shot = RECT {
        left: (r.left - pad).max(vx),
        top: (r.top - pad).max(vy),
        right: (r.right + pad).min(vx + vw),
        bottom: (r.bottom + pad).min(vy + vh),
    };
    SHOT.with_borrow_mut(|s| *s = rustshell_common::style::Shot::take(shot));
}

/// January..December in the UI language; Japanese and Chinese name the month by its number (see `month_title`).
fn month_name(m: i32) -> &'static str {
    [
        t!("Январь", "January", ja: "1月", pt: "Janeiro", zh: "1月"),
        t!("Февраль", "February", ja: "2月", pt: "Fevereiro", zh: "2月"),
        t!("Март", "March", ja: "3月", pt: "Março", zh: "3月"),
        t!("Апрель", "April", ja: "4月", pt: "Abril", zh: "4月"),
        t!("Май", "May", ja: "5月", pt: "Maio", zh: "5月"),
        t!("Июнь", "June", ja: "6月", pt: "Junho", zh: "6月"),
        t!("Июль", "July", ja: "7月", pt: "Julho", zh: "7月"),
        t!("Август", "August", ja: "8月", pt: "Agosto", zh: "8月"),
        t!("Сентябрь", "September", ja: "9月", pt: "Setembro", zh: "9月"),
        t!("Октябрь", "October", ja: "10月", pt: "Outubro", zh: "10月"),
        t!("Ноябрь", "November", ja: "11月", pt: "Novembro", zh: "11月"),
        t!("Декабрь", "December", ja: "12月", pt: "Dezembro", zh: "12月"),
    ][(m.clamp(1, 12) - 1) as usize]
}

/// The calendar header: "Сентябрь 2026", "2026年9月".
fn month_title(y: i32, m: i32) -> String {
    match rustshell_common::lang!() {
        rustshell_common::Lang::Ja | rustshell_common::Lang::Zh => format!("{y}年{m}月"),
        _ => format!("{} {y}", month_name(m)),
    }
}

/// Weekday initials of the calendar's first row, Monday first.
fn weekday_initials() -> [&'static str; 7] {
    [
        t!("Пн", "Mo", ja: "月", pt: "seg", zh: "一"),
        t!("Вт", "Tu", ja: "火", pt: "ter", zh: "二"),
        t!("Ср", "We", ja: "水", pt: "qua", zh: "三"),
        t!("Чт", "Th", ja: "木", pt: "qui", zh: "四"),
        t!("Пт", "Fr", ja: "金", pt: "sex", zh: "五"),
        t!("Сб", "Sa", ja: "土", pt: "sáb", zh: "六"),
        t!("Вс", "Su", ja: "日", pt: "dom", zh: "日"),
    ]
}

// ---------- data ----------

/// Background: collects the Start menu shortcuts once, folded into the folders they belong to.
pub fn load_apps() {
    // (name, .lnk path, folder inside Programs ("" at the tree's top), that folder's own path, when the shortcut was created)
    fn walk(dir: &std::path::Path, rel: &str, depth: u8, out: &mut Vec<(String, Vec<u16>, String, PathBuf, u64)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && depth < 4 {
                let name = e.file_name().to_string_lossy().to_string();
                let sub = if rel.is_empty() { name } else { format!("{rel}\\{name}") };
                walk(&p, &sub, depth + 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                if !name.to_lowercase().contains("uninstall") {
                    let stamp = std::fs::metadata(&p)
                        .and_then(|m| m.created().or_else(|_| m.modified()))
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    out.push((name, wide(&p.to_string_lossy()), rel.to_string(), dir.to_path_buf(), stamp));
                }
            }
        }
    }
    let mut v = Vec::new();
    for (var, sub) in [("ProgramData", r"Microsoft\Windows\Start Menu\Programs"), ("APPDATA", r"Microsoft\Windows\Start Menu\Programs")] {
        if let Some(b) = std::env::var_os(var) {
            walk(&PathBuf::from(b).join(sub), "", 0, &mut v);
        }
    }
    // Store apps (Settings, Calculator, Terminal, Photos...) have no .lnk: the shell's Apps folder lists them
    let have: std::collections::HashSet<String> = v.iter().map(|a| a.0.to_lowercase()).collect();
    for (name, id) in apps_folder() {
        let ok = id.contains('!') || id.to_lowercase().ends_with(".exe") || id.starts_with("Microsoft.Windows."); // apps, not docs / web links
        if !ok || name.to_lowercase().contains("uninstall") {
            continue;
        }
        // 本机 UAC 关掉后纯 UWP 应用一律激活失败，点开只会弹「没有注册类」。有本地替代程序的（商店计算器 → 自研
        // rscalc）就用本地那份顶上，名字也换成本地程序的；没有可替代的就干脆不列这一条，别在开始面板里留死图标。
        if let Some((alt_name, alt_path)) = store_fallback(&id) {
            if have.contains(&alt_name.to_lowercase()) {
                continue;
            }
            v.push((alt_name.to_string(), wide(&alt_path), String::new(), PathBuf::new(), 0));
            continue;
        }
        if !have.contains(&name.to_lowercase()) {
            v.push((name, wide(&format!(r"shell:AppsFolder\{id}")), String::new(), PathBuf::new(), 0));
        }
    }
    v.sort_by_key(|a| a.0.to_lowercase());
    v.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));

    // What shares a line: shortcuts of one folder of the Start menu tree (Windows' own grouping), and — for the ones left
    // loose at the top of that tree — shortcuts that point into one program's own folder, which is how 360压缩 and
    // 360压缩官网 (two shortcuts of one install, both at the top) become one row. A folder of one is not folded: a row that
    // opens into a single row costs a click and saves nothing.
    let mut by_folder: HashMap<String, (String, Vec<u16>, Vec<usize>)> = HashMap::new();
    for (i, item) in v.iter().enumerate() {
        if item.2.is_empty() {
            continue;
        }
        let leaf = item.2.rsplit('\\').next().unwrap_or_default().to_string();
        let dir = wide(&item.3.to_string_lossy());
        by_folder.entry(item.2.to_lowercase()).or_insert_with(|| (leaf, dir, Vec::new())).2.push(i);
    }
    let mut by_target: HashMap<String, (String, Vec<usize>)> = HashMap::new();
    for (i, item) in v.iter().enumerate() {
        if !item.2.is_empty() || wstr(&item.1).starts_with("shell:") {
            continue;
        }
        // the target as the shortcut names it (lower case); "" for a shortcut that has none, a web link among them
        let t = unsafe { lnk_target(&item.1) };
        let Some(dir) = std::path::Path::new(&t).parent().filter(|d| d.components().count() > 1) else { continue };
        let leaf = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
        by_target.entry(dir.to_string_lossy().to_lowercase()).or_insert_with(|| (leaf, Vec::new())).1.push(i);
    }
    let mut groups: Vec<Grp> = Vec::new();
    let mut g_of = vec![NO_GROUP; v.len()];
    // One name, one row: a Start menu folder and the program folder its loose shortcuts point into answer to the same name
    // ("Circuit Design Suite 13.0" and "circuit design suite 13.0" from two hives, or a folder and its own top-level
    // shortcuts), and two rows with one name read as a bug. Their apps share one row.
    let mut merged: HashMap<String, usize> = HashMap::new();
    for (name, icon, idx) in by_folder.into_values().chain(by_target.into_iter().map(|(_, (name, idx))| (name, Vec::new(), idx))) {
        if idx.len() < 2 {
            continue;
        }
        match merged.get(&name.to_lowercase()) {
            Some(&gi) => {
                groups[gi].apps.extend(idx.iter().copied());
                if groups[gi].icon.is_empty() {
                    groups[gi].icon = icon;
                }
            }
            None => {
                merged.insert(name.to_lowercase(), groups.len());
                groups.push(Grp { name, icon, apps: idx }); // the apps keep the list's order: it is sorted by name
            }
        }
    }
    for g in groups.iter_mut() {
        g.apps.sort_unstable();
        g.apps.dedup();
    }
    groups.retain(|g| g.apps.len() >= 2); // a merge may leave one app: then it goes back to being a plain row
    for (gi, g) in groups.iter().enumerate() {
        for &i in &g.apps {
            g_of[i] = gi;
        }
    }
    let apps: Vec<App> = v
        .into_iter()
        .enumerate()
        .map(|(i, (name, target, _, _, stamp))| App { name, target, group: g_of[i], stamp })
        .collect();
    *APPS.lock().unwrap() = apps;
    *GROUPS.lock().unwrap() = groups;
    OPENED.with_borrow_mut(|o| o.clear());
    FILT_GEN.fetch_add(1, Relaxed);
}

/// 商店应用在本机起不来时（UAC 关闭 ⇒ 纯 UWP 无法激活），用本地替代程序顶上去：返回（名字, 启动目标）。
/// 优先给 Start 菜单里的快捷方式（名字和图标都是自己的），没有就退回 exe 本身。
/// 只登记确实装好的替代品，别再往面板里放点不开的图标。
fn store_fallback(id: &str) -> Option<(&'static str, String)> {
    if id.to_ascii_lowercase().starts_with("microsoft.windowscalculator") {
        let exe = r"C:\Program Files\rscalc\rscalc.exe";
        if !std::path::Path::new(exe).exists() {
            return None;
        }
        let lnk = std::env::var_os("APPDATA")
            .map(|b| PathBuf::from(b).join(r"Microsoft\Windows\Start Menu\Programs\计算器.lnk"))
            .filter(|p| p.exists());
        return Some(match lnk {
            Some(l) => ("计算器", l.to_string_lossy().to_string()),
            None => ("计算器", exe.to_string()),
        });
    }
    None
}

/// (display name, app id) of everything in the shell's Apps folder (what the Windows Start menu lists).
pub fn apps_folder() -> Vec<(String, String)> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING},
    };
    let mut out = vec![];
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // this runs on its own thread
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut items = [None];
            let mut got = 0u32;
            if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(it) = items[0].take() else { break };
            let name = |k: SIGDN| {
                it.GetDisplayName(k).ok().map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                })
            };
            if let (Some(n), Some(id)) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_PARENTRELATIVEPARSING)) {
                out.push((n, id));
            }
        }
    }
    out
}

const EN_KEYS: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`";
const RU_KEYS: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";

/// The same keys typed in the other layout: "сркщьу" -> "chrome", "ntktuhfv" -> "телеграм".
fn flip_layout(q: &str) -> String {
    let (en, ru): (Vec<char>, Vec<char>) = (EN_KEYS.chars().collect(), RU_KEYS.chars().collect());
    q.chars().map(|c| en.iter().position(|&x| x == c).map(|i| ru[i]).or_else(|| ru.iter().position(|&x| x == c).map(|i| en[i])).unwrap_or(c)).collect()
}

/// How well an app name matches the query (both lower-case): 0 the name starts with it, 1 a word does, 2 the word
/// initials do ("vsc" = Visual Studio Code), 3 it is somewhere inside; None = no match.
fn score(name: &str, q: &str) -> Option<u8> {
    if q.is_empty() {
        return None;
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if name.starts_with(q) {
        Some(0)
    } else if words.iter().any(|w| w.starts_with(q)) {
        Some(1)
    } else if q.chars().count() >= 2 && initials.starts_with(q) {
        Some(2)
    } else if name.contains(q) {
        Some(3)
    } else {
        None
    }
}

// ---------- apps pinned to the Start panel (empty at first; added from right-click menus) ----------

static PINNED: Mutex<Vec<String>> = Mutex::new(Vec::new()); // paths of .lnk / .exe files, in the order they were added

fn pin_file() -> PathBuf {
    appdata_file("topbar-start.txt")
}

fn pinned_load() {
    *PINNED.lock().unwrap() = std::fs::read_to_string(pin_file()).map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default();
}

// ---------- the apps started from Start lately (the pane on the right of the panel) ----------

static RECENT: Mutex<Vec<String>> = Mutex::new(Vec::new()); // .lnk paths (or shell: ids), most recent first

fn recent_file() -> PathBuf {
    appdata_file("topbar-recent.txt")
}

pub fn recent_load() {
    let mut list: Vec<String> = std::fs::read_to_string(recent_file())
        .map(|s| s.lines().filter(|l| !l.is_empty()).take(RECENT_MAX).map(str::to_string).collect())
        .unwrap_or_default();
    // 最近列表里如果留着起不来的商店应用（本机 UAC 关闭 ⇒ 纯 UWP 无法激活），换成本地替代程序，顺手写回文件
    let mut changed = false;
    for p in list.iter_mut() {
        if let Some(rest) = p.strip_prefix(r"shell:AppsFolder\") {
            if let Some((_, alt)) = store_fallback(rest) {
                *p = alt;
                changed = true;
            }
        }
    }
    list.dedup();
    if changed {
        let _ = std::fs::write(recent_file(), list.join("\n"));
    }
    *RECENT.lock().unwrap() = list;
}

/// Moves the app to the front of the recent list (one entry per app, the newest first), and writes it out.
fn recent_push(path: &str) {
    let mut r = RECENT.lock().unwrap();
    r.retain(|p| !p.eq_ignore_ascii_case(path));
    r.insert(0, path.to_string());
    r.truncate(RECENT_MAX);
    let _ = std::fs::write(recent_file(), r.join("\n"));
}

fn recent_forget(i: usize) {
    let mut r = RECENT.lock().unwrap();
    if i < r.len() {
        drop(r.remove(i));
        let _ = std::fs::write(recent_file(), r.join("\n"));
    }
}

/// The name and the icon key of a recent entry: what the app list calls it when it still holds the shortcut, else the
/// shortcut's own file name — the list is reloaded in the background and a shortcut may be gone by the time it is drawn.
fn recent_view(path: &str) -> (String, Vec<u16>) {
    if let Some(a) = APPS.lock().unwrap().iter().find(|a| wstr(&a.target) == path) {
        return (a.name.clone(), a.target.clone());
    }
    let name = if path.starts_with("shell:") {
        path.rsplit('\\').next().unwrap_or(path).to_string()
    } else {
        std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string())
    };
    (name, wide(path))
}

/// The recent pane's card: the right column under the store banner, down to the power row.
fn recent_card(w: i32, h: i32) -> RECT {
    r(RECENT_X, STORE_Y + STORE_H + 8, w - 16, h - 64)
}

/// The pane's tiles, in reading order, paired with their index in RECENT: three across, as many rows as the card holds.
fn recent_rects(w: i32, h: i32) -> Vec<(RECT, usize)> {
    let card = recent_card(w, h);
    let (pad, gap, th) = (sc(10), sc(8), sc(84));
    let tw = (card.right - card.left - 2 * pad - gap * (RECENT_COLS - 1)) / RECENT_COLS;
    let top = card.top + sc(38);
    let rows_n = ((card.bottom - sc(14) - top) / (th + gap)).max(1);
    let n = RECENT.lock().unwrap().len().min(RECENT_MAX).min((rows_n * RECENT_COLS) as usize);
    (0..n)
        .map(|i| {
            let (c, rw) = (i as i32 % RECENT_COLS, i as i32 / RECENT_COLS);
            let x = card.left + pad + c * (tw + gap);
            let y = top + rw * (th + gap);
            (RECT { left: x, top: y, right: x + tw, bottom: y + th }, i)
        })
        .collect()
}

fn wstr(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}

pub fn start_pinned(path: &str) -> bool {
    PINNED.lock().unwrap().iter().any(|p| p.eq_ignore_ascii_case(path))
}

/// Files dropped on the open Start panel are added to it; the panel stays open and the new row pulses.
unsafe fn on_files(hw: HWND, hd: HDROP) {
    let n = DragQueryFileW(hd, u32::MAX, null_mut(), 0);
    let mut added = vec![];
    for i in 0..n {
        let len = DragQueryFileW(hd, i, null_mut(), 0) as usize;
        let mut b = vec![0u16; len + 1];
        DragQueryFileW(hd, i, b.as_mut_ptr(), b.len() as u32);
        let path = String::from_utf16_lossy(&b[..len]);
        if start_pin(&path) {
            added.push(std::path::Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().to_string());
        }
    }
    DragFinish(hd);
    note(&match added.len() {
        0 => t!("Уже в Пуске", "Already in Start", ja: "すでにスタートにあります", pt: "Já está no Iniciar", zh: "已在开始菜单中").to_string(),
        1 => format!("Added to Start: {}", added[0]),
        n => format!("Added {n} items to Start"),
    });
    KillTimer(hw, 6);
    InvalidateRect(hw, null(), 0);
    force_fg(hw); // active again, so a later click elsewhere closes it as usual
}

/// Adds the app to the Start panel unless it is already there (a drop on the Start button). true = it was added.
pub fn start_pin(path: &str) -> bool {
    if start_pinned(path) {
        return false;
    }
    start_toggle(path);
    JUST.set((path.to_string(), unsafe { now_ms() }));
    true
}

pub fn is_open(k: Kind) -> bool {
    FLY.get() == Some(k)
}

pub fn any_open() -> bool {
    FLY.get().is_some()
}

/// Short status line shown at the bottom of the open panel (Start: "Added to Start: ...").
pub fn note(s: &str) {
    NOTE.set(s.to_string());
}

/// Adds the app to the Start panel, or removes it when it is already there.
pub fn start_toggle(path: &str) {
    let mut p = PINNED.lock().unwrap();
    match p.iter().position(|x| x.eq_ignore_ascii_case(path)) {
        Some(i) => drop(p.remove(i)),
        None => p.push(path.to_string()),
    }
    let _ = std::fs::write(pin_file(), p.join("\n"));
}

static EXE_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The last loose-.exe answer, by query: retyping or backspacing over the same text does not walk the disks again.
static LOOSE: Mutex<Option<(String, Vec<String>)>> = Mutex::new(None);

/// Adds the loose .exe paths found on the disks to the app list; true when the list grew and the panel has to repaint.
fn add_loose(found: &[String]) -> bool {
    let mut apps = APPS.lock().unwrap();
    let mut added = false;
    for line in found.iter().filter(|l| l.to_lowercase().ends_with(".exe")).take(12) {
        let w = wide(line);
        if apps.iter().any(|a| a.target == w) {
            continue;
        }
        let name = std::path::Path::new(line).file_stem().unwrap_or_default().to_string_lossy().to_string();
        apps.push(App { name, target: w, group: NO_GROUP, stamp: 0 });
        added = true;
    }
    added
}

/// Programs that have no Start menu shortcut (a loose loliland.exe): asks rust-search for .exe files matching what is typed
/// and adds them to the app list, where the normal ranking picks them up. Debounced; the panel repaints when they arrive.
/// Only asked when the Start menu does not already fill the page: there the disk walk would cost a hundred milliseconds
/// of CPU per key for rows nobody can see.
fn find_loose_exes(hw: HWND) {
    let q = QUERY.with_borrow(|q| q.trim().to_string());
    let gen_ = EXE_GEN.fetch_add(1, Relaxed) + 1;
    let rs = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"rs-search\rs.exe");
    if q.chars().count() < 2 || !rs.is_file() {
        return;
    }
    // A full page already: the disk walk would only add rows nobody can see (the list shows ROWS entries), and it is
    // the one part of a keypress that costs real CPU.
    let n = filtered().len();
    if n >= ROWS {
        return;
    }
    // the same text as the last search: reuse its hits instead of asking the services again (the lock is not kept while
    // the hits are merged: the worker thread takes the list lock for that, and holding both ways round deadlocks)
    // An empty answer is not kept: a service that was busy once must not leave the query answering "nothing found" for
    // good, which is what happened when the same text was typed again.
    let cached = LOOSE.lock().unwrap().clone().filter(|(_, f)| !f.is_empty());
    if let Some((lq, found)) = cached {
        if lq == q && add_loose(&found) {
            unsafe { InvalidateRect(hw, null(), 0) };
        }
        return;
    }
    let hw = hw as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(320));
        if EXE_GEN.load(Relaxed) != gen_ {
            return; // typed on: a newer search is coming
        }
        // straight to the service's pipes, every drive asked at once (in turn they cost 5 x 20 ms of this process' CPU)
        let found = rustshell_common::search::ask_all_par(&q, 64);
        let added = add_loose(&found);
        if !found.is_empty() {
            *LOOSE.lock().unwrap() = Some((q, found));
        }
        if added {
            unsafe { InvalidateRect(hw as HWND, null(), 0) };
        }
    });
}

fn filtered() -> std::rc::Rc<Vec<Entry>> {
    let q = QUERY.with_borrow(|q| q.to_lowercase());
    let (gen_, ak, pk) = (FILT_GEN.load(Relaxed), APPS.lock().unwrap().len(), PINNED.lock().unwrap().len());
    if let Some((g, a, p, v)) = FILT.with_borrow(|f| f.clone()) {
        if g == gen_ && a == ak && p == pk {
            return v; // the paint asks again for the same list: no rescan, no per-app lower-casing
        }
    }
    let v = std::rc::Rc::new(filter_build(&q));
    // the key is read again after the build: a rescan that landed in the meantime must not let this list pass as current
    let key = (FILT_GEN.load(Relaxed), APPS.lock().unwrap().len(), PINNED.lock().unwrap().len());
    FILT.with_borrow_mut(|f| *f = Some((key.0, key.1, key.2, v.clone())));
    v
}

/// A shortcut whose only job is to remove something ("卸载", "Uninstall 360压缩") is no installation to put on top.
fn uninstall_like(name: &str) -> bool {
    name.contains("卸载") || name.to_lowercase().contains("uninstall")
}

fn filter_build(q: &str) -> Vec<Entry> {
    let mut apps = APPS.lock().unwrap();
    if q.is_empty() {
        let pinned = PINNED.lock().unwrap();
        // nothing pinned yet: every app, A to Z, like Windows' "All apps" (an empty Start read as "no apps found", #72)
        if pinned.is_empty() {
            // folder rows and single apps share one alphabetical order, the way "all apps" reads; the apps of an opened
            // folder follow right under it, in the same order they have in the list
            let groups = GROUPS.lock().unwrap();
            let mut v: Vec<(String, Entry)> = Vec::with_capacity(apps.len());
            for (gi, g) in groups.iter().enumerate() {
                v.push((sort_key(&g.name), Entry::Grp(gi)));
            }
            for (ai, a) in apps.iter().enumerate() {
                if a.group == NO_GROUP {
                    v.push((sort_key(&a.name), Entry::App(ai)));
                }
            }
            v.sort_by(|a, b| a.0.cmp(&b.0));
            // The newest three installs stand on top, then a rule, then the rest A to Z — the way the eye wants it: what is
            // new first, everything else in one order. A shortcut's creation time is the closest thing to an install date the
            // tree carries (apps with none, the Store's, do not claim a place on top).
            let mut newest: Vec<(u64, usize)> = apps
                .iter()
                .enumerate()
                .filter(|(_, a)| a.stamp > 0 && !uninstall_like(&a.name))
                .map(|(i, a)| (a.stamp, i))
                .collect();
            newest.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            newest.truncate(NEWEST_ROWS);
            let top: Vec<usize> = newest.into_iter().map(|(_, i)| i).collect();
            let opened = OPENED.with_borrow(|o| o.clone());
            let mut out = Vec::with_capacity(v.len() + NEWEST_ROWS + 1);
            out.extend(top.iter().map(|&ai| Entry::App(ai)));
            if !top.is_empty() {
                out.push(Entry::Sep);
            }
            for (_, e) in v {
                if let Entry::App(ai) = e {
                    if top.contains(&ai) {
                        continue; // already on top; one app, one row
                    }
                }
                out.push(e);
                if let Entry::Grp(gi) = e {
                    if opened.contains(&gi) {
                        out.extend(groups[gi].apps.iter().map(|&ai| Entry::Sub(ai)));
                    }
                }
            }
            return out;
        }
        // nothing typed: only what the user pinned (an app that is not a Start menu shortcut joins the list on demand)
        return pinned
            .iter()
            .map(|p| {
                let w = wide(p);
                Entry::App(apps.iter().position(|a| a.target == w).unwrap_or_else(|| {
                    let stem = std::path::Path::new(p).file_stem().unwrap_or_default().to_string_lossy().to_string();
                    let name: String = stem.chars().take(1).flat_map(char::to_uppercase).chain(stem.chars().skip(1)).collect();
                    apps.push(App { name, target: w, group: NO_GROUP, stamp: 0 });
                    apps.len() - 1
                }))
            })
            .collect();
    }
    // A search reads flat: what is typed is a name, and a name found should be one press away, not behind a folder row.
    // typed in the wrong layout: those matches come after the direct ones
    let fq = flip_layout(q);
    let mut v: Vec<(u8, u32, usize)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let n = a.name.to_lowercase();
            let s = score(&n, q).or_else(|| score(&n, &fq).map(|s| s + 4))?;
            Some((s, u32::MAX - uses(&n), i))
        })
        .collect();
    v.sort_unstable(); // best match, then most launched, then alphabetical (the list is sorted by name)
    v.into_iter().map(|x| Entry::App(x.2)).collect()
}

/// The built-in panel through the video driver (`\\.\LCD`, what Windows' own slider talks to): needs no admin rights and no
/// PowerShell. IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS 0x230498 answers (policy, AC %, DC %); IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS
/// 0x23049C takes the same three bytes (policy 3: both). No panel (a desktop PC) = the open fails.
fn lcd_io(code: u32, input: Option<[u8; 3]>) -> Option<[u8; 3]> {
    use windows_sys::Win32::{
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::IO::DeviceIoControl,
    };
    unsafe {
        let h = CreateFileW(wide(r"\\.\LCD").as_ptr(), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let (mut out, mut n) = ([0u8; 3], 0u32);
        let ok = match input {
            Some(i) => DeviceIoControl(h, code, i.as_ptr().cast(), 3, null_mut(), 0, &mut n, null_mut()),
            None => DeviceIoControl(h, code, null(), 0, out.as_mut_ptr().cast(), 3, &mut n, null_mut()),
        } != 0;
        CloseHandle(h);
        ok.then_some(out)
    }
}

fn read_brightness() {
    std::thread::spawn(|| {
        let ac = unsafe {
            let mut s: windows_sys::Win32::System::Power::SYSTEM_POWER_STATUS = zeroed();
            windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 1
        };
        let v = lcd_io(0x23_0498, None).map(|b| if ac { b[1] } else { b[2] } as i32).filter(|v| *v <= 100).or_else(|| {
            // no answer from the driver: WMI (some panels only show up there)
            crate::wmi::int(r"root\WMI", "SELECT CurrentBrightness FROM WmiMonitorBrightness", "CurrentBrightness")
        });
        BRIGHT.store(v.unwrap_or(-1), Relaxed);
    });
}

fn set_brightness(v: i32) {
    std::thread::spawn(move || {
        let b = v.clamp(0, 100) as u8;
        if lcd_io(0x23_049C, Some([3, b, b])).is_none() {
            crate::wmi::set_brightness(b);
        }
    });
}

/// Runs `f` for every Wi-Fi adapter with one open WLAN handle.
unsafe fn for_each_wlan(mut f: impl FnMut(HANDLE, &windows_sys::core::GUID)) {
    let (mut h, mut ver) = (null_mut(), 0u32);
    if WlanOpenHandle(2, null(), &mut ver, &mut h) != 0 {
        return;
    }
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
    if WlanEnumInterfaces(h, null(), &mut list) == 0 {
        let l = &*list;
        for i in 0..l.dwNumberOfItems as usize {
            f(h, &(*l.InterfaceInfo.as_ptr().add(i)).InterfaceGuid);
        }
        WlanFreeMemory(list as *const _);
    }
    WlanCloseHandle(h, null());
}

/// Runs `f` with an open WLAN handle for the adapter `g`.
unsafe fn with_iface<T>(g: &windows_sys::core::GUID, f: impl FnOnce(HANDLE, &windows_sys::core::GUID) -> T) -> Option<T> {
    let (mut h, mut ver) = (null_mut(), 0u32);
    if WlanOpenHandle(2, null(), &mut ver, &mut h) != 0 {
        return None;
    }
    let r = f(h, g);
    WlanCloseHandle(h, null());
    Some(r)
}

/// The visible networks and the current connection of one adapter.
unsafe fn read_one(h: HANDLE, g: &windows_sys::core::GUID) -> (Vec<Net>, Option<Conn>) {
    {
        let mut out: Vec<Net> = Vec::new();
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = null_mut();
        if WlanGetAvailableNetworkList(h, g, 0, null(), &mut list) == 0 {
            let l = &*list;
            for i in 0..l.dwNumberOfItems as usize {
                let n = &*l.Network.as_ptr().add(i);
                let ssid = String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..n.dot11Ssid.uSSIDLength as usize]).to_string();
                if ssid.is_empty() {
                    continue;
                }
                let pn = String::from_utf16_lossy(&n.strProfileName[..n.strProfileName.iter().position(|&c| c == 0).unwrap_or(0)]);
                let net = Net { ssid, q: n.wlanSignalQuality as i32, secure: n.bSecurityEnabled != 0, profile: (n.dwFlags & 2 != 0 && !pn.is_empty()).then_some(pn), connected: n.dwFlags & 1 != 0, auth: n.dot11DefaultAuthAlgorithm as i32, g: *g };
                match out.iter_mut().find(|o| o.ssid == net.ssid) {
                    Some(o) if o.q < net.q => *o = net,
                    Some(_) => {}
                    None => out.push(net),
                }
            }
            WlanFreeMemory(list as *const _);
        }
        out.sort_by_key(|n| (!n.connected, -n.q));
        let (mut size, mut data) = (0u32, null_mut());
        let conn = (WlanQueryInterface(h, g, wlan_intf_opcode_current_connection, null(), &mut size, &mut data, null_mut()) == 0).then(|| {
            let at = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
            let a = &at.wlanAssociationAttributes;
            let ssid = String::from_utf8_lossy(&a.dot11Ssid.ucSSID[..a.dot11Ssid.uSSIDLength as usize]).to_string();
            let c = Conn { ssid, auth: at.wlanSecurityAttributes.dot11AuthAlgorithm as i32, q: a.wlanSignalQuality as i32, rx: a.ulRxRate / 1000, tx: a.ulTxRate / 1000, phy: phy_name(a.dot11PhyType as i32) };
            WlanFreeMemory(data);
            c
        });
        // the network we are on can be missing from the scan list (hidden / not rescanned yet): show it anyway
        if let Some(c) = &conn {
            match out.iter().position(|n| n.ssid == c.ssid) {
                Some(i) => {
                    out[i].connected = true;
                    out.swap(0, i);
                }
                None => out.insert(0, Net { ssid: c.ssid.clone(), q: c.q, secure: c.auth != 1, profile: Some(c.ssid.clone()), connected: true, auth: c.auth, g: *g }),
            }
        }
        (out, conn)
    }
}

unsafe fn read_nets() {
    let mut nets: Vec<Net> = vec![];
    let mut conn: Option<Conn> = None;
    for_each_wlan(|h, g| {
        let (o, c) = read_one(h, g);
        for n in o {
            // one entry per network: the adapter that is connected to it, else the one with the better signal
            match nets.iter_mut().find(|x| x.ssid == n.ssid) {
                Some(x) if (n.connected && !x.connected) || (!x.connected && x.q < n.q) => *x = n,
                Some(_) => {}
                None => nets.push(n),
            }
        }
        if conn.is_none() {
            conn = c;
        }
    });
    nets.sort_by_key(|n| (!n.connected, -n.q));
    nets.truncate(7);
    NETS.set(nets);
    CONN.set(conn);
    // the joining animation ends when the network shows up as connected, or gives up after 25 s
    let on = NETS.with_borrow(|n| n.iter().find(|n| n.connected).map(|n| n.ssid.clone()));
    if let Some((ssid, t0)) = CONNECTING.with_borrow(|c| c.clone()) {
        if on.as_deref() == Some(ssid.as_str()) {
            CONNECTING.set(None);
            NOTE.set(String::new());
        } else if now_ms().saturating_sub(t0) > 25_000 {
            CONNECTING.set(None);
            NOTE.set(tf!("Не удалось подключиться к «{ssid}»", "Could not connect to “{ssid}”", ja: "「{ssid}」に接続できませんでした", pt: "Não foi possível conectar a “{ssid}”", zh: "无法连接到“{ssid}”"));
        }
    }
}

unsafe fn start_connecting(ssid: &str) {
    CONNECTING.set(Some((ssid.to_string(), now_ms())));
    NOTE.set(String::new());
}

/// Deletes the saved profile of `ssid` (Windows drops the connection if it is the current one).
unsafe fn forget(ssid: &str) {
    let Some(p) = NETS.with_borrow(|n| n.iter().find(|n| n.ssid == ssid).and_then(|n| n.profile.clone())) else { return };
    let w = wide(&p);
    let mut ok = false;
    for_each_wlan(|h, g| ok |= WlanDeleteProfile(h, g, w.as_ptr(), null()) == 0);
    NOTE.set(if ok { tf!("Сеть «{ssid}» забыта", "Forgot “{ssid}”", ja: "「{ssid}」を削除しました", pt: "“{ssid}” esquecida", zh: "已忘记“{ssid}”") } else { tf!("Не удалось забыть «{ssid}»", "Could not forget “{ssid}”", ja: "「{ssid}」を削除できませんでした", pt: "Não foi possível esquecer “{ssid}”", zh: "无法忘记“{ssid}”") });
    read_nets();
}

unsafe fn wifi_connect(profile: &str, g: &windows_sys::core::GUID) {
    let p = wide(profile);
    with_iface(g, |h, g| {
        let params = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: p.as_ptr(), pDot11Ssid: null_mut(), pDesiredBssidList: null_mut(), dot11BssType: dot11_BSS_type_any, dwFlags: 0 };
        WlanConnect(h, g, &params, null());
    });
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Saves a profile for a new network and connects. shortcut: only open and WPA/WPA2/WPA3 personal (password) networks; enterprise ones go to Windows settings.
unsafe fn wifi_join(n: &Net, pass: &str) {
    let (auth, key) = match n.auth {
        1 => ("open", String::new()),
        4 => ("WPAPSK", pass.into()),
        7 => ("WPA2PSK", pass.into()),
        _ => ("WPA3SAE", pass.into()),
    };
    let sec = if auth == "open" {
        "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string()
    } else {
        format!("<authEncryption><authentication>{auth}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", esc(&key))
    };
    let name = esc(&n.ssid);
    let xml = format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{sec}</security></MSM></WLANProfile>");
    let x = wide(&xml);
    let mut reason = 0u32;
    let ok = with_iface(&n.g, |h, g| WlanSetProfile(h, g, 0, x.as_ptr(), null(), 1, null_mut(), &mut reason) == 0).unwrap_or(false);
    if ok {
        wifi_connect(&n.ssid, &n.g);
        start_connecting(&n.ssid);
    } else {
        // the note carries the reason code: a rejected profile and a wrong passphrase read the same otherwise
        let msg = t!("Не удалось сохранить сеть (неверный формат пароля?)", "Could not save the network (wrong password format?)", ja: "ネットワークを保存できませんでした (パスワードの形式が違いませんか?)", pt: "Não foi possível salvar a rede (formato de senha errado?)", zh: "无法保存网络（密码格式有误？）");
        NOTE.set(format!("{msg} (0x{reason:08X})"));
    }
}

// ---------- geometry ----------

const CAL_H: i32 = 364; // the month: six rows of CAL_ROW, the last leaving the margin the notes' rule sits in
const CAL_ROW: i32 = 44; // a day's cell is 40 high; the fourth pixel is the gap between rows
const NOTES_H: i32 = 40 + 56 * crate::notif::ROWS as i32 + 8; // the notifications below it (#126)

/// The dismiss button of notification row `i`.
fn note_x(w: i32, i: i32) -> RECT {
    r(w - 48, CAL_H + 48 + 56 * i, w - 20, CAL_H + 76 + 56 * i)
}

/// The rect a day's number is drawn in: the top of its cell, with the room under it left to the lunar line. The cell
/// arrives already scaled (r() made it), so only the offsets may go through sc(): passing the cell itself through r()
/// again scaled it twice, which is invisible at 100 % and threw the whole month off the panel at 125 % and 150 %.
fn day_num(cell: RECT, zh: bool) -> RECT {
    if zh {
        RECT { top: cell.top + sc(3), bottom: cell.top + sc(22), ..cell }
    } else {
        cell
    }
}

/// The lunar line under a day's number: the bottom of the same cell, two pixels wider on each side so a festival's name
/// is not cut.
fn day_lunar(cell: RECT) -> RECT {
    RECT { left: cell.left - sc(2), top: cell.top + sc(20), right: cell.right + sc(2), bottom: cell.top + sc(39) }
}

fn size(k: Kind) -> (i32, i32) {
    match k {
        Kind::Quick => (360, 252 + 84 + MEDIA_H + 44 * sliders()),
        Kind::Cal => (330, CAL_H + NOTES_H),
        Kind::Wifi => (360, wifi_rows().2),
        Kind::Start => (760, 640),
        Kind::Menu => (MENU_W.get(), menu_rows().1),
    }
}

/// Wi-Fi panel rows in logical px: (top, bottom) per network (the connected one is a taller card),
/// y of the "Other networks" label, and the panel height.
fn wifi_rows() -> (Vec<(i32, i32)>, Option<i32>, i32) {
    NETS.with_borrow(|n| {
        let (mut y, mut rows, mut label) = (64, vec![], None);
        for net in n.iter() {
            if net.connected {
                rows.push((y, y + 60));
                y += 74;
            } else {
                if label.is_none() {
                    label = Some(y);
                    y += 26;
                }
                rows.push((y, y + 46));
                y += 46;
            }
        }
        (rows, label, y + if n.is_empty() { 70 } else { 10 } + 44)
    })
}

/// Quick settings: how many slider rows (volume, plus brightness on a laptop).
const TILES: u8 = 9; // a 3x3 grid

// the tiles can be dragged into another order (#166)
thread_local! {
    static ORDER: Cell<Option<[u8; TILES as usize]>> = const { Cell::new(None) }; // tile ids by place, read on first use
    // the tile the button went down on, where it went down and where the pointer is now (client px)
    static TILE_GRAB: Cell<Option<(u8, (i32, i32), (i32, i32))>> = const { Cell::new(None) };
    static TILE_POS: Cell<[(f32, f32); TILES as usize]> = const { Cell::new([(0.0, 0.0); TILES as usize]) }; // where each is drawn, unscaled
    static TILE_T: Cell<u64> = const { Cell::new(0) }; // when they were last drawn
}

fn order_file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"RustShell\tiles.txt")
}

/// The saved order; unknown and repeated ids are skipped and tiles it does not name follow in their usual order.
fn parse_order(s: &str) -> [u8; TILES as usize] {
    let mut v: Vec<u8> = vec![];
    for id in s.split_whitespace().filter_map(|w| w.parse().ok()).chain(0..TILES) {
        if id < TILES && !v.contains(&id) {
            v.push(id);
        }
    }
    std::array::from_fn(|i| v[i])
}

/// The dragged tile takes the target's place; the ones in between move up.
fn moved(mut o: [u8; TILES as usize], tile: u8, onto: u8) -> [u8; TILES as usize] {
    let at = |id: u8| o.iter().position(|&x| x == id);
    if let (Some(a), Some(b)) = (at(tile), at(onto)) {
        if a < b { o[a..=b].rotate_left(1) } else { o[b..=a].rotate_right(1) }
    }
    o
}

fn order() -> [u8; TILES as usize] {
    ORDER.get().unwrap_or_else(|| {
        let o = parse_order(&std::fs::read_to_string(order_file()).unwrap_or_default());
        ORDER.set(Some(o));
        o
    })
}

fn set_order(o: [u8; TILES as usize]) {
    ORDER.set(Some(o));
    let f = order_file();
    let _ = f.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(f, o.map(|i| i.to_string()).join(" "));
}

/// Top left of grid place `p`, in unscaled pixels.
fn slot(p: usize) -> (i32, i32) {
    (16 + 112 * (p % 3) as i32, 16 + 84 * (p / 3) as i32)
}

/// Top left of a tile, in unscaled pixels.
fn tile_at(id: u8) -> (i32, i32) {
    slot(order().iter().position(|&x| x == id).unwrap_or(0))
}

/// The tile whose place is under client point `x, y`.
fn tile_under(x: i32, y: i32) -> Option<u8> {
    (0..TILES).find(|&i| {
        let (l, t) = tile_at(i);
        let rc = r(l, t, l + 104, t + 76);
        x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
    })
}

/// The pointer went far enough from where the button went down for a drag, not a click.
fn dragging(g: (u8, (i32, i32), (i32, i32))) -> bool {
    let (_, (dx, dy), (x, y)) = g;
    (x - dx).abs().max((y - dy).abs()) > sc(4)
}

/// One step of a glide toward `to`: frame-rate independent, about 90% of the way in 160 ms.
fn glide(from: f32, to: f32, dt: f32) -> f32 {
    if dt > 100.0 { to } else { to + (from - to) * (-dt / 70.0).exp() }
}

/// Where each tile is drawn this frame, unscaled: the dragged one under the pointer, the others gliding to the places
/// they would take if it were dropped now; after the drop it glides into its new place.
unsafe fn tiles_drawn() -> [(i32, i32); TILES as usize] {
    let now = now_ms();
    let dt = now.saturating_sub(TILE_T.replace(now)) as f32; // a long gap (the panel just opened) snaps them in place
    let grab = TILE_GRAB.get().filter(|&g| dragging(g));
    let o = match grab {
        Some((t, _, (x, y))) => tile_under(x, y).map_or(order(), |u| moved(order(), t, u)),
        None => order(),
    };
    let mut pos = TILE_POS.get();
    for (id, p) in pos.iter_mut().enumerate() {
        let to = match grab {
            Some((t, (dx, dy), (x, y))) if t as usize == id => {
                let (l, tp) = tile_at(t);
                let s = sc(100) as f32 / 100.0;
                (l as f32 + (x - dx) as f32 / s, tp as f32 + (y - dy) as f32 / s)
            }
            _ => {
                let (l, tp) = slot(o.iter().position(|&x| x as usize == id).unwrap_or(0));
                (l as f32, tp as f32)
            }
        };
        if grab.is_some_and(|g| g.0 as usize == id) {
            *p = to;
        } else {
            *p = (glide(p.0, to.0, dt), glide(p.1, to.1, dt));
            if (p.0 - to.0).abs() > 0.3 || (p.1 - to.1).abs() > 0.3 {
                BUSY.set(true);
            } else {
                *p = to;
            }
        }
    }
    TILE_POS.set(pos);
    pos.map(|(x, y)| (x.round() as i32, y.round() as i32))
}
const SL_TOP: i32 = 16 + 84 * 3 + 4; // the sliders' first row, under the tiles
const MEDIA_H: i32 = 68; // the player card (and its gap) under the sliders

/// The player card: under the sliders, above the footer.
fn media_card(w: i32) -> RECT {
    let t = SL_TOP + 44 * sliders() + 12;
    r(16, t, w - 16, t + MEDIA_H - 8)
}

fn sliders() -> i32 {
    if BRIGHT.load(Relaxed) >= 0 { 2 } else { 1 }
}

const CTX_W: i32 = 196; // right-click menu width, logical px
const CTX_ROW: i32 = 34;

/// The right-click menu's items for a network: (label, what it does: 0 connect, 1 disconnect, 2 forget, 3 known networks).
fn ctx_items(ssid: &str) -> Vec<(&'static str, u8)> {
    NETS.with_borrow(|n| {
        let Some(n) = n.iter().find(|n| n.ssid == ssid) else { return vec![] };
        let mut v = vec![if n.connected { (t!("Отключиться", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接"), 1) } else { (t!("Подключиться", "Connect", ja: "接続", pt: "Conectar", zh: "连接"), 0) }];
        if n.profile.is_some() {
            v.push((t!("Забыть сеть", "Forget network", ja: "ネットワークを削除", pt: "Esquecer rede", zh: "忘记网络"), 2));
        }
        v.push((t!("Известные сети…", "Known networks…", ja: "既知のネットワーク…", pt: "Redes conhecidas…", zh: "已知网络…"), 3));
        v
    })
}

fn ctx_rects() -> Vec<(RECT, Act)> {
    CTX.with_borrow(|c| match c {
        Some((ssid, x, y, _)) => (0..ctx_items(ssid).len() as i32).map(|j| (RECT { left: x + sc(6), top: y + sc(6 + CTX_ROW * j), right: x + sc(CTX_W - 6), bottom: y + sc(6 + CTX_ROW * (j + 1)) }, Act::Ctx(j as u8))).collect(),
        None => vec![],
    })
}

fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
    RECT { left: sc(l), top: sc(t), right: sc(rr), bottom: sc(b) }
}

/// The tile's corner button: Wi-Fi's network list, the settings pages of Bluetooth and the hotspot.
fn more(tile: u8) -> Option<Act> {
    match tile {
        0 => Some(Act::WifiMore),
        1 => Some(Act::Settings("ms-settings:bluetooth")),
        6 => Some(Act::Settings("ms-settings:network-mobilehotspot")),
        _ => None,
    }
}

fn rects(k: Kind) -> Vec<(RECT, Act)> {
    let (w, h) = size(k);
    match k {
        Kind::Quick => {
            // a 3x3 grid of tiles; Wi-Fi, Bluetooth and the hotspot have a round "more" button in the corner (found first: act_at searches backwards)
            let mut v = vec![];
            for i in 0..TILES {
                let (tl, tt) = tile_at(i);
                v.push((r(tl, tt, tl + 104, tt + 76), Act::Tile(i)));
                if let Some(a) = more(i) {
                    v.push((r(tl + 66, tt + 8, tl + 96, tt + 38), a));
                }
            }
            let mc = media_card(w);
            for j in 0..3u8 {
                let x = mc.right - sc(16 + 40 * (3 - j as i32));
                v.push((RECT { left: x, top: mc.top + sc(10), right: x + sc(36), bottom: mc.bottom - sc(10) }, Act::Media(j)));
            }
            let mut y = SL_TOP;
            if BRIGHT.load(Relaxed) >= 0 {
                v.push((r(64, y, w - 24, y + 40), Act::BrightSlide));
                y += 44;
            }
            v.push((r(24, y, 60, y + 40), Act::Mute));
            v.push((r(64, y, w - 24, y + 40), Act::VolSlide));
            v.push((r(w - 54, h - 50, w - 14, h - 10), Act::Settings("ms-settings:")));
            v
        }
        Kind::Cal => {
            let mut v = vec![(r(w - 84, 10, w - 52, 42), Act::CalPrev), (r(w - 48, 10, w - 16, 42), Act::CalNext), (r(16, 10, w - 100, 42), Act::CalToday)];
            if let Some(list) = crate::notif::LIST.lock().unwrap().as_ref().filter(|l| !l.is_empty()) {
                v.push((r(w - 110, CAL_H + 6, w - 16, CAL_H + 34), Act::NoteClear));
                v.extend(list.iter().take(crate::notif::ROWS).enumerate().map(|(i, n)| (note_x(w, i as i32), Act::Note(n.id))));
            }
            v
        }
        Kind::Wifi => {
            let rows = wifi_rows().0;
            let mut v: Vec<_> = rows.iter().enumerate().map(|(i, &(t, b))| (r(12, t, w - 12, b), Act::Net(i))).collect();
            if let Some(i) = NETS.with_borrow(|n| n.iter().position(|n| n.connected)) {
                let (t, b) = rows[i];
                v.push((r(w - 12 - 108, t + 14, w - 24, b - 14), Act::NetOff));
            }
            v.push((r(w - 58, 18, w - 16, 42), Act::WifiSwitch));
            v.push((r(12, h - 44, w - 12, h - 8), Act::Settings("ms-settings:network-wifi")));
            v.extend(ctx_rects()); // last: on top of the rows
            v
        }
        Kind::Menu => {
            let heads: Vec<bool> = MITEMS.with_borrow(|m| m.iter().map(|it| it.head).collect());
            menu_rows().0.into_iter().enumerate().filter(|(i, _)| !heads[*i]).map(|(i, (t, b))| (r(6, t, w - 6, b), Act::Menu(i as u8))).collect()
        }
        Kind::Start => {
            let f = filtered();
            let s = SCROLL.get();
            let mut v: Vec<_> = (0..ROWS)
                .filter(|i| s + i < f.len() && f[s + i] != Entry::Sep)
                .map(|i| {
                    let rc = r(12, LIST_Y + ROW_H * i as i32, LIST_R, LIST_Y + ROW_H * (i as i32 + 1));
                    let act = match f[s + i] {
                        Entry::Grp(_) => Act::Grp(s + i),
                        _ => Act::App(s + i),
                    };
                    (rc, act)
                })
                .collect();
            v.push((r(RECENT_X, STORE_Y, w - 16, STORE_Y + STORE_H), Act::Store)); // heads the right column
            if let (Some(_), (t, b)) = (sb_thumb(), sb_track()) {
                // the track is a little wider than the thumb it shows, so a press anywhere in the gutter lands on it
                v.push((RECT { left: sc(SB_X - 3), top: t, right: sc(SB_X + SB_W + 3), bottom: b }, Act::Scroll));
            }
            v.extend((0..4u8).map(|i| (r(w - 16 - 4 * 44 + 44 * i as i32, h - 52, w - 16 - 4 * 44 + 44 * (i as i32 + 1) - 4, h - 12), Act::Power(i))));
            v.push((r(w - 58, 24, w - 26, 52), Act::Keyboard)); // inside the search field, at its right end
            v.extend(recent_rects(w, h).into_iter().map(|(rc, i)| (rc, Act::Recent(i))));
            v
        }
    }
}

fn act_at(k: Kind, x: i32, y: i32) -> Option<(RECT, Act)> {
    rects(k).into_iter().rev().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

// ---------- open / close ----------

pub fn init(hi: HINSTANCE) {
    pinned_load();
    recent_load();
    unsafe {
        let class = wide("topbar_fly");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() };
        RegisterClassW(&wc);
    }
}

/// One row of a menu flyout: a label (with a window's icon when it stands for a window), a dim keyboard hint on the right,
/// a dot when it is the current choice, red when it destroys something, a separator line above it when `sep`.
pub struct MItem {
    pub icon: HICON,
    pub label: String,
    pub hint: std::borrow::Cow<'static, str>,
    pub on: bool,
    pub danger: bool,
    pub sep: bool,
    pub head: bool,  // a section caption: small dim text, not clickable
    pub beta: bool,  // a red BETA at the right end
    pub swatch: u32, // a colour dot before the label (COLORREF), u32::MAX = none
}

impl MItem {
    pub fn head(label: impl Into<String>) -> Self {
        MItem { head: true, ..MItem::new(label) }
    }
    // the two marks the removed Style menu used; kept because a menu row may want them again (a BETA badge, a colour dot)
    #[allow(dead_code)]
    pub fn beta(mut self, on: bool) -> Self {
        self.beta = on;
        self
    }
    #[allow(dead_code)]
    pub fn swatch(mut self, c: u32) -> Self {
        self.swatch = c;
        self
    }
    pub fn new(label: impl Into<String>) -> Self {
        MItem { icon: null_mut(), label: label.into(), hint: "".into(), on: false, danger: false, sep: false, head: false, beta: false, swatch: u32::MAX }
    }
    pub fn hint(mut self, h: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        self.hint = h.into();
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn sep(mut self) -> Self {
        self.sep = true;
        self
    }
}

type Pick = Box<dyn FnOnce(usize)>;
thread_local! {
    static MITEMS: RefCell<Vec<MItem>> = const { RefCell::new(Vec::new()) };
    static MHEAD: RefCell<Option<(HICON, &'static str, String, String)>> = const { RefCell::new(None) }; // icon (or a glyph when null), title, subtitle
    static MPICK: RefCell<Option<Pick>> = const { RefCell::new(None) };
}
const MW: i32 = 272; // the widest a menu gets, and the fixed width of one that carries a header
/// The width the open menu stands at, in logical px (`MW` when it carries a header). A menu that answers a dock cell or a
/// right click holds two or three short rows, and the fixed width left most of its card empty.
thread_local! { static MENU_W: Cell<i32> = const { Cell::new(MW) }; }
// A menu that answers a Windows app's own menu wears that app's letters, so its rows are the height a Windows menu gives
// them (12 px letters in a 25 px row at 100 %), not the roomier rows of this shell's own panels. The size of those letters
// follows the system's menu font unless the settings pin one (Style::menu_pt).
const MROW_PAD: i32 = 13; // the air a row adds around its letters, as a Windows menu does

/// The pixel height of the letters a menu is drawn with: the system's own menu font, or the size the settings ask for.
pub(crate) fn menu_px() -> i32 {
    let pt = rustshell_common::style::menu_pt();
    if pt > 0 {
        return (pt * 4 / 3).clamp(9, 30);
    }
    unsafe {
        let mut ncm: NONCLIENTMETRICSW = zeroed();
        ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        if SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, ncm.cbSize, &mut ncm as *mut _ as *mut _, 0) != 0 && ncm.lfMenuFont.lfHeight != 0 {
            return (-ncm.lfMenuFont.lfHeight).clamp(9, 30);
        }
    }
    12
}

/// The height of one row of a menu, in logical px: the letters plus the air a Windows menu leaves them.
fn mrow() -> i32 {
    (menu_px() + MROW_PAD).max(20)
}
const MSEP: i32 = 7; // the air a separator line takes above the row it stands on
const MHEAD_H: i32 = 58;
thread_local! { static MENU_BOTTOM: Cell<i32> = const { Cell::new(0) }; } // 0: hang from the bar, else above this screen y (the dock)
// A menu opened on another monitor's bar (#124): that bar's screen rect and whether it stands at its monitor's top. The
// main bar's own edges are on the primary monitor, so they cannot place a menu for a bar somewhere else on the desktop.
thread_local! { static MENU_FRAME: Cell<Option<(i32, i32, i32, i32, bool)>> = const { Cell::new(None) }; }

/// Menu flyout above the bar, centered on screen x `cx`. `pick` gets the index of the chosen item (not called on cancel).
/// A right click while a menu is open replaces it.
pub fn menu(cx: i32, head: Option<(HICON, &'static str, String, String)>, items: Vec<MItem>, pick: impl FnOnce(usize) + 'static) {
    if is_open(Kind::Menu) {
        close_now();
    }
    MENU_BOTTOM.set(0);
    MENU_FRAME.set(None);
    MITEMS.set(items);
    MHEAD.set(head);
    MPICK.set(Some(Box::new(pick)));
    // after the rows are in place: the width is measured from them
    let w = fit_w(MHEAD.with_borrow(|h| h.is_some()));
    MENU_W.set(w);
    MENU_X.set(if vert() { cx } else { cx - sc(w) / 2 }); // along a side bar it holds the anchor y
    toggle(Kind::Menu);
}

/// The same flyout, centered on screen x `cx` and standing on `bottom`: the context menu of a dock icon, which has to open
/// above the dock instead of under the menu bar.
pub fn menu_over(cx: i32, bottom: i32, head: Option<(HICON, &'static str, String, String)>, items: Vec<MItem>, pick: impl FnOnce(usize) + 'static) {
    if is_open(Kind::Menu) {
        close_now();
    }
    MENU_BOTTOM.set(bottom);
    MENU_FRAME.set(None);
    MITEMS.set(items);
    MHEAD.set(head);
    MPICK.set(Some(Box::new(pick)));
    // after the rows are in place: the width is measured from them
    let w = fit_w(MHEAD.with_borrow(|h| h.is_some()));
    MENU_W.set(w);
    MENU_X.set(if vert() { cx } else { cx - sc(w) / 2 });
    toggle(Kind::Menu);
}

/// The same flyout over a bar on another monitor: centered on screen x `cx` and hung from that bar, `frame` being its screen
/// rect and whether it stands at the monitor's top (then the menu opens under it, otherwise above it). The panel stays
/// inside that monitor's screen.
pub fn menu_on(cx: i32, frame: (i32, i32, i32, i32, bool), head: Option<(HICON, &'static str, String, String)>, items: Vec<MItem>, pick: impl FnOnce(usize) + 'static) {
    if is_open(Kind::Menu) {
        close_now();
    }
    MENU_BOTTOM.set(0);
    MENU_FRAME.set(Some(frame));
    MITEMS.set(items);
    MHEAD.set(head);
    MPICK.set(Some(Box::new(pick)));
    MENU_W.set(fit_w(MHEAD.with_borrow(|h| h.is_some())));
    MENU_X.set(cx);
    toggle(Kind::Menu);
}

/// The same flyout, but with its left edge at screen x `x` instead of centered on a point: the dropdown of a menu-bar title,
/// which hangs under the title it belongs to.
pub fn menu_at(x: i32, head: Option<(HICON, &'static str, String, String)>, items: Vec<MItem>, pick: impl FnOnce(usize) + 'static) {
    if is_open(Kind::Menu) {
        close_now();
    }
    MENU_BOTTOM.set(0);
    MENU_FRAME.set(None);
    MITEMS.set(items);
    MHEAD.set(head);
    MPICK.set(Some(Box::new(pick)));
    MENU_W.set(fit_w(MHEAD.with_borrow(|h| h.is_some())));
    MENU_X.set(x); // the left edge along a horizontal bar, the anchor y along a side bar
    toggle(Kind::Menu);
}

thread_local! { static MFONT: Cell<(HFONT, u64)> = const { Cell::new((null_mut(), 0)) }; }

/// The letters a Windows menu is drawn with: the non-client metrics' own menu font, so a menu that answers an app's menu
/// reads exactly like that app's menu - same face, same size, same weight - instead of the bar's roomier UI face. The size is
/// the one the settings ask for when they pin one (Style::menu_pt), the system's own otherwise.
unsafe fn menu_font() -> HFONT {
    let pt = rustshell_common::style::menu_pt();
    let key = key_of((SCALE.get().to_bits(), pt));
    let (held, k) = MFONT.get();
    if k == key && !held.is_null() {
        return held;
    }
    if !held.is_null() {
        DeleteObject(held);
    }
    let mut ncm: NONCLIENTMETRICSW = zeroed();
    ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let mut f = null_mut();
    if SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, ncm.cbSize, &mut ncm as *mut _ as *mut _, 0) != 0 {
        let mut lf = ncm.lfMenuFont;
        if pt > 0 {
            lf.lfHeight = -sc(menu_px()); // that app's face and weight, at the size the settings ask for
        }
        f = CreateFontIndirectW(&lf);
    }
    if f.is_null() {
        f = CreateFontW(-sc(menu_px()), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    }
    MFONT.set((f, key));
    f
}

/// The width the menu being opened needs for its rows, in logical px: the widest row's label and accelerator plus the air that
/// row keeps around them, so a menu of one short row no longer stands in a slab of empty card. A menu with a header (an app's
/// own menu, whose header carries its name and what is open) keeps the fixed width, and no menu grows past it.
fn fit_w(head: bool) -> i32 {
    if head {
        return MW;
    }
    let need = unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let f = menu_font();
        let mut widest = 0; // the letters of the widest row, accelerator included
        MITEMS.with_borrow(|m| {
            for it in m {
                if it.label.is_empty() {
                    continue; // a line that carries nothing but a rule
                }
                let mut r = text_size(dc, f, &it.label).0;
                if !it.hint.is_empty() {
                    r += text_size(dc, f, &it.hint).0 + sc(28); // the accelerator, and the air before it
                }
                if !it.icon.is_null() {
                    r += sc(26);
                }
                if it.swatch != u32::MAX {
                    r += sc(28);
                }
                if it.on {
                    r += sc(18); // the dot of the current choice
                }
                widest = widest.max(r);
            }
        });
        DeleteDC(dc);
        // the air a row keeps on both sides, back to logical px, and the slack a row wants where GDI's measure and its
        // drawing part company by a pixel or two (a mixed Latin-CJK label did, and came out with an ellipsis)
        ((widest + sc(40)) as f32 / SCALE.get()).ceil() as i32 + 6
    };
    need.clamp(150, 360)
}

/// (top, bottom) of each menu item in logical px, and the panel height.
fn menu_rows() -> (Vec<(i32, i32)>, i32) {
    let mut y = if MHEAD.with_borrow(|h| h.is_some()) { MHEAD_H + 9 } else { 6 };
    let rows = MITEMS.with_borrow(|m| {
        m.iter()
            .map(|it| {
                // A line that stands on its own - a Windows menu's separator, which carries no label - takes 15 px in total
                // whatever the rows above and below are. A row that merely asks for a line above it (`sep`) is an ordinary
                // row with air above it: giving it the height of a separator left its letters cut to a sliver of a pixel at
                // the bottom of every menu (Close Window, Close the Bar, About This PC).
                let line = it.sep && it.label.is_empty();
                if it.sep {
                    y += MSEP;
                }
                let h = if line { 1 } else if it.head { 28 } else { mrow() };
                y += h;
                let top = y - h;
                if line {
                    y += MSEP;
                }
                (top, top + h)
            })
            .collect()
    });
    (rows, y + 6)
}

/// Right-click menu of an empty spot of the bar.
pub fn context_menu(x: i32) {
    context_menu_in(None, x);
}

/// The same menu, opened on a bar on another monitor: `x` is measured along that bar, `frame` is its screen rect and
/// whether it stands at the monitor's top.
pub fn context_menu_on(x: i32, frame: (i32, i32, i32, i32, bool)) {
    context_menu_in(Some(frame), x);
}

fn context_menu_in(frame: Option<(i32, i32, i32, i32, bool)>, x: i32) {
    let pu = crate::purge_installed();
    let mut items = vec![
        MItem::new(t!("Параметры Windows", "Windows Settings", ja: "Windows の設定", pt: "Configurações do Windows", zh: "Windows 设置")).hint("Win+I"),
        MItem::new(t!("Диспетчер задач", "Task Manager", ja: "タスク マネージャー", pt: "Gerenciador de Tarefas", zh: "任务管理器")).hint("Ctrl+Shift+Esc").sep(),
        MItem::new(t!("Чистильщик диска", "Disk Cleaner", ja: "ディスク クリーナー", pt: "Limpador de Disco", zh: "磁盘清理")),
        MItem::new(t!("Закрыть панель", "Close the bar", ja: "バーを閉じる", pt: "Fechar a barra", zh: "关闭任务栏")).danger().sep(),
    ];
    if pu {
        items.insert(3, MItem::new(t!("Удалить мусор Windows (необратимо)", "Remove Windows junk (irreversible)", ja: "Windows の不要なものを削除 (元に戻せません)", pt: "Remover lixo do Windows (irreversível)", zh: "删除 Windows 垃圾文件（不可恢复）")).danger());
    }
    let pick = move |i: usize| unsafe {
        let i = if pu && i == 3 { 99 } else { i };
        match i {
            0 => open(&wide("ms-settings:")),
            // our own task manager (rtaskmgr-win32) when it is installed, the system one only when it is not
            1 => crate::open_taskmgr(),
            2 => open_cleaner(),
            99 => crate::open_purge(),
            _ => _ = PostMessageW(FindWindowW(wide("topbar").as_ptr(), null()), WM_CLOSE, 0, 0), // quits the bar, brings the Windows taskbar back
        }
    };
    if let Some(f) = frame {
        menu_on(f.0 + x, f, None, items, pick);
    } else {
        // `x` is a client x of the bar, and the bar's window is the pill, not the screen: the menu is placed in screen
        // coordinates like every other flyout, so the pill's own left edge has to be added (along a side bar the bar's
        // window does run the height of the screen, and the anchor is a screen y already)
        let left = if vert() { 0 } else { unsafe { crate::bar_x_w().0 } };
        menu(left + x, None, items, pick);
    }
}

/// Starts the fade-out of the open flyout (it stays as a ghost window until the fade ends).
pub fn close() {
    let h = FH.replace(null_mut());
    FLY.set(None);
    if h.is_null() {
        return;
    }
    unsafe {
        kill_ghost();
        GHOST.set((h, now_ms(), FIN.get()));
        KillTimer(h, 1);
        KillTimer(h, 2);
        KillTimer(h, 12); // the search caret stops blinking with the panel
        SetTimer(h, 3, 15, None);
    }
}

/// Closes without the fade (another flyout replaces it, or a fullscreen app needs the screen).
pub fn close_now() {
    close();
    unsafe { kill_ghost() };
}

unsafe fn kill_ghost() {
    let (g, _, _) = GHOST.replace((null_mut(), 0, (0, 0)));
    if !g.is_null() {
        DestroyWindow(g);
    }
}

/// One frame of a flyout fade: opening rises up from the bar while fading in, closing fades out while sinking back down.
unsafe fn anim_step(hw: HWND) {
    let now = now_ms();
    let (g, gt0, gpos) = GHOST.get();
    if hw == g {
        let t = (now.saturating_sub(gt0) as f32 / 150.0).min(1.0);
        let q = t * t;
        SetLayeredWindowAttributes(hw, 0, ((1.0 - q) * 255.0) as u8, LWA_ALPHA);
        SetWindowPos(hw, null_mut(), gpos.0, gpos.1 + (q * sc(10) as f32) as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if t >= 1.0 {
            kill_ghost();
        }
    } else if hw == FH.get() {
        let t = (now.saturating_sub(T0.get()) as f32 / 220.0).min(1.0);
        let p = 1.0 - (1.0 - t).powi(3);
        SetLayeredWindowAttributes(hw, 0, (p * 255.0) as u8, LWA_ALPHA);
        let (x, y) = FIN.get();
        SetWindowPos(hw, null_mut(), x, y + ((1.0 - p) * sc(14) as f32) as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if t >= 1.0 {
            KillTimer(hw, 3);
        }
    } else {
        KillTimer(hw, 3);
    }
}

/// toggle() for a click on the panel's own bar button. The click can deactivate the panel first (closing it), and a
/// plain toggle then opened it again with its animation (#140): a panel of this kind closed that way just now stays closed.
pub fn toggle_click(k: Kind) {
    let (dk, t) = DEACT.replace((None, 0));
    if dk == Some(k) && unsafe { now_ms() }.saturating_sub(t) < 400 {
        return;
    }
    toggle(k);
}

/// Moves the just opened panel next to another monitor's bar (`bar`, screen coordinates).
pub(crate) fn move_to_bar(k: Kind, bar: RECT, top: bool) {
    if !is_open(k) {
        return;
    }
    let (w, h) = (sc(size(k).0), sc(size(k).1));
    // Start hangs off the Start button of this bar, the way it does on the primary one: centring it on the bar put it in the
    // middle of the screen while the button stood at the left. Where that button sits is the bar's own business (the row is
    // laid out from the bar's width and the alignment setting), so ask it rather than assume either end.
    let x = match k {
        Kind::Start => {
            let (x0, bw, _) = unsafe { crate::second::geometry(bar.right - bar.left) };
            (bar.left + x0 + bw / 2 - w / 2).min(bar.right - w - sc(8)).max(bar.left + sc(8))
        }
        _ => bar.right - w - sc(8),
    };
    let y = if top { bar.bottom + sc(8) } else { bar.top - sc(8) - h };
    FIN.set((x, y));
    unsafe { SetWindowPos(FH.get(), null_mut(), x, y + sc(14), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}

pub fn toggle(k: Kind) {
    // The panel counts as open only while its window is alive: Alt+F4 (or anything else destroying the window behind our
    // back) leaves the state saying "open", and then every Win press would only "close" a dead window and never open a new
    // one — the button looks dead until the bar restarts.
    if FLY.get() == Some(k) && unsafe { IsWindow(FH.get()) } != 0 {
        return close();
    }
    // No debounce here: a Win press right after the panel closed (or while it is still fading out) must open it. The bar is
    // WS_EX_NOACTIVATE, so the click that closes the panel never comes back as a second toggle of its own.
    close();
    unsafe {
        HV.with_borrow_mut(|m| m.retain(|k, _| *k < 1_000_000)); // flyout keys are >= 1_000_000: no stale glow from the last panel
        CTX.set(None);
        QUERY.set(String::new());
        FILT_GEN.fetch_add(1, Relaxed);
        SELALL.set(false);
        SCROLL.set(0);
        SEL.set(0);
        PASS.set(None);
        NOTE.set(String::new());
        CONFIRM.set(-1);
        OVER.set(None);
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        CAL.set((t.wYear as i32, t.wMonth as i32));
        match k {
            Kind::Wifi => {
                for_each_wlan(|h, g| _ = WlanScan(h, g, null(), null(), null()));
                read_nets();
            }
            Kind::Quick => {
                read_brightness();
                read_nets();
                crate::quick::refresh();
            }
            Kind::Cal => crate::notif::refresh(),
            Kind::Start => {
                pinned_load(); // the search card (rs-launcher) can add to this list from another process
                std::thread::spawn(load_apps); // apps installed since the last open show up (the panel repaints every second)
            }
            _ => {}
        }
        let (w, h) = (sc(size(k).0), sc(size(k).1));
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let class = wide("topbar_fly");
        let frame = if k == Kind::Menu { MENU_FRAME.get() } else { None };
        let (x, fy) = if let Some((l, t, r, b, top)) = frame {
            // another monitor's bar: the menu hangs from its edge, and stays on that monitor instead of being pulled back
            // to the primary one by the clamps below
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromRect(&RECT { left: l, top: t, right: r, bottom: b }, MONITOR_DEFAULTTONEAREST), &mut mi);
            let (ml, mr) = (mi.rcMonitor.left, mi.rcMonitor.right);
            let x = (MENU_X.get() - w / 2).min(mr - w - sc(8)).max(ml + sc(8));
            let y = if top { b + sc(8) } else { t - sc(8) - h };
            (x, y)
        } else {
            let x = if vert() { side_x(w) } else { match k {
                Kind::Start => if i18n::style::start_left() || i18n::style::align_left() { sc(8) } else { (sw - w) / 2 },
                Kind::Menu => MENU_X.get().min(sw - w - sc(8)).max(sc(8)),
                _ => sw - w - sc(8),
            } };
            // min/max, not clamp: a page taller than the screen (the bar page at 150 %) made clamp panic and the menu never
            // showed on a side bar (#271)
            let y = if k == Kind::Menu && MENU_BOTTOM.get() > 0 {
                (MENU_BOTTOM.get() - h - sc(8)).max(sc(8)) // standing on the dock's top edge
            } else if vert() && k == Kind::Menu {
                (MENU_X.get() - h / 2).min(GetSystemMetrics(SM_CYSCREEN) - h - sc(8)).max(sc(8))
            } else {
                pop_y(h)
            }; // above the bar (below it at the top of the screen)
            (x, y)
        };
        let hw = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, class.as_ptr(), null(), WS_POPUP, x, fy + sc(14), w, h, null_mut(), null_mut(), GetModuleHandleW(null()), null());
        SetLayeredWindowAttributes(hw, 0, 0, LWA_ALPHA); // starts invisible, anim_step fades it in
        if k == Kind::Start {
            // accept file drops (an app dragged onto the panel is added to Start); the bar may be elevated, so lift UIPI for them
            DragAcceptFiles(hw, 1);
            for m in [WM_DROPFILES, 0x49 /* WM_COPYGLOBALDATA */, WM_COPYDATA] {
                ChangeWindowMessageFilterEx(hw, m, MSGFLT_ALLOW, null_mut());
            }
        }
        FIN.set((x, fy));
        T0.set(now_ms());
        grab_backdrop(RECT { left: x, top: fy, right: x + w, bottom: fy + h }); // the panel is not shown yet: this is the desktop
        apply_cut(hw, w, h);
        FH.set(hw);
        FLY.set(Some(k));
        ShowWindow(hw, SW_SHOW);
        force_fg(hw);
        SetTimer(hw, 1, 1000, None);
        SetTimer(hw, 3, 15, None);
        if k == Kind::Start {
            BOX.set(true); // typing goes to the search field, as in Windows' Start
            CARET.set(true);
            SetTimer(hw, 12, 530, None); // the caret blinks while the field has the focus
        }
    }
}

// ---------- actions ----------

unsafe fn slide(a: Act, x: i32, rect: RECT) {
    let f = ((x - rect.left - sc(8)) as f32 / (rect.right - rect.left - sc(16)) as f32).clamp(0.0, 1.0);
    if a == Act::VolSlide {
        set_volume((f * 100.0).round() as i32);
    } else {
        BRIGHT.store(((f * 100.0) as i32).max(1), Relaxed);
    }
}

/// Wi-Fi radio on/off (the Wi-Fi tile), software radio of every adapter (first PHY of each).
unsafe fn wifi_radio(on: bool) {
    crate::quick::set_wifi(on, move || unsafe { wifi_radio_wlan(on) });
}

/// The adapter's own software radio switch (the fallback): it cannot undo what Windows' radio manager switched off.
unsafe fn wifi_radio_wlan(on: bool) {
    for_each_wlan(|h, g| {
        let s = WLAN_PHY_RADIO_STATE { dwPhyIndex: 0, dot11SoftwareRadioState: if on { dot11_radio_state_on } else { dot11_radio_state_off }, dot11HardwareRadioState: dot11_radio_state_on };
        WlanSetInterface(h, g, wlan_intf_opcode_radio_state, size_of::<WLAN_PHY_RADIO_STATE>() as u32, &s as *const _ as *const _, null());
    });
}

/// Acts on the i-th row of the filtered Start list: an app row starts its app (true, the panel closes), a folder row folds
/// open or shut (false, the panel stays and just repaints).
unsafe fn activate(i: usize) -> bool {
    match filtered().get(i).copied() {
        Some(Entry::App(ai) | Entry::Sub(ai)) => launch(ai),
        Some(Entry::Grp(gi)) => {
            fold(gi);
            false
        }
        Some(Entry::Sep) | None => false,
    }
}

/// Opens or shuts the folder row `gi`: its apps fold out under it, the selection stays on the row that was clicked, and a
/// list that just got shorter pulls its scroll and selection back inside.
fn fold(gi: usize) {
    OPENED.with_borrow_mut(|o| match o.iter().position(|g| *g == gi) {
        Some(p) => drop(o.remove(p)),
        None => o.push(gi),
    });
    FILT_GEN.fetch_add(1, Relaxed);
    let n = filtered().len();
    SCROLL.set(SCROLL.get().min(n.saturating_sub(ROWS)));
    if n > 0 {
        SEL.set(SEL.get().min(n - 1));
    }
}

/// Starts the i-th app of the app list and counts the launch (search ranks by it, and the recent pane is built from it).
/// false = no such app.
unsafe fn launch(ai: usize) -> bool {
    let Some((name, target)) = APPS.lock().unwrap().get(ai).map(|a| (a.name.clone(), a.target.clone())) else { return false };
    let path = wstr(&target);
    if path.starts_with("shell:") {
        bump_name(&name); // open() counts only .lnk files
    }
    recent_push(&path);
    if !start(&target) {
        // a Store app Windows would not activate: the click still counts as a launch (search ranks by it), and the panel
        // closes on a message of our own instead of on Explorer's nameless "class not registered" dialog
        failed(&name);
    }
    true
}

/// Starts a path the recent pane holds (a .lnk of the Start menu tree, or a shell: app id), and keeps it the newest entry.
unsafe fn launch_recent(path: &str) -> bool {
    if !path.starts_with("shell:") {
        crate::bump(path); // the same counter the app rows use: a launch is a launch wherever it came from
    }
    recent_push(path);
    if !start(&wide(path)) {
        // the name the tile showed: the app list's when it still holds the shortcut, else the shortcut's own
        let (name, _) = recent_view(path);
        failed(&name);
    }
    true
}

/// A launch Windows refused. Said in the bar's own words, because the alternative was worse: Explorer answers an app id it
/// cannot resolve with a dialog titled "explorer.exe" reading "class not registered" — it names neither the app the user
/// just clicked nor anything to do about it. A package that starts and dies at once fails in exactly this way, and the
/// cure is on the Store side, so the sentence ends there.
fn failed(name: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW};
    // the templates are picked at run time (the language is a setting), so the name goes in by hand: format! insists on a
    // literal of its own
    let text = t!(
        "Приложение «{}» не запустилось: Windows отказала ему в активации.\nСкорее всего, его нужно восстановить или переустановить из Microsoft Store.",
        "\"{}\" did not start: Windows refused to activate it.\nIt most likely has to be repaired or reinstalled from the Microsoft Store.",
        ja: "「{}」は起動できませんでした。Windows がこのアプリのアクティブ化を拒否しました。\nMicrosoft Store で修復するか、再インストールしてください。",
        pt: "\"{}\" não iniciou: o Windows recusou ativar o aplicativo.\nProvavelmente ele precisa ser reparado ou reinstalado pela Microsoft Store.",
        zh: "“{}” 没能启动：Windows 拒绝激活这个应用。\n它大概需要在 Microsoft Store 里修复或重新安装。"
    )
    .replacen("{}", name, 1);
    unsafe {
        MessageBoxW(null_mut(), wide(&text).as_ptr(), wide("RustShell").as_ptr(), MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND);
    }
}

/// Right-click menu of a Start app: open, open as administrator, show the shortcut's folder.
unsafe fn app_menu(hw: HWND, i: usize, x: i32, y: i32) {
    let Some(ai) = filtered().get(i).and_then(|e| match e {
        Entry::App(ai) | Entry::Sub(ai) => Some(*ai),
        Entry::Grp(_) | Entry::Sep => None, // a folder row has no shortcut of its own to open or pin; the rule has no row
    }) else { return };
    let Some(lnk) = APPS.lock().unwrap().get(ai).map(|a| a.target.clone()) else { return };
    let m = CreatePopupMenu();
    let path = wstr(&lnk);
    let file = !path.starts_with("shell:"); // Store apps have no file to run elevated or to show in a folder
    let pin_label = if start_pinned(&path) { t!("Убрать из Пуска", "Remove from Start", ja: "スタートから削除", pt: "Remover do Iniciar", zh: "从开始菜单移除") } else { t!("Добавить в Пуск", "Add to Start", ja: "スタートに追加", pt: "Adicionar ao Iniciar", zh: "添加到开始菜单") };
    let menu = [
        (1, t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开")),
        (2, t!("Запуск от имени администратора", "Run as administrator", ja: "管理者として実行", pt: "Executar como administrador", zh: "以管理员身份运行")),
        (3, t!("Расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置")),
        (4, pin_label),
    ];
    for (id, label) in menu {
        if file || id == 1 || id == 4 {
            AppendMenuW(m, MF_STRING, id, wide(label).as_ptr());
        }
    }
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => _ = launch(ai),
        2 => {
            ShellExecuteW(null_mut(), wide("runas").as_ptr(), lnk.as_ptr(), null(), null(), SW_SHOWNORMAL);
        }
        3 => {
            let p = String::from_utf16_lossy(&lnk[..lnk.len().saturating_sub(1)]);
            rustshell_common::reveal(&p);
        }
        4 => {
            start_toggle(&path);
            return; // stay open, the list just changed
        }
        _ => return,
    }
    close();
}

/// Right-click menu of a recent tile: start it again, show where it lives, or drop it from the pane. The path is kept as
/// one string: the recent list changes under the menu (a launch by the user's other hand), so the index would not hold.
unsafe fn recent_menu(hw: HWND, i: usize, x: i32, y: i32) {
    let Some(path) = RECENT.lock().unwrap().get(i).cloned() else { return };
    let file = !path.starts_with("shell:"); // a Store app has no file to show in a folder
    let m = CreatePopupMenu();
    AppendMenuW(m, MF_STRING, 1, wide(t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开")).as_ptr());
    if file {
        AppendMenuW(m, MF_STRING, 2, wide(t!("Расположение файла", "Open file location", ja: "ファイルの場所を開く", pt: "Abrir local do arquivo", zh: "打开文件所在位置")).as_ptr());
    }
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    AppendMenuW(m, MF_STRING, 3, wide(t!("Убрать из недавних", "Remove from recent", ja: "最近使った項目から削除", pt: "Remover dos recentes", zh: "从最近使用中移除")).as_ptr());
    let mut pt = POINT { x, y };
    ClientToScreen(hw, &mut pt);
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw, null());
    DestroyMenu(m);
    match cmd {
        1 => {
            launch_recent(&path);
            close();
            return;
        }
        2 => rustshell_common::reveal(&path),
        3 => recent_forget(i),
        _ => return,
    }
    InvalidateRect(hw, null(), 0); // the pane changed, the panel stays
}

unsafe fn run_act(a: Act, rect: RECT, x: i32) {
    match a {
        Act::Scroll => {} // the press itself moves the list: it is handled where the button goes down
        Act::VolSlide | Act::BrightSlide => {
            DRAG.set(if a == Act::VolSlide { 1 } else { 2 });
            SetCapture(FH.get());
            slide(a, x, rect);
        }
        Act::WifiMore => toggle(Kind::Wifi),
        Act::WifiSwitch => wifi_radio(WIFI.get() < 0 && NETS.with_borrow(|n| n.is_empty())),
        Act::Tile(i) => match i {
            0 => wifi_radio(WIFI.get() < 0),
            5 => {
                close();
                keys(&[VK_LWIN, VK_CONTROL, b'L' as u16]); // live captions
            }
            1 => match crate::quick::bluetooth() {
                Some(on) => crate::quick::set(false, !on),
                None => {
                    // no answer from the radio list (still reading, or Windows hides it from us): do not sit silent, show Windows' page
                    crate::quick::refresh();
                    NOTE.set(t!("Нет данных о Bluetooth, открываю параметры", "No Bluetooth state, opening Settings", ja: "Bluetooth の状態を取得できません。設定を開きます", pt: "Sem estado do Bluetooth, abrindo as Configurações", zh: "无法获取蓝牙状态，正在打开设置").into());
                    open(&wide("ms-settings:bluetooth"));
                    close();
                }
            },
            2 => crate::quick::set(true, !crate::quick::airplane().unwrap_or(false)),
            3 => {
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let (nar, mag) = (crate::quick::running("Narrator.exe"), crate::quick::running("Magnify.exe"));
                let (sticky, filter) = (crate::quick::sticky_keys(), crate::quick::filter_keys());
                let items = vec![
                    MItem::new(t!("Экранный диктор", "Narrator", ja: "ナレーター", pt: "Narrador", zh: "讲述人")).hint("Win+Ctrl+Enter").on(nar),
                    MItem::new(t!("Экранная лупа", "Magnifier", ja: "拡大鏡", pt: "Lupa", zh: "放大镜")).hint("Win +/Esc").on(mag),
                    MItem::new(t!("Залипание клавиш", "Sticky keys", ja: "固定キー機能", pt: "Teclas de Aderência", zh: "粘滞键")).on(sticky).sep(),
                    MItem::new(t!("Фильтрация ввода", "Filter keys", ja: "フィルター キー機能", pt: "Teclas de Filtro", zh: "筛选键")).on(filter),
                ];
                menu(pt.x, None, items, move |i| match i {
                    0 => keys(&[VK_LWIN, VK_CONTROL, VK_RETURN]),
                    1 => keys(if mag { &[VK_LWIN, VK_ESCAPE] } else { &[VK_LWIN, VK_OEM_PLUS] }),
                    2 => crate::quick::set_keys(false, !sticky),
                    _ => crate::quick::set_keys(true, !filter),
                });
            }
            4 => crate::quick::set_energy_saver(!crate::quick::energy_saver()),
            6 => match crate::quick::hotspot() {
                Some(on) => crate::quick::set_hotspot(!on),
                None => {
                    NOTE.set(t!("Нет подключения к интернету для раздачи, открываю параметры", "No internet connection to share, opening Settings", ja: "共有できるインターネット接続がありません。設定を開きます", pt: "Sem conexão com a internet para compartilhar, abrindo as Configurações", zh: "没有可共享的互联网连接，正在打开设置").into());
                    open(&wide("ms-settings:network-mobilehotspot"));
                    close();
                }
            },
            7 => {
                if !crate::quick::set_night_light(!crate::quick::night_light().unwrap_or(false)) {
                    open(&wide("ms-settings:nightlight")); // no state of its own yet (never set up) or an unknown layout
                    close();
                }
            }
            8 => {
                close();
                let _ = std::process::Command::new("DisplaySwitch.exe").spawn(); // Win+P's own panel; it needs no Explorer
            }
            _ => {}
        },
        Act::Media(j) => {
            if crate::quick::MEDIA.lock().unwrap().is_some() {
                crate::quick::media(j);
            }
        }
        Act::Mute => toggle_mute(),
        Act::Menu(i) => {
            close();
            if let Some(pick) = MPICK.take() {
                pick(i as usize);
            }
        }
        Act::Settings(u) => {
            open(&wide(u));
            close();
        }
        Act::Keyboard => touch_keyboard(), // the panel stays open: the keys go to its search field
        Act::Store => {
            if open_store() {
                close();
            } else {
                note(t!("Магазин модов работает вместе с поиском rust-search: установите его в RustShell", "The mod store comes with rust-search: install it from RustShell", ja: "MOD ストアは rust-search と一緒に動作します: RustShell でインストールしてください", pt: "A loja de mods vem com o rust-search: instale-o pela RustShell", zh: "模组商店需要 rust-search：请在 RustShell 中安装"));
            }
        }
        Act::CalPrev | Act::CalNext => {
            let (mut y, mut m) = CAL.get();
            m += if a == Act::CalNext { 1 } else { -1 };
            (y, m) = if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) };
            CAL.set((y, m));
        }
        Act::Note(id) => crate::notif::dismiss(id),
        Act::NoteClear => crate::notif::clear(),
        Act::CalToday => {
            let mut t: SYSTEMTIME = zeroed();
            GetLocalTime(&mut t);
            CAL.set((t.wYear as i32, t.wMonth as i32));
        }
        Act::Net(i) => {
            let n = NETS.with_borrow(|n| n.get(i).map(|n| (n.connected, n.profile.clone(), n.auth, n.secure, n.ssid.clone(), n.g)));
            let Some((connected, profile, auth, secure, ssid, iface)) = n else { return };
            if connected {
                // the card is information; its Disconnect button is the action
            } else if let Some(p) = profile {
                wifi_connect(&p, &iface);
                start_connecting(&ssid);
            } else if !secure {
                NETS.with_borrow(|l| wifi_join(&l[i], ""));
            } else if matches!(auth, 4 | 7 | 8 | 9) {
                PASS.set(Some((i, String::new())));
            } else {
                open(&wide("ms-settings:network-wifi"));
                close();
            }
        }
        Act::NetOff => {
            for_each_wlan(|h, g| _ = WlanDisconnect(h, g, null()));
            NOTE.set(t!("Отключено", "Disconnected", ja: "切断", pt: "Desconectado", zh: "已断开").into());
        }
        Act::Ctx(j) => {
            let Some((ssid, ..)) = CTX.take() else { return };
            match ctx_items(&ssid).get(j as usize).map(|i| i.1) {
                Some(0) => {
                    if let Some(i) = NETS.with_borrow(|n| n.iter().position(|n| n.ssid == ssid)) {
                        run_act(Act::Net(i), rect, x);
                    }
                }
                Some(1) => run_act(Act::NetOff, rect, x),
                Some(2) => forget(&ssid),
                Some(3) => {
                    open(&wide("ms-settings:network-wifisettings"));
                    close();
                }
                _ => {}
            }
        }
        Act::App(i) => {
            if activate(i) {
                close();
            }
        }
        Act::Grp(i) => {
            if let Some(Entry::Grp(gi)) = filtered().get(i).copied() {
                fold(gi); // the panel stays open: the list just grew or shrank under the pointer
            }
        }
        Act::Recent(i) => {
            // the path is copied out first: recent_push takes the same lock again, and std's mutex is not reentrant (the
            // guard of an `if let` on the lock lives to the end of its block, which hung the panel on the first click)
            let path = RECENT.lock().unwrap().get(i).cloned();
            if let Some(p) = path {
                launch_recent(&p);
                close();
            }
        }
        Act::Power(p) => {
            close();
            match p {
                0 => {
                    let _ = Command::new("rundll32.exe").args(["user32.dll,LockWorkStation"]).creation_flags(NO_WINDOW).spawn();
                }
                1 => {
                    // on its own thread: the call returns only after wake-up
                    std::thread::spawn(|| sleep_now());
                }
                // the same confirmation card the bar's power buttons and the Start menu use
                2 => crate::power_click(crate::POW_R),
                _ => crate::power_click(crate::POW_S),
            }
        }
    }
}

pub use rustshell_common::power::sleep_now;

// ---------- painting ----------

/// A slider: a thick rounded track filled in the accent up to `frac`, and a white knob with a soft shadow.
unsafe fn track(dc: HDC, rc: RECT, frac: f32) {
    let (l, rr, m, th) = (rc.left + sc(10), rc.right - sc(10), (rc.top + rc.bottom) / 2, sc(3));
    fill(dc, RECT { left: l, top: m - th, right: rr, bottom: m + th }, mix(card(), pal().text, 0.12), 2 * th);
    let x = l + ((rr - l) as f32 * frac.clamp(0.0, 1.0)) as i32;
    fill(dc, RECT { left: l, top: m - th, right: x.max(l + 2 * th), bottom: m + th }, pal().accent, 2 * th);
    let kr = sc(10);
    fill(dc, RECT { left: x - kr - 1, top: m - kr, right: x + kr + 1, bottom: m + kr + sc(2) }, mix(card(), 0, 0.22), 2 * kr + 2);
    fill(dc, RECT { left: x - kr, top: m - kr, right: x + kr, bottom: m + kr }, if style().light() { rgb(255, 255, 255) } else { mix(pal().text, card(), 0.04) }, 2 * kr);
}

/// A raised rounded surface: a hairline edge (a soft shadow on the light style) around `base`.
unsafe fn surface(dc: HDC, rc: RECT, base: u32, rad: i32) {
    let light = style().light();
    if light {
        fill(dc, RECT { top: rc.top + sc(1), bottom: rc.bottom + sc(2), ..rc }, mix(pal().bg, pal().dim, 0.16), rad);
    }
    fill(dc, rc, if light { mix(pal().bg, pal().line, 0.9) } else { mix(base, pal().text, 0.07) }, rad);
    fill(dc, RECT { left: rc.left + 1, top: rc.top + 1, right: rc.right - 1, bottom: rc.bottom - 1 }, base, rad - 2);
}

fn inset(rc: RECT, d: i32) -> RECT {
    RECT { left: rc.left + d, top: rc.top + d, right: rc.right - d, bottom: rc.bottom - d }
}

/// The panel's scratch surface, kept between paints: a compatible DC and bitmap of the panel's size and the nine fonts it
/// draws with. Creating and destroying all of that on every frame (13 objects a paint, many paints a second) was most of
/// what a keypress cost; it is rebuilt only when the theme, the scaling or the panel's size changes.
struct Painter {
    key: (i32, bool, u32, u32, i32, i32), // scale, light theme, background, text colour, width, height
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    fonts: [HFONT; 10], // f_txt, f_small, f_glyph, f_title, f_big, f_semi, f_head, f_gs, f_label, f_tiny
}

impl Painter {
    unsafe fn new(wdc: HDC, key: (i32, bool, u32, u32, i32, i32)) -> Self {
        let dc = CreateCompatibleDC(wdc);
        let bmp = CreateCompatibleBitmap(wdc, key.4, key.5);
        let old = SelectObject(dc, bmp);
        let (face, gface) = (wide(ui_face()), wide(rustshell_common::style::icon_face()));
        let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
        Painter {
            key,
            dc,
            bmp,
            old,
            fonts: [
                font(&face, 13, 400),
                font(&face, 12, 400),
                font(&gface, 16, 400),
                font(&face, 15, 600),
                font(&face, 34, 600),
                font(&face, 13, 600),
                font(&face, 18, 700),
                font(&gface, 11, 400),
                font(&face, 12, 600),
                font(&face, 11, 400), // the lunar line under a calendar day
            ],
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            for f in self.fonts {
                DeleteObject(f);
            }
            DeleteDC(self.dc);
        }
    }
}

unsafe fn paint(hw: HWND, k: Kind) {
    if IN_PAINT.replace(true) {
        return; // a message pumped from inside this paint asked for one more: the frame below finishes the job, this one would draw over it
    }
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hw, &mut cr);
    BUSY.set(false);
    let key = (sc(100), style().light(), pal().bg, pal().text, cr.right, cr.bottom);
    PAINTER.with_borrow_mut(|p| {
        if p.as_ref().map(|p| p.key) != Some(key) {
            *p = Some(Painter::new(wdc, key)); // first paint, or the theme / scale / size changed
        }
    });
    let (dc, fonts) = PAINTER.with_borrow(|p| {
        let p = p.as_ref().unwrap();
        (p.dc, p.fonts)
    });
    fill(dc, cr, if style().light() { mix(pal().bg, pal().dim, 0.3) } else { mix(pal().bg, pal().text, 0.12) }, sc(16));
    fill(dc, inset(cr, 1), pal().bg, sc(16));
    rustshell_common::style::backdrop(dc, inset(cr, 1), sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, f_glyph, f_title, f_big, f_semi, f_head, f_gs, f_label, f_tiny] = fonts;
    let card = card();
    let of = SelectObject(dc, f_txt);
    let (w, h) = size(k);
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);
    // hover highlight that fades; the key is the element's position (flyout keys start at 1_000_000)
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow_row(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    // the same for an element that is a card of its own: the ring takes its radius, not a row's lozenge
    let gt = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow_tile(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    let (vol, muted) = VOL.get();

    match k {
        Kind::Quick => {
            let rs = rects(k);
            let q = WIFI.get();
            let ssid = NETS.with_borrow(|n| n.iter().find(|n| n.connected).map(|n| n.ssid.clone()));
            let wsub = match (q >= 0, ssid) {
                (true, Some(s)) => s,
                (true, None) => t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接").into(),
                _ if NETS.with_borrow(|n| n.is_empty()) => t!("Выключен", "Off", ja: "オフ", pt: "Desligado", zh: "关").into(),
                _ => t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接").into(),
            };
            let (bt, air, acc, eco) = (crate::quick::bluetooth(), crate::quick::airplane(), crate::quick::accessibility_on(), crate::quick::energy_saver());
            let onoff = |b: Option<bool>| match b {
                Some(true) => t!("Вкл.", "On", ja: "オン", pt: "Ligado", zh: "开").to_string(),
                Some(false) => t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "关").to_string(),
                None => t!("Нет", "None", ja: "なし", pt: "Nenhum", zh: "无").to_string(),
            };
            let (hot, night) = (crate::quick::hotspot(), crate::quick::night_light());
            let states = [q >= 0, bt == Some(true), air == Some(true), acc, eco, false, hot == Some(true), night == Some(true), false];
            let tiles = [
                ("\u{E701}", "Wi‑Fi".to_string(), wsub),
                ("\u{E702}", t!("Bluetooth", "Bluetooth", ja: "Bluetooth", pt: "Bluetooth", zh: "蓝牙").to_string(), onoff(bt)),
                ("\u{E709}", t!("Авиарежим", "Airplane mode", ja: "機内モード", pt: "Modo avião", zh: "飞行模式").to_string(), onoff(air)),
                ("\u{E776}", t!("Спец. возможности", "Accessibility", ja: "アクセシビリティ", pt: "Acessibilidade", zh: "辅助功能").to_string(), onoff(Some(acc))),
                ("\u{E945}", t!("Экономия энергии", "Energy saver", ja: "省エネ", pt: "Economia de energia", zh: "节能模式").to_string(), onoff(Some(eco))),
                ("\u{E7F0}", t!("Субтитры", "Live captions", ja: "ライブ キャプション", pt: "Legendas ao vivo", zh: "实时字幕").to_string(), String::new()),
                ("\u{E704}", t!("Точка доступа", "Mobile hotspot", ja: "モバイル ホットスポット", pt: "Hotspot móvel", zh: "移动热点").to_string(), onoff(hot)),
                ("\u{E708}", t!("Ночной свет", "Night light", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式").to_string(), onoff(night)),
                ("\u{E7F4}", t!("Проецировать", "Project", ja: "表示", pt: "Projetar", zh: "投影").to_string(), String::new()),
            ];
            let drawn = tiles_drawn();
            let lifted = TILE_GRAB.get().filter(|&g| dragging(g)).map(|g| g.0 as usize);
            // the dragged tile last, so it passes over the others
            let mut ids: Vec<usize> = (0..tiles.len()).filter(|&i| Some(i) != lifted).collect();
            ids.extend(lifted);
            for i in ids {
                let (glyph, label, sub) = &tiles[i];
                let (tl, tt) = drawn[i];
                let full = r(tl, tt, tl + 104, tt + 76);
                if lifted == Some(i) {
                    // lifted off the grid: a soft shadow under it
                    fill(dc, RECT { left: full.left - sc(2), top: full.top + sc(4), right: full.right + sc(2), bottom: full.bottom + sc(8) }, mix(pal().bg, 0, if style().light() { 0.12 } else { 0.5 }), sc(20));
                }
                let on = states[i];
                let base = if on { mix(card, pal().accent, 0.12) } else { card };
                surface(dc, full, base, sc(18));
                gt(Act::Tile(i as u8), inset(full, 1), base, mix(base, pal().text, 0.05), sc(16));
                // the round icon badge: lit in the accent when on
                let badge = r(tl + 12, tt + 12, tl + 44, tt + 44);
                fill(dc, badge, if on { pal().accent } else { mix(card, pal().text, 0.08) }, sc(32));
                let ink = if on { on_accent() } else { pal().text };
                if i == 0 {
                    // the same arcs as the bar: lit by the signal, a cross when not connected
                    wifi_glyph(dc, (badge.left + badge.right) / 2, (badge.top + badge.bottom) / 2 - sc(1), sc(15), if q >= 0 { arcs_lit(q) } else { 0 }, ink, mix(ink, if on { pal().accent } else { card }, 0.55), if q < 0 { 1 } else { 0 });
                } else {
                    SelectObject(dc, f_glyph);
                    text(dc, glyph, badge, ink, DT_CENTER);
                }
                if let Some(m) = more(i as u8) {
                    let mr = r(tl + 66, tt + 8, tl + 96, tt + 38);
                    g(m, mr, base, mix(base, pal().text, 0.1), sc(30));
                    SelectObject(dc, f_gs);
                    text(dc, "\u{E76C}", mr, pal().dim, DT_CENTER);
                }
                SelectObject(dc, f_label);
                text(dc, label.as_str(), r(tl + 12, tt + 46, tl + 102, tt + 62), pal().text, DT_LEFT);
                if !sub.is_empty() {
                    SelectObject(dc, f_small);
                    text(dc, sub, r(tl + 12, tt + 61, tl + 100, tt + 75), pal().dim, DT_LEFT);
                }
            }
            // sliders sit together on one card
            let n = sliders();
            surface(dc, r(16, SL_TOP - 4, w - 16, SL_TOP + 4 + 44 * n), card, sc(18));
            let mut y = SL_TOP;
            let b = BRIGHT.load(Relaxed);
            if b >= 0 {
                SelectObject(dc, f_glyph);
                text(dc, "\u{E706}", r(24, y, 60, y + 40), mix(pal().dim, pal().text, 0.5), DT_CENTER);
                track(dc, rs.iter().find(|(_, a)| *a == Act::BrightSlide).unwrap().0, b as f32 / 100.0);
                y += 44;
            }
            g(Act::Mute, r(24, y + 2, 60, y + 38), card, mix(card, pal().text, 0.08), sc(36));
            SelectObject(dc, f_glyph);
            text(dc, if muted || vol == 0 { "\u{E74F}" } else { "\u{E767}" }, r(24, y, 60, y + 40), if muted { BAD } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);
            track(dc, rs.iter().find(|(_, a)| *a == Act::VolSlide).unwrap().0, if muted { 0.0 } else { vol.max(0) as f32 / 100.0 });
            // the player: what plays now, previous / play-pause / next
            let mc = media_card(w);
            surface(dc, mc, card, sc(18));
            let m = crate::quick::MEDIA.lock().unwrap().clone();
            let tr = RECT { left: mc.left + sc(14), top: mc.top + sc(9), right: mc.right - sc(16 + 40 * 3 + 4), bottom: mc.top + sc(29) };
            SelectObject(dc, f_semi);
            match &m {
                Some(m) => {
                    text(dc, if m.title.is_empty() { t!("Без названия", "Untitled", ja: "タイトルなし", pt: "Sem título", zh: "无标题") } else { m.title.as_str() }, tr, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                    SelectObject(dc, f_small);
                    text(dc, &m.artist, RECT { top: tr.bottom, bottom: tr.bottom + sc(18), ..tr }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
                }
                None => text(dc, t!("Ничего не воспроизводится", "Nothing playing", ja: "再生中のメディアはありません", pt: "Nada em reprodução", zh: "没有正在播放的内容"), RECT { bottom: mc.bottom - sc(9), ..tr }, pal().dim, DT_LEFT | DT_VCENTER | DT_SINGLELINE),
            }
            SelectObject(dc, f_glyph);
            for (rc, a) in rs.iter().filter(|(_, a)| matches!(a, Act::Media(_))) {
                let Act::Media(j) = *a else { continue };
                if m.is_some() {
                    g(*a, *rc, card, mix(card, pal().text, 0.08), sc(36));
                }
                let glyph = match j { 0 => "\u{E892}", 2 => "\u{E893}", _ if m.as_ref().is_some_and(|m| m.playing) => "\u{E769}", _ => "\u{E768}" };
                text(dc, glyph, *rc, if m.is_some() { pal().text } else { pal().dim }, DT_CENTER);
            }
            // footer: the battery in a pill, the settings gear in a circle
            let (pct, ac) = BAT.get();
            if pct >= 0 {
                let pill = r(16, h - 48, 102, h - 12);
                surface(dc, pill, card, sc(36));
                SelectObject(dc, f_glyph);
                text(dc, if ac { "\u{E83E}" } else { "\u{E83F}" }, r(26, h - 48, 50, h - 12), if ac { GOOD } else if pct <= 15 { BAD } else { pal().text }, DT_CENTER);
                SelectObject(dc, f_semi);
                text(dc, &format!("{pct}%"), r(54, h - 48, 98, h - 12), pal().text, DT_LEFT);
            }
            let gear = r(w - 54, h - 50, w - 14, h - 10);
            surface(dc, gear, card, sc(40));
            g(Act::Settings("ms-settings:"), inset(gear, 1), card, mix(card, pal().text, 0.08), sc(38));
            SelectObject(dc, f_glyph);
            text(dc, "\u{E713}", gear, pal().text, DT_CENTER);
        }
        Kind::Cal => {
            let (y, m) = CAL.get();
            SelectObject(dc, f_title);
            text(dc, &month_title(y, m), r(16, 10, w - 100, 42), pal().text, DT_LEFT);
            SelectObject(dc, f_glyph);
            text(dc, "\u{E70E}", r(w - 84, 10, w - 52, 42), pal().text, DT_CENTER);
            text(dc, "\u{E70D}", r(w - 48, 10, w - 16, 42), pal().text, DT_CENTER);
            SelectObject(dc, f_small);
            for (i, d) in weekday_initials().iter().enumerate() {
                text(dc, d, r(18 + 42 * i as i32, 54, 60 + 42 * i as i32, 78), pal().dim, DT_CENTER);
            }
            let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
            let yy = if m < 3 { y - 1 } else { y };
            let first = ((yy + yy / 4 - yy / 100 + yy / 400 + t[m as usize - 1] + 1) % 7 + 6) % 7; // Monday = 0
            let dim = match m {
                2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            let mut now: SYSTEMTIME = zeroed();
            GetLocalTime(&mut now);
            // Chinese reads the calendar with its lunar day under each number, and the festival where there is one
            let zh = matches!(rustshell_common::lang!(), rustshell_common::Lang::Zh);
            let cell_of = |d: i32| {
                let (col, row) = ((first + d - 1) % 7, (first + d - 1) / 7);
                r(18 + 42 * col, 84 + CAL_ROW * row, 60 + 42 * col, 84 + CAL_ROW * row + 40)
            };
            let today = |d: i32| now.wYear as i32 == y && now.wMonth as i32 == m && now.wDay as i32 == d;
            for d in 1..=dim {
                if today(d) { fill(dc, cell_of(d), pal().accent, sc(18)); }
            }
            SelectObject(dc, f_txt);
            for d in 1..=dim {
                let cell = cell_of(d);
                text(dc, &d.to_string(), day_num(cell, zh), if today(d) { pal().bg } else { pal().text }, DT_CENTER);
            }
            if zh {
                SelectObject(dc, f_tiny);
                for d in 1..=dim {
                    let cell = cell_of(d);
                    let (s, fest) = crate::lunar::cell(y, m as u32, d as u32);
                    let ink = if today(d) { pal().bg } else if fest { mix(pal().dim, pal().text, 0.75) } else { pal().dim };
                    text(dc, &s, day_lunar(cell), ink, DT_CENTER);
                }
            }
            // notifications
            fill(dc, r(16, CAL_H - 2, w - 16, CAL_H - 1), pal().line, 0);
            SelectObject(dc, f_semi);
            text(dc, t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知"), r(20, CAL_H + 6, w - 120, CAL_H + 34), pal().text, DT_LEFT);
            let list = crate::notif::LIST.lock().unwrap().clone();
            match list.as_deref() {
                Some([_, ..]) => {
                    let clear = r(w - 110, CAL_H + 6, w - 16, CAL_H + 34);
                    g(Act::NoteClear, clear, pal().bg, pal().hover, sc(8));
                    SelectObject(dc, f_small);
                    text(dc, t!("Очистить", "Clear all", ja: "すべて消去", pt: "Limpar tudo", zh: "全部清除"), clear, pal().dim, DT_CENTER);
                    for (i, n) in list.iter().flatten().take(crate::notif::ROWS).enumerate() {
                        let top = CAL_H + 40 + 56 * i as i32;
                        surface(dc, r(14, top, w - 14, top + 50), card, sc(10));
                        SelectObject(dc, f_label);
                        text(dc, &n.app, r(24, top + 6, w - 56, top + 24), pal().text, DT_LEFT);
                        SelectObject(dc, f_small);
                        text(dc, &n.text, r(24, top + 26, w - 56, top + 44), pal().dim, DT_LEFT);
                        let x = note_x(w, i as i32);
                        g(Act::Note(n.id), x, card, mix(card, pal().text, 0.12), sc(14));
                        SelectObject(dc, f_gs);
                        text(dc, "\u{E711}", x, pal().dim, DT_CENTER);
                    }
                }
                other => {
                    SelectObject(dc, f_small);
                    let msg = if other.is_some() { t!("Новых уведомлений нет", "No new notifications", ja: "新しい通知はありません", pt: "Nenhuma notificação nova", zh: "没有新通知") } else { t!("Windows не отдаёт уведомления", "Windows does not share notifications", ja: "Windows が通知を共有していません", pt: "O Windows não compartilha as notificações", zh: "Windows 未提供通知") };
                    text(dc, msg, r(16, CAL_H + 72, w - 16, CAL_H + 100), pal().dim, DT_CENTER);
                }
            }
        }
        Kind::Wifi => {
            let on = NETS.with_borrow(|n| !n.is_empty()) || WIFI.get() >= 0;
            let state = net();
            // header: the title, and a status line only when it says something the list does not
            let note = NOTE.with_borrow(|n| n.clone());
            let sub = if !note.is_empty() {
                Some((note, pal().dim))
            } else {
                match state {
                    Link::Wifi(_) => None,
                    Link::NoInternet(_) => Some((t!("Подключено, но интернета нет", "Connected, no internet", ja: "接続済み、インターネットなし", pt: "Conectado, sem internet", zh: "已连接，无 Internet").to_string(), WARN)),
                    Link::Cable => Some((t!("Интернет по кабелю", "Online over a cable", ja: "有線でオンライン", pt: "Online por cabo", zh: "有线联网").into(), pal().dim)),
                    Link::Offline if on => Some((t!("Не подключено", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接").into(), pal().dim)),
                    Link::Offline => Some((t!("Выключен", "Turned off", ja: "オフ", pt: "Desligado", zh: "已关闭").into(), pal().dim)),
                }
            };
            SelectObject(dc, f_title);
            match &sub {
                Some((s, c)) => {
                    text(dc, "Wi‑Fi", r(18, 13, w - 76, 33), pal().text, DT_LEFT);
                    SelectObject(dc, f_small);
                    text(dc, s, r(18, 33, w - 76, 51), *c, DT_LEFT);
                }
                None => text(dc, "Wi‑Fi", r(18, 18, w - 76, 42), pal().text, DT_LEFT),
            }
            // switch: the track fades to the accent, a white knob glides across
            let sw = r(w - 58, 18, w - 16, 42);
            let ts = ease(hv(1_500_000, on));
            let swh = sw.bottom - sw.top;
            fill(dc, sw, mix(mix(card, pal().text, 0.18), pal().accent, ts), swh);
            let kr = swh / 2 - sc(2);
            let kx = sw.left + swh / 2 + ((sw.right - sw.left - swh) as f32 * ts) as i32;
            let ky = (sw.top + sw.bottom) / 2;
            fill(dc, RECT { left: kx - kr, top: ky - kr, right: kx + kr, bottom: ky + kr }, rgb(255, 255, 255), 2 * kr);
            let rs = rects(k);
            let pass = PASS.with_borrow(|p| p.clone());
            if let Some((i, p)) = pass {
                let name = NETS.with_borrow(|n| n.get(i).map(|n| n.ssid.clone()).unwrap_or_default());
                SelectObject(dc, f_txt);
                text(dc, &tf!("Пароль для «{name}»", "Password for “{name}”", ja: "「{name}」のパスワード", pt: "Senha de “{name}”", zh: "“{name}”的密码"), r(18, 62, w - 18, 84), pal().text, DT_LEFT);
                fill(dc, r(16, 90, w - 16, 128), pal().accent, sc(10));
                fill(dc, r(18, 92, w - 18, 126), card, sc(8));
                let dots = "•".repeat(p.chars().count());
                text(dc, &dots, r(30, 90, w - 30, 128), pal().text, DT_LEFT);
                // a blinking caret after the dots
                if now_ms() / 530 % 2 == 0 {
                    let mut tr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    let wd = wide(&dots);
                    DrawTextW(dc, wd.as_ptr(), -1, &mut tr, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                    let cx = sc(30) + tr.right - tr.left + sc(2);
                    fill(dc, RECT { left: cx, top: sc(100), right: cx + sc(2), bottom: sc(118) }, pal().accent, 0);
                }
                BUSY.set(true);
                SelectObject(dc, f_small);
                text(dc, t!("Enter — подключиться · Esc — отмена", "Enter — connect · Esc — cancel", ja: "Enter — 接続 · Esc — キャンセル", pt: "Enter — conectar · Esc — cancelar", zh: "Enter — 连接 · Esc — 取消"), r(18, 136, w - 18, 156), pal().dim, DT_LEFT);
            } else {
                let (rows, label, _) = wifi_rows();
                let conn = CONN.with_borrow(|c| c.as_ref().map(|c| (c.q, c.phy, c.rx, c.tx)));
                let joining = CONNECTING.with_borrow(|c| c.as_ref().map(|c| c.0.clone()));
                let age = now_ms().saturating_sub(T0.get()) as f32;
                let now = now_ms();
                NETS.with_borrow(|nets| {
                    if nets.is_empty() {
                        SelectObject(dc, f_txt);
                        text(dc, if on { t!("Рядом нет сетей", "No networks nearby", ja: "近くにネットワークがありません", pt: "Nenhuma rede por perto", zh: "附近没有网络") } else { t!("Включите Wi‑Fi, чтобы увидеть сети", "Turn Wi‑Fi on to see networks", ja: "ネットワークを表示するには Wi‑Fi をオンにしてください", pt: "Ative o Wi‑Fi para ver as redes", zh: "开启 Wi‑Fi 以查看网络") }, r(18, 70, w - 18, 110), pal().dim, DT_LEFT);
                    }
                    if let Some(ly) = label {
                        SelectObject(dc, f_small);
                        text(dc, t!("Другие сети", "Other networks", ja: "その他のネットワーク", pt: "Outras redes", zh: "其他网络"), r(20, ly + 2, w - 16, ly + 22), pal().dim, DT_LEFT);
                    }
                    // the connected network on its own card, the others together on one, split by hairlines
                    let others: Vec<usize> = (0..nets.len()).filter(|&i| !nets[i].connected).collect();
                    if let (Some(&a), Some(&b)) = (others.first(), others.last()) {
                        surface(dc, r(12, rows[a].0, w - 12, rows[b].1), card, sc(14));
                    }
                    for (i, n) in nets.iter().enumerate() {
                        let rc = rs[i].0;
                        // rows fade in one after another when the panel opens
                        let t = ease(((age - 40.0 * i as f32) / 220.0).clamp(0.0, 1.0));
                        if t < 1.0 {
                            BUSY.set(true);
                        }
                        let ink = |c: u32| mix(card, c, t);
                        let busy = joining.as_deref() == Some(n.ssid.as_str());
                        if n.connected {
                            surface(dc, rc, card, sc(14));
                        } else if others.last() != Some(&i) {
                            fill(dc, RECT { left: rc.left + sc(48), top: rc.bottom - 1, right: rc.right - sc(14), bottom: rc.bottom }, mix(card, pal().text, 0.08), 0);
                        }
                        let open = hot(Act::Net(i)) || (n.connected && hot(Act::NetOff));
                        g(Act::Net(i), RECT { left: rc.left + sc(4), top: rc.top + sc(4), right: rc.right - sc(4), bottom: rc.bottom - sc(4) }, card, mix(card, pal().text, 0.045), sc(10));
                        // signal arcs; while joining they sweep up one after another
                        let lit = if busy { BUSY.set(true); (now / 230 % 4) as i32 } else { arcs_lit(n.q) };
                        let online = !matches!(state, Link::NoInternet(_));
                        let cy = (rc.top + rc.bottom) / 2;
                        let arc = if n.connected || busy { pal().accent } else { pal().text };
                        wifi_glyph(dc, rc.left + sc(26), cy - sc(1), sc(16), lit, ink(arc), ink(mix(pal().dim, card, 0.55)), if n.connected && !online { 2 } else { 0 });
                        let saved = n.profile.is_some();
                        let (sub, sub_c) = if busy {
                            (format!("{}{}", t!("Подключение", "Connecting", ja: "接続中", pt: "Conectando", zh: "正在连接"), &"...."[..(now / 400 % 4) as usize]), pal().accent)
                        } else if n.connected {
                            let q = conn.map(|c| c.0).unwrap_or(n.q);
                            match conn {
                                _ if !online => (t!("Подключено, без интернета", "Connected, no internet", ja: "接続済み、インターネットなし", pt: "Conectado, sem internet", zh: "已连接，无 Internet").into(), WARN),
                                // under the pointer the line shows the link details instead
                                Some((_, _, rx, tx)) if open => (format!("↓{rx} ↑{tx} {} · {}", t!("Мбит/с", "Mbps", ja: "Mbps", pt: "Mbps", zh: "Mbps"), auth_name(n.auth)), pal().dim),
                                Some((_, phy, ..)) => (format!("{} · {phy} · {q}%", t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接")), pal().dim),
                                None => (format!("{} · {q}%", t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接")), pal().dim),
                            }
                        } else if !n.secure {
                            (t!("Открытая сеть", "Open network", ja: "オープン ネットワーク", pt: "Rede aberta", zh: "开放网络").into(), WARN)
                        } else if saved {
                            (t!("Сохранена", "Saved", ja: "保存済み", pt: "Salva", zh: "已保存").into(), pal().dim)
                        } else {
                            (String::new(), pal().dim)
                        };
                        let right = rc.right - sc(118);
                        SelectObject(dc, if n.connected { f_semi } else { f_txt });
                        if sub.is_empty() {
                            text(dc, &n.ssid, RECT { left: rc.left + sc(48), right, ..rc }, ink(pal().text), DT_LEFT);
                        } else {
                            text(dc, &n.ssid, RECT { left: rc.left + sc(48), top: cy - sc(19), right, bottom: cy + sc(1) }, ink(pal().text), DT_LEFT);
                            SelectObject(dc, f_small);
                            text(dc, &sub, RECT { left: rc.left + sc(48), top: cy, right, bottom: cy + sc(18) }, ink(sub_c), DT_LEFT);
                        }
                        if busy {
                            // an indeterminate bar sliding along the row's bottom edge
                            let (l, rr) = (rc.left + sc(48), rc.right - sc(16));
                            let span = rr - l;
                            let p = (now % 1300) as f32 / 1300.0;
                            let a = l + ((span as f32) * (ease(p) * 1.3 - 0.3)) as i32;
                            let b = a + span * 3 / 10;
                            fill(dc, RECT { left: l, top: rc.bottom - sc(5), right: rr, bottom: rc.bottom - sc(3) }, mix(card, pal().accent, 0.18), sc(2));
                            fill(dc, RECT { left: a.max(l), top: rc.bottom - sc(5), right: b.min(rr), bottom: rc.bottom - sc(3) }, pal().accent, sc(2));
                        }
                        if n.connected {
                            if open {
                                if let Some(&(ob, _)) = rs.iter().find(|(_, a)| *a == Act::NetOff) {
                                    g(Act::NetOff, ob, card, mix(card, BAD, 0.14), ob.bottom - ob.top);
                                    SelectObject(dc, f_semi);
                                    text(dc, t!("Отключиться", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接"), ob, if hot(Act::NetOff) { BAD } else { pal().dim }, DT_CENTER);
                                }
                            } else {
                                SelectObject(dc, f_glyph);
                                text(dc, "\u{E73E}", RECT { left: rc.right - sc(44), right: rc.right - sc(14), ..rc }, ink(pal().accent), DT_CENTER); // check mark
                            }
                        } else if open && !busy {
                            SelectObject(dc, f_semi);
                            let action = if saved || !n.secure { t!("Подключить", "Connect", ja: "接続", pt: "Conectar", zh: "连接") } else { t!("Ввести пароль", "Enter password", ja: "パスワードを入力", pt: "Digite a senha", zh: "输入密码") };
                            text(dc, action, RECT { left: rc.right - sc(130), right: rc.right - sc(16), ..rc }, pal().accent, DT_RIGHT);
                        } else if n.secure && !busy {
                            SelectObject(dc, f_gs);
                            text(dc, "\u{E72E}", RECT { left: rc.right - sc(42), right: rc.right - sc(14), ..rc }, ink(mix(pal().dim, card, 0.35)), DT_CENTER); // lock
                        }
                    }
                });
            }
            if let Some(&(lr, la)) = rs.iter().find(|(_, a)| matches!(a, Act::Settings(_))) {
                g(la, lr, pal().bg, mix(pal().bg, pal().text, 0.05), sc(10));
                SelectObject(dc, f_txt);
                text(dc, t!("Параметры сети", "Network settings", ja: "ネットワーク設定", pt: "Configurações de rede", zh: "网络设置"), RECT { left: lr.left + sc(8), ..lr }, pal().accent, DT_LEFT);
                SelectObject(dc, f_gs);
                text(dc, "\u{E76C}", RECT { left: lr.right - sc(34), ..lr }, pal().dim, DT_CENTER); // chevron right
            }
            // the right-click menu unfolds downward from where it was opened
            if let Some((ssid, mx, my, t0)) = CTX.with_borrow(|c| c.clone()) {
                let items = ctx_items(&ssid);
                let t = ease((now_ms().saturating_sub(t0) as f32 / 150.0).min(1.0));
                if t < 1.0 {
                    BUSY.set(true);
                }
                let full = sc(12 + CTX_ROW * items.len() as i32);
                let mr = RECT { left: mx, top: my, right: mx + sc(CTX_W), bottom: my + (full as f32 * (0.4 + 0.6 * t)) as i32 };
                fill(dc, RECT { left: mr.left - 1, top: mr.top + sc(2), right: mr.right + 1, bottom: mr.bottom + sc(4) }, mix(pal().bg, 0, if style().light() { 0.12 } else { 0.5 }), sc(14));
                surface(dc, mr, card, sc(12));
                for ((ir, a), (label, what)) in ctx_rects().iter().zip(&items) {
                    if ir.bottom > mr.bottom - sc(4) {
                        break; // still unfolding
                    }
                    g(*a, *ir, card, if *what == 2 { mix(card, BAD, 0.12) } else { mix(card, pal().text, 0.06) }, sc(8));
                    SelectObject(dc, f_txt);
                    text(dc, label, RECT { left: ir.left + sc(12), ..*ir }, if *what == 2 { BAD } else { pal().text }, DT_LEFT);
                }
            }
        }
        Kind::Menu => {
            // header: the app's icon on an accent-tinted tile, its name, and what is open
            MHEAD.with_borrow(|hd| {
                if let Some((ic, glyph, title, sub)) = hd {
                    let tile = r(14, 12, 48, 46);
                    fill(dc, tile, mix(pal().bg, pal().accent, 0.16), sc(10));
                    if !ic.is_null() {
                        DrawIconEx(dc, tile.left + sc(5), tile.top + sc(5), *ic, sc(24), sc(24), 0, null_mut(), DI_NORMAL);
                    } else {
                        SelectObject(dc, f_glyph); // no app icon (Style, Language): the menu's own symbol
                        text(dc, glyph, tile, pal().accent, DT_CENTER);
                    }
                    SelectObject(dc, f_title);
                    text(dc, title, r(60, 10, w - 14, 32), pal().text, DT_LEFT);
                    SelectObject(dc, f_small);
                    text(dc, sub, r(60, 30, w - 14, 48), pal().dim, DT_LEFT);
                    fill(dc, r(12, MHEAD_H + 4, w - 12, MHEAD_H + 5), pal().line, 0);
                }
            });
            let rs = rects(k);
            MITEMS.with_borrow(|items| {
                // section captions have no rect of their own (not clickable): drawn straight from the row layout
                SelectObject(dc, f_small);
                for (it, (t, b)) in items.iter().zip(menu_rows().0) {
                    if it.head {
                        if it.sep {
                            fill(dc, r(12, t - 5, w - 12, t - 4), pal().line, 0);
                        }
                        text(dc, &it.label, r(20, t + 8, w - 14, b), pal().dim, DT_LEFT);
                    }
                }
                for (rc, a) in rs.iter() {
                    let Act::Menu(i) = *a else { continue };
                    let it = &items[i as usize];
                    if it.sep {
                        fill(dc, RECT { left: rc.left + sc(6), top: rc.top, right: rc.right - sc(6), bottom: rc.top + 1 }, pal().line, 0);
                    }
                    let col = if it.danger { BAD } else { pal().text };
                    g(*a, *rc, pal().bg, if it.danger { mix(pal().bg, BAD, 0.22) } else { pal().hover }, sc(8));
                    // plain text rows: a window's own icon is the only picture; the current choice gets an accent dot
                    let mut lx = rc.left + sc(14);
                    if !it.icon.is_null() {
                        DrawIconEx(dc, lx, (rc.top + rc.bottom) / 2 - sc(8), it.icon, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
                        lx += sc(26);
                    }
                    if it.swatch != u32::MAX {
                        let (cy, d) = ((rc.top + rc.bottom) / 2, sc(9));
                        fill(dc, RECT { left: lx, top: cy - d, right: lx + 2 * d, bottom: cy + d }, pal().line, 2 * d); // ring: the dot shows on any background
                        fill(dc, RECT { left: lx + 1, top: cy - d + 1, right: lx + 2 * d - 1, bottom: cy + d - 1 }, it.swatch, 2 * d);
                        lx += sc(28);
                    }
                    let mut rx = rc.right - sc(14);
                    if it.on {
                        let (cy, d) = ((rc.top + rc.bottom) / 2, sc(4));
                        fill(dc, RECT { left: rx - 2 * d, top: cy - d, right: rx, bottom: cy + d }, pal().accent, 2 * d);
                        rx -= sc(18);
                    }
                    SelectObject(dc, f_small);
                    if it.beta {
                        text(dc, "BETA", RECT { left: lx, right: rx, ..*rc }, rgb(255, 59, 48), DT_RIGHT);
                    }
                    SelectObject(dc, menu_font());
                    // the accelerator takes the room its own letters need, the way a Windows menu lays a row out
                    let hint_w = if it.hint.is_empty() { 0 } else { text_size(dc, menu_font(), &it.hint).0 + sc(28) };
                    // the accelerator sits in the same ink as the label, the way a Windows menu sets a row
                    if !it.hint.is_empty() {
                        text(dc, &it.hint, RECT { left: lx, right: rx, ..*rc }, mix(pal().dim, col, 0.7), DT_RIGHT);
                    }
                    text(dc, &it.label, RECT { left: lx, right: rx - hint_w, ..*rc }, if it.on { pal().accent } else { col }, DT_LEFT);
                }
            });
        }
        Kind::Start => {
            let boxr = r(20, 20, w - 20, 56);
            let focused = BOX.get();
            surface(dc, boxr, card, sc(36));
            if focused {
                // the field has the keyboard focus: an accent ring around it, what Windows' search box does with its own frame
                fill(dc, boxr, pal().accent, sc(36));
                fill(dc, inset(boxr, sc(2)), mix(card, pal().accent, 0.05), sc(34));
            }
            SelectObject(dc, f_glyph);
            text(dc, "\u{E721}", r(28, 20, 56, 56), if focused { pal().accent } else { pal().dim }, DT_CENTER);
            SelectObject(dc, f_small); // the field reads at the list's size, not at the bar's
            let q = QUERY.with_borrow(|q| q.clone());
            if q.is_empty() {
                // the caret sits at the left of the field: the placeholder shifts right to leave room for it
                let dx = if focused { sc(9) } else { 0 };
                text(dc, t!("Введите для поиска", "Type to search apps", ja: "アプリを検索", pt: "Digite para pesquisar apps", zh: "输入以搜索应用"), r(64 + dx, 20, w - 64, 56), pal().dim, DT_LEFT);
            } else {
                text(dc, &q, r(64, 20, w - 64, 56), if SELALL.get() { pal().accent } else { pal().text }, DT_LEFT);
            }
            if focused && CARET.get() {
                // a one-pixel caret where the next character would land (after the text; the field scrolls, so clamp at its edge)
                let (tw, _) = text_size(dc, f_small, if q.is_empty() { "" } else { &q });
                let left = boxr.left + sc(44) + if q.is_empty() { 0 } else { tw };
                let x = left.min(boxr.right - sc(66));
                fill(dc, RECT { left: x, top: boxr.top + sc(13), right: x + sc(2), bottom: boxr.bottom - sc(13) }, pal().accent, sc(1));
            }
            if let Some((kr, ka)) = rects(k).into_iter().find(|(_, a)| *a == Act::Keyboard) {
                gt(ka, kr, card, mix(card, pal().text, 0.1), sc(14));
                SelectObject(dc, f_glyph);
                text(dc, "\u{E765}", kr, if hot(ka) { pal().text } else { pal().dim }, DT_CENTER); // keyboard
                SelectObject(dc, f_txt);
            }
            if let Some((sr, sa)) = rects(k).into_iter().find(|(_, a)| *a == Act::Store) {
                let tint = mix(card, pal().accent, 0.16);
                gt(sa, sr, tint, mix(tint, pal().accent, 0.12), sc(12));
                fill(dc, RECT { left: sr.left, top: sr.top + sc(12), right: sr.left + sc(3), bottom: sr.bottom - sc(12) }, pal().accent, sc(3));
                SelectObject(dc, f_glyph);
                text(dc, "\u{E719}", RECT { left: sr.left + sc(14), right: sr.left + sc(46), ..sr }, pal().accent, DT_CENTER); // shopping bag
                SelectObject(dc, f_label); // a step smaller than the panel's own text, and still the heavier weight
                text(dc, t!("Магазин модов", "Mod store", ja: "MOD ストア", pt: "Loja de mods", zh: "模组商店"), RECT { left: sr.left + sc(56), top: sr.top + sc(6), right: sr.right - sc(40), bottom: sr.top + sc(28) }, pal().text, DT_LEFT);
                SelectObject(dc, f_small);
                text(dc, t!("Фишки от сообщества, проверенные модератором", "Features from the community, checked by a moderator", ja: "コミュニティ製の機能、モデレーター確認済み", pt: "Recursos da comunidade, verificados por um moderador", zh: "社区制作的功能，经审核员审核"), RECT { left: sr.left + sc(56), top: sr.top + sc(27), right: sr.right - sc(40), bottom: sr.bottom - sc(6) }, pal().dim, DT_LEFT);
                SelectObject(dc, f_txt);
                text(dc, "›", RECT { left: sr.right - sc(36), right: sr.right - sc(12), ..sr }, pal().dim, DT_CENTER);
            }
            let f = filtered();
            let sep = f.iter().position(|e| *e == Entry::Sep);
            if let Some(sep) = sep {
                // the rule sits in the middle of its own row, across the list's width; it scrolls with the rows
                let row = sep as i32 - SCROLL.get() as i32;
                if (0..ROWS as i32).contains(&row) {
                    let y = LIST_Y + ROW_H * row + ROW_H / 2;
                    // the rule reads on both palettes: `pal().line` is the card's own rim and vanishes inside the panel
                    fill(dc, r(24, y, LIST_R - 16, y + 1), mix(card, pal().text, 0.22), 0);
                }
            }
            if f.is_empty() {
                if q.is_empty() {
                    text(dc, t!("Здесь пока пусто", "Nothing here yet", ja: "まだ何もありません", pt: "Nada aqui ainda", zh: "这里还什么都没有"), r(24, LIST_Y, LIST_R, LIST_Y + 30), pal().text, DT_LEFT);
                    text(dc, t!("Перетащите приложение или файл на кнопку «Пуск», чтобы добавить", "Drag an app or file onto the Start button to add it", ja: "スタート ボタンにアプリやファイルをドラッグして追加します", pt: "Arraste um app ou arquivo para o botão Iniciar para adicionar", zh: "把应用或文件拖到“开始”按钮即可添加"), r(24, LIST_Y + 30, LIST_R, LIST_Y + 58), pal().dim, DT_LEFT);
                    text(dc, t!("Или найдите приложение и добавьте его из меню по правой кнопке", "Or search an app and right-click it → Add to Start", ja: "またはアプリを検索し、右クリックして「スタートに追加」を選びます", pt: "Ou pesquise um app e use o menu do botão direito → Adicionar ao Iniciar", zh: "或者搜索应用，右键点击 → 添加到开始菜单"), r(24, LIST_Y + 58, LIST_R, LIST_Y + 86), pal().dim, DT_LEFT);
                } else {
                    text(dc, t!("Приложения не найдены", "No apps found", ja: "アプリが見つかりません", pt: "Nenhum app encontrado", zh: "未找到应用"), r(24, LIST_Y, LIST_R, LIST_Y + 40), pal().dim, DT_LEFT);
                }
            }
            let rs = rects(k);
            // The rows' names and paths, copied out from under the locks: looking an icon up goes to the shell, and that
            // call can take a while (a slow disk, a busy shell). Holding the app list through it stalled every other
            // user of the list, the search's own filter among them — the panel froze while typing.
            let mut rows: Vec<(usize, String, Vec<u16>, bool, u64)> = Vec::new(); // row, name, .lnk, indented (inside a folder row), install stamp
            // row, name, how many apps it holds, opened, the folder to take the icon from, and the first app's .lnk for when
            // there is no folder of its own (a row folded by the program folder its shortcuts point into)
            let mut folders: Vec<(usize, String, usize, bool, Vec<u16>, Vec<u16>)> = Vec::new();
            {
                let apps = APPS.lock().unwrap();
                let groups = GROUPS.lock().unwrap();
                let opened = OPENED.with_borrow(|o| o.clone());
                for (_, a) in &rs {
                    match *a {
                        Act::App(i) => {
                            let (ai, ind) = match f.get(i) {
                                Some(Entry::App(ai)) => (*ai, false),
                                Some(Entry::Sub(ai)) => (*ai, true),
                                _ => continue,
                            };
                            if let Some(ap) = apps.get(ai) {
                                rows.push((i, ap.name.clone(), ap.target.clone(), ind, ap.stamp));
                            }
                        }
                        Act::Grp(i) => {
                            let Some(Entry::Grp(gi)) = f.get(i).copied() else { continue };
                            let Some(g) = groups.get(gi) else { continue };
                            let first = g.apps.first().and_then(|&x| apps.get(x)).map(|a| a.target.clone()).unwrap_or_default();
                            folders.push((i, g.name.clone(), g.apps.len(), opened.contains(&gi), g.icon.clone(), first));
                        }
                        _ => {}
                    }
                }
            }
            for (rc, a) in &rs {
                match *a {
                    Act::App(i) => {
                        // the list is reloaded on a background thread: an index from a moment ago may be gone
                        let Some((_, name, path, ind, stamp)) = rows.iter().find(|r| r.0 == i) else { continue };
                        let app = (name, path);
                        // the row that was just pinned pulses in the accent colour for a moment
                        let pulse = JUST.with_borrow(|j| {
                            let age = now_ms().saturating_sub(j.1) as f32 / 1200.0;
                            if age < 1.0 && !j.0.is_empty() && *app.1 == wide(&j.0) { (1.0 - age) * (1.0 - age) } else { 0.0 }
                        });
                        let sel = i == SEL.get(); // what Enter opens
                        if pulse > 0.0 || sel {
                            BUSY.set(BUSY.get() || pulse > 0.0);
                            fill(dc, *rc, mix(if sel { mix(pal().bg, pal().accent, 0.14) } else { pal().bg }, pal().accent, 0.45 * pulse), sc(8));
                        }
                        g(*a, *rc, if sel { mix(pal().bg, pal().accent, 0.14) } else { pal().bg }, if sel { mix(pal().hover, pal().accent, 0.18) } else { pal().hover }, sc(8));
                        if sel {
                            fill(dc, RECT { left: rc.left, top: rc.top + sc(10), right: rc.left + sc(3), bottom: rc.bottom - sc(10) }, pal().accent, sc(3));
                        }
                        // The icon comes from the cache, or is fetched with the cache left alone: the shell call inside
                        // pumps messages, so a key pressed during it re-enters this paint — with the map borrowed that
                        // panicked, and in a worse case the panel's own paint asked for the app list it already held.
                        let ic = match ICONS.with_borrow(|m| m.get(app.1.as_slice()).copied()) {
                            Some(ic) => ic,
                            None => {
                                let t = lnk_target(app.1);
                                let ic = lnk_icon(app.1, &t);
                                ICONS.with_borrow_mut(|m| *m.entry(app.1.clone()).or_insert(ic))
                            }
                        };
                        // an app shown under its folder row sits one step in, so the two are never read as siblings
                        let dx = if *ind { sc(26) } else { 0 };
                        if !ic.is_null() {
                            DrawIconEx(dc, rc.left + sc(30) + dx, (rc.top + rc.bottom - icon_px()) / 2, ic, icon_px(), icon_px(), 0, null_mut(), DI_NORMAL); // at its loaded size: no stretching
                        }
                        let store = wstr(app.1).starts_with("shell:");
                        SelectObject(dc, f_small); // the list reads at the small size, not at the bar's own
                        text(dc, app.0, RECT { left: rc.left + sc(69) + dx, top: rc.top, right: rc.right - sc(110), bottom: rc.bottom }, pal().text, DT_LEFT);
                        SelectObject(dc, f_small);
                        // the newest block dates itself on the right; every other row says what it is
                        let newest = sep.is_some_and(|sep| i < sep);
                        let kind: std::borrow::Cow<'static, str> = if newest {
                            install_day(*stamp).into()
                        } else if sel && !q.is_empty() {
                            "Enter ↵".into()
                        } else if store {
                            t!("Приложение", "App", ja: "アプリ", pt: "App", zh: "应用").into()
                        } else {
                            "".into()
                        };
                        text(dc, &kind, RECT { left: rc.right - sc(120), top: rc.top, right: rc.right - sc(14), bottom: rc.bottom }, pal().dim, DT_RIGHT);
                        SelectObject(dc, f_txt);
                    }
                    Act::Grp(i) => {
                        let Some((_, name, n, open, folder, first)) = folders.iter().find(|r| r.0 == i) else { continue };
                        let sel = i == SEL.get(); // Enter opens or shuts it, like a click
                        g(*a, *rc, if sel { mix(pal().bg, pal().accent, 0.14) } else { pal().bg }, if sel { mix(pal().hover, pal().accent, 0.18) } else { pal().hover }, sc(8));
                        if sel {
                            fill(dc, RECT { left: rc.left, top: rc.top + sc(10), right: rc.left + sc(3), bottom: rc.bottom - sc(10) }, pal().accent, sc(3));
                        }
                        // a folder of the Start menu tree carries its own icon; a row folded by program folder has none and
                        // borrows the icon of the app it holds first
                        let key = if folder.is_empty() { first.as_slice() } else { folder.as_slice() };
                        let ic = match ICONS.with_borrow(|m| m.get(key).copied()) {
                            Some(ic) => ic,
                            None => {
                                let t = lnk_target(key);
                                let ic = lnk_icon(key, &t);
                                ICONS.with_borrow_mut(|m| *m.entry(key.to_vec()).or_insert(ic))
                            }
                        };
                        if !ic.is_null() {
                            DrawIconEx(dc, rc.left + sc(30), (rc.top + rc.bottom - icon_px()) / 2, ic, icon_px(), icon_px(), 0, null_mut(), DI_NORMAL);
                        }
                        SelectObject(dc, f_small); // a folder row is no longer a heading: same weight as an app, just with its count
                        text(dc, name, RECT { left: rc.left + sc(69), top: rc.top, right: rc.right - sc(78), bottom: rc.bottom }, pal().text, DT_LEFT);
                        SelectObject(dc, f_small);
                        text(dc, &n.to_string(), RECT { left: rc.right - sc(76), top: rc.top, right: rc.right - sc(44), bottom: rc.bottom }, pal().dim, DT_RIGHT);
                        SelectObject(dc, f_gs);
                        text(dc, if *open { "\u{E70D}" } else { "\u{E76C}" }, RECT { left: rc.right - sc(42), top: rc.top, right: rc.right - sc(12), bottom: rc.bottom }, pal().dim, DT_CENTER);
                        SelectObject(dc, f_txt);
                    }
                    Act::Power(p) => {
                        let armed = CONFIRM.get() == p as i32;
                        glow(dc, rc.top * 4096 + rc.left + 1_000_000, armed || hot(*a), *rc, pal().bg, if armed { BAD } else { pal().hover }, sc(8));
                        SelectObject(dc, f_glyph);
                        text(dc, ["\u{E72E}", "\u{E708}", "\u{E777}", "\u{E7E8}"][p as usize], *rc, pal().text, DT_CENTER);
                    }
                    _ => {}
                }
            }
            // the alphabet index down the left edge: the first row of each letter's run carries the letter, and a run whose
            // first row has scrolled away shows its letter on the first row still on screen
            if let Some(sep) = sep {
                let s = SCROLL.get();
                let mut last = '\0';
                let mut marks: Vec<(i32, char)> = Vec::new();
                {
                    let apps = APPS.lock().unwrap();
                    let groups = GROUPS.lock().unwrap();
                    for i in (s.max(sep + 1))..(s + ROWS).min(f.len()) {
                        let name = match f[i] {
                            Entry::App(ai) => apps.get(ai).map(|a| a.name.clone()),
                            Entry::Grp(gi) => groups.get(gi).map(|g| g.name.clone()),
                            _ => None, // a folder's own apps sit under their row: they answer to its letter
                        };
                        let Some(name) = name else { continue };
                        let ch = index_letter(&name);
                        if ch != last {
                            marks.push(((i - s) as i32, ch));
                            last = ch;
                        }
                    }
                }
                SelectObject(dc, f_tiny);
                for (row, ch) in marks {
                    text(dc, &ch.to_string(), r(12, LIST_Y + ROW_H * row, 36, LIST_Y + ROW_H * (row + 1)), mix(pal().text, card, 0.35), DT_CENTER);
                }
                SelectObject(dc, f_txt);
            }
            // the list's own scrollbar: a faint track, and a thumb that grows clearer under the pointer
            if let Some((top, height)) = sb_thumb() {
                let (t, b) = sb_track();
                fill(dc, RECT { left: sc(SB_X), top: t, right: sc(SB_X + SB_W), bottom: b }, mix(card, pal().text, 0.07), sc(3));
                let hot_sb = OVER.get() == Some(Act::Scroll) || SBAR.get();
                fill(dc, RECT { left: sc(SB_X), top, right: sc(SB_X + SB_W), bottom: top + height }, mix(card, pal().text, if hot_sb { 0.45 } else { 0.28 }), sc(3));
            }
            // ---- the recent pane: one tile per app started from Start lately ----
            let card_rc = recent_card(w, h);
            surface(dc, card_rc, card, sc(12));
            SelectObject(dc, f_small);
            text(dc, t!("Недавние", "Recent", ja: "最近使った", pt: "Recentes", zh: "最近使用"), RECT { left: card_rc.left + sc(12), top: card_rc.top + sc(9), right: card_rc.right - sc(12), bottom: card_rc.top + sc(31) }, pal().dim, DT_LEFT);
            let paths: Vec<String> = RECENT.lock().unwrap().clone();
            if paths.is_empty() {
                text(dc, t!("Started apps show up here", "Started apps show up here", ja: "起動したアプリがここに並びます", pt: "Os apps iniciados aparecem aqui", zh: "从这里启动过的应用会列在这里"), RECT { left: card_rc.left + sc(12), top: card_rc.top + sc(44), right: card_rc.right - sc(12), bottom: card_rc.top + sc(88) }, mix(pal().dim, pal().bg, 0.35), DT_LEFT | DT_WORDBREAK);
            }
            for (tr, i) in recent_rects(w, h) {
                let Some(path) = paths.get(i) else { continue };
                let (name, key) = recent_view(path);
                let a = Act::Recent(i);
                let hv = hot(a);
                gt(a, tr, if hv { mix(card, pal().text, 0.08) } else { card }, mix(card, pal().text, 0.16), sc(12));
                // the icon goes through the same cache the app rows use, and is fetched with the map left alone (see there)
                let ic = match ICONS.with_borrow(|m| m.get(key.as_slice()).copied()) {
                    Some(ic) => ic,
                    None => {
                        let t = lnk_target(&key);
                        let ic = lnk_icon(&key, &t);
                        ICONS.with_borrow_mut(|m| *m.entry(key.clone()).or_insert(ic))
                    }
                };
                let ip = sc(38);
                if !ic.is_null() {
                    DrawIconEx(dc, (tr.left + tr.right - ip) / 2, tr.top + sc(11), ic, ip, ip, 0, null_mut(), DI_NORMAL);
                }
                SelectObject(dc, f_small);
                text(dc, &name, RECT { left: tr.left + sc(3), top: tr.top + sc(55), right: tr.right - sc(3), bottom: tr.bottom - sc(5) }, pal().text, DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            SelectObject(dc, f_txt);
            SelectObject(dc, f_small);
            let note = NOTE.with_borrow(|n| n.clone());
            let hint = match CONFIRM.get() {
                2 => t!("Нажмите ещё раз для перезагрузки", "Click again to restart", ja: "もう一度クリックで再起動", pt: "Clique de novo para reiniciar", zh: "再次点击以重启").to_string(),
                3 => t!("Нажмите ещё раз для выключения", "Click again to shut down", ja: "もう一度クリックでシャットダウン", pt: "Clique de novo para desligar", zh: "再次点击以关机").to_string(),
                _ if !note.is_empty() => note,
                _ => std::env::var("USERNAME").unwrap_or_default(),
            };
            text(dc, &hint, r(24, h - 52, w - 200, h - 12), pal().dim, DT_LEFT);
        }
    }

    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    // a region can only cut whole pixels: the corners are blended into what was behind the panel, so the arc reads smooth
    let rad = card_rad();
    if rad > 0 {
        if let Some(shot) = SHOT.with_borrow(|s| s.as_ref().map(|s| s as *const rustshell_common::style::Shot)) {
            let mut wr: RECT = zeroed();
            GetWindowRect(hw, &mut wr);
            let edge = if style().light() { mix(pal().bg, pal().dim, 0.3) } else { mix(pal().bg, pal().text, 0.12) };
            rustshell_common::style::aa_corners(wdc, cr, rad, edge, &*shot, (wr.left, wr.top));
        }
    }
    SelectObject(dc, of); // the Painter keeps the bitmap, the DC and the fonts for the next frame
    if BUSY.get() {
        SetTimer(hw, 2, 16, None); // next animation frame
    } else {
        KillTimer(hw, 2);
    }
    IN_PAINT.set(false);
    EndPaint(hw, &ps);
}

// ---------- window proc ----------

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wp == 3 {
        anim_step(hw); // also for the fading-out ghost window
        return 0;
    }
    if hw != FH.get() {
        return DefWindowProcW(hw, msg, wp, lp); // ghost or a window still being created
    }
    let Some(k) = FLY.get() else { return DefWindowProcW(hw, msg, wp, lp) };
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16 & 0xffff) as i16 as i32);
    match msg {
        WM_PAINT => paint(hw, k),
        WM_ERASEBKGND => return 1,
        WM_ACTIVATE if wp & 0xffff == 0 && !PREVIEW.load(Relaxed) => {
            // A file drag that began elsewhere (desktop icon, folder window) deactivates this panel with the button still
            // down: keep Start open so the drop can land on it, and close once the button is up (timer 6).
            if k == Kind::Start && GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
                SetTimer(hw, 6, 150, None);
            } else {
                DEACT.set((Some(k), now_ms()));
                close();
            }
        }
        WM_TIMER if wp == 6 => {
            if GetAsyncKeyState(VK_LBUTTON as i32) >= 0 {
                KillTimer(hw, 6);
                if GetForegroundWindow() != hw {
                    close();
                }
            }
        }
        WM_DROPFILES => on_files(hw, wp as HDROP),
        WM_TIMER if wp == 2 => {
            InvalidateRect(hw, null(), 0);
        }
        WM_TIMER if wp == 12 => {
            CARET.set(!CARET.get()); // the search field's caret blinks
            let w = sc(size(k).0);
            InvalidateRect(hw, &r(20, 20, w - 20, 56), 0); // only the field: the list does not change
        }
        WM_TIMER => {
            if k == Kind::Cal {
                crate::notif::refresh();
            }
            if k == Kind::Wifi && PASS.with_borrow(|p| p.is_none()) {
                read_nets();
                let (w, h) = (sc(size(k).0), sc(size(k).1));
                // the panel hangs above the bar: keep its bottom edge where it is and grow / shrink upward
                let (x, _) = FIN.get();
                let y = pop_y(h);
                // the corners of the new rect are read from what is behind it: take that while the panel still stands where it was
                let mut old: RECT = zeroed();
                GetWindowRect(hw, &mut old);
                grab_backdrop(RECT { left: old.left.min(x), top: old.top.min(y), right: old.right.max(x + w), bottom: old.bottom.max(y + h) });
                FIN.set((x, y));
                SetWindowPos(hw, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                apply_cut(hw, w, h);
            }
            InvalidateRect(hw, null(), 0);
        }
        WM_MOUSEMOVE => {
            if SBAR.get() {
                // the scrollbar took the capture: the list follows the pointer even when it leaves the gutter
                sb_jump(y);
                InvalidateRect(hw, null(), 0);
            }
            if let Some((t, down, _)) = TILE_GRAB.get() {
                TILE_GRAB.set(Some((t, down, (x, y))));
                InvalidateRect(hw, null(), 0);
            }
            if DRAG.get() != 0 {
                let want = if DRAG.get() == 1 { Act::VolSlide } else { Act::BrightSlide };
                if let Some((rc, a)) = rects(k).into_iter().find(|(_, a)| *a == want) {
                    slide(a, x, rc);
                }
            }
            let o = act_at(k, x, y).map(|a| a.1);
            if OVER.replace(o) != o || DRAG.get() != 0 {
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_LBUTTONDOWN => {
            let hit = act_at(k, x, y);
            if k == Kind::Start && !matches!(hit, Some((_, Act::Keyboard))) {
                // clicking the field gives it the focus (an accent ring and a blinking caret), clicking anywhere else takes it away
                let (w, _) = (sc(size(k).0), sc(size(k).1));
                let inbox = x >= sc(20) && x < w - sc(20) && y >= sc(20) && y < sc(56);
                if BOX.replace(inbox) != inbox {
                    CARET.set(true);
                    if inbox {
                        SetTimer(hw, 12, 530, None);
                    } else {
                        KillTimer(hw, 12);
                    }
                } else if inbox {
                    CARET.set(true); // clicking the field again restarts the blink, as Windows does
                    SetTimer(hw, 12, 530, None);
                }
            }
            if CTX.with_borrow(|c| c.is_some()) && !matches!(hit, Some((_, Act::Ctx(_)))) {
                CTX.set(None); // a click beside the open menu only closes it
            } else if let Some((rc, a)) = hit {
                // a tile acts when the button comes up: until then it may be a drag
                if let Act::Tile(i) = a {
                    TILE_GRAB.set(Some((i, (x, y), (x, y))));
                    SetCapture(hw);
                } else if a == Act::Scroll {
                    // the thumb jumps to the press, and then follows it while the button stays down
                    SBAR.set(true);
                    SetCapture(hw);
                    sb_jump(y);
                } else {
                    run_act(a, rc, x);
                }
            }
            if FLY.get().is_some() {
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_RBUTTONUP => {
            match (k, act_at(k, x, y)) {
                (Kind::Start, Some((_, Act::App(i)))) => app_menu(hw, i, x, y),
                (Kind::Start, Some((_, Act::Recent(i)))) => recent_menu(hw, i, x, y),
                (Kind::Wifi, Some((_, Act::Net(_) | Act::NetOff))) if PASS.with_borrow(|p| p.is_none()) => {
                    let i = if let Some((_, Act::Net(i))) = act_at(k, x, y) { i } else { NETS.with_borrow(|n| n.iter().position(|n| n.connected)).unwrap_or(0) };
                    if let Some(ssid) = NETS.with_borrow(|n| n.get(i).map(|n| n.ssid.clone())) {
                        // keep the menu inside the panel
                        let (pw, ph) = (sc(size(k).0), sc(size(k).1));
                        let mh = sc(12 + CTX_ROW * ctx_items(&ssid).len() as i32);
                        CTX.set(Some((ssid, x.min(pw - sc(CTX_W) - sc(8)).max(sc(8)), y.min(ph - mh - sc(8)).max(sc(8)), now_ms())));
                    }
                }
                _ => {}
            }
            InvalidateRect(hw, null(), 0);
        }
        WM_LBUTTONUP => {
            if SBAR.replace(false) {
                ReleaseCapture();
            }
            if let Some(g) = TILE_GRAB.take() {
                ReleaseCapture();
                match tile_under(x, y) {
                    // not moved: a click (a drag that came back to its own place does nothing)
                    Some(i) if i == g.0 && !dragging((g.0, g.1, (x, y))) => {
                        let (l, t) = tile_at(i);
                        run_act(Act::Tile(i), r(l, t, l + 104, t + 76), x);
                    }
                    Some(i) if i != g.0 => set_order(moved(order(), g.0, i)),
                    _ => {}
                }
                if FLY.get().is_some() {
                    InvalidateRect(hw, null(), 0);
                }
            }
            let d = DRAG.replace(0);
            if d != 0 {
                ReleaseCapture();
                if d == 2 {
                    set_brightness(BRIGHT.load(Relaxed));
                }
            }
        }
        WM_MOUSEWHEEL => {
            let up = (wp >> 16) as i16 > 0;
            match k {
                Kind::Quick => add_volume(if up { 2 } else { -2 }),
                Kind::Start => {
                    // over the recent pane the wheel does nothing: that column does not scroll, and a list creeping under a
                    // pointer that is not on it reads as a glitch. The wheel's lParam is in screen coordinates, so the
                    // pointer is asked for and mapped into the panel first.
                    let mut pt = POINT::default();
                    GetCursorPos(&mut pt);
                    ScreenToClient(hw, &mut pt);
                    if pt.x < sc(RECENT_X) {
                        SCROLL.set(if up { SCROLL.get().saturating_sub(2) } else { (SCROLL.get() + 2).min(filtered().len().saturating_sub(ROWS)) })
                    }
                }
                _ => {}
            }
            InvalidateRect(hw, null(), 0);
        }
        WM_KEYDOWN if k == Kind::Start && (wp == VK_DOWN as usize || wp == VK_UP as usize) => {
            // arrows move the row Enter opens; the list scrolls to keep it in view, and the rule between the newest installs
            // and the rest is stepped over (it has no row to open)
            let f = filtered();
            let n = f.len();
            if n > 0 {
                let step: isize = if wp == VK_DOWN as usize { 1 } else { -1 };
                let mut s = SEL.get().min(n - 1);
                let mut i = s as isize + step;
                while i >= 0 && (i as usize) < n && f[i as usize] == Entry::Sep {
                    i += step;
                }
                if i >= 0 && (i as usize) < n {
                    s = i as usize;
                }
                SEL.set(s);
                SCROLL.set(SCROLL.get().min(s).max((s + 1).saturating_sub(ROWS)));
                InvalidateRect(hw, null(), 0);
            }
        }
        WM_CHAR => {
            let c = wp as u32;
            if c == 27 {
                if CTX.with_borrow(|c| c.is_some()) {
                    CTX.set(None);
                } else if PASS.with_borrow(|p| p.is_some()) {
                    PASS.set(None);
                } else if k == Kind::Start && QUERY.with_borrow(|q| !q.is_empty()) {
                    QUERY.set(String::new()); // Esc clears the search first, the next one closes
                    FILT_GEN.fetch_add(1, Relaxed);
                    SCROLL.set(0);
                    SEL.set(0);
                } else {
                    close();
                    return 0;
                }
            } else if k == Kind::Wifi && PASS.with_borrow(|p| p.is_some()) {
                if c == 13 {
                    if let Some((i, p)) = PASS.take() {
                        NETS.with_borrow(|n| wifi_join(&n[i], &p));
                    }
                } else if let Some(p) = PASS.with_borrow_mut(|p| p.as_mut().map(|p| &mut p.1 as *mut String)) {
                    let p = &mut *p;
                    if c == 8 {
                        p.pop();
                    } else if let Some(ch) = char::from_u32(c).filter(|_| c >= 32) {
                        p.push(ch);
                    }
                }
            } else if k == Kind::Start {
                if !BOX.replace(true) {
                    CARET.set(true);
                }
                SetTimer(hw, 12, 530, None); // typing (or a click) re-arms the caret, which is showing while a key is hit
                CARET.set(true);
                if c == 13 {
                    if activate(SEL.get()) {
                        close();
                        return 0;
                    }
                } else {
                    QUERY.with_borrow_mut(|q| {
                        let all = SELALL.replace(false);
                        if c == 1 {
                            SELALL.set(!q.is_empty()); // Ctrl+A
                        } else if c == 127 {
                            // Ctrl+Backspace: the last word
                            if all { q.clear() } else { let t = q.trim_end().len(); q.truncate(q[..t].rfind(' ').map_or(0, |i| i + 1)); }
                        } else if c == 8 {
                            if all { q.clear() } else { q.pop(); }
                        } else if let Some(ch) = char::from_u32(c).filter(|_| c >= 32) {
                            if all { q.clear() }
                            q.push(ch);
                        }
                    });
                    FILT_GEN.fetch_add(1, Relaxed); // the cached match list is for the old text
                    SCROLL.set(0);
                    SEL.set(0);
                    find_loose_exes(hw);
                }
            }
            InvalidateRect(hw, null(), 0);
        }
        _ => return DefWindowProcW(hw, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tile_glide_tests {
    #[test]
    fn glides_reach_their_place() {
        let mut x = 0.0;
        for _ in 0..10 {
            x = super::glide(x, 100.0, 16.0);
        }
        assert!(x > 85.0 && x < 100.0, "{x}");
        assert_eq!(super::glide(0.0, 100.0, 500.0), 100.0); // the panel just opened: no glide
    }
}

#[cfg(test)]
mod tests {
    use super::{flip_layout, score, init, is_open, toggle, close_now, Kind, FLY, FH, r, sc, size, day_num, day_lunar, CAL_H, CAL_ROW, GetModuleHandleW, SetProcessDPIAware, null, null_mut, DestroyWindow, IsWindow};

    #[test]
    fn layout_flip_both_ways() {
        assert_eq!(flip_layout("сркщьу"), "chrome");
        assert_eq!(flip_layout("ntktuhfv"), "телеграм");
        assert_eq!(flip_layout("vs code"), "мы сщву");
    }

    /// The Win button always opens Start: a press right after a close is not dropped, and a state left saying "open" with no
    /// window behind it (CreateWindowExW failed) does not turn the button into a close-only no-op.
    #[test]
    fn win_button_always_opens_start() {
        unsafe {
            SetProcessDPIAware();
            init(GetModuleHandleW(null()));
            toggle(Kind::Start);
            assert!(is_open(Kind::Start), "the first press opens Start");
            toggle(Kind::Start);
            assert!(!is_open(Kind::Start), "the second press closes it");
            toggle(Kind::Start);
            assert!(is_open(Kind::Start), "a press right after the close opens it again");
            let live = FH.get();
            assert!(!live.is_null() && IsWindow(live) != 0);
            DestroyWindow(live);
            close_now();
            // the window is gone but the state still says "open" (what a failed creation or a kill behind our back leaves)
            FLY.set(Some(Kind::Start));
            FH.set(null_mut());
            toggle(Kind::Start);
            assert!(is_open(Kind::Start) && IsWindow(FH.get()) != 0, "the press opens a real panel");
            close_now();
        }
    }

    /// The calendar's number and lunar rects must stay inside the cell they are handed. The cell is already scaled (r()
    /// made it), so a second pass through r() scaled it twice: invisible at 100 %, the whole month pushed off the panel
    /// and the numbers into the notifications at 125 % and 150 %, which is what a Win11 laptop at 125 % showed.
    #[test]
    fn the_day_rects_offset_a_scaled_cell_once() {
        let prev = crate::SCALE.get();
        crate::SCALE.set(1.5);
        let cell = r(18, 84, 60, 124); // exactly what cell_of hands the painter
        let (num, lunar) = (day_num(cell, true), day_lunar(cell));
        crate::SCALE.set(prev);
        assert_eq!((num.left, num.right), (cell.left, cell.right));
        assert_eq!(num.top, cell.top + 4);
        assert_eq!((lunar.left, lunar.right), (cell.left - 3, cell.right + 3));
        assert!(
            num.bottom <= cell.bottom && lunar.bottom <= cell.bottom,
            "cell {},{},{},{} num bottom {} lunar bottom {}",
            cell.left,
            cell.top,
            cell.right,
            cell.bottom,
            num.bottom,
            lunar.bottom
        );
        let whole = day_num(cell, false); // no lunar line: the number owns the whole cell
        assert_eq!((whole.left, whole.top, whole.right, whole.bottom), (cell.left, cell.top, cell.right, cell.bottom));

        // the real grid: December 2026 starts on a Tuesday and needs five rows, every cell and its two lines inside the panel
        crate::SCALE.set(1.5);
        let (pw, cal_h, step) = (sc(size(Kind::Cal).0), sc(CAL_H), sc(22));
        let mut cells = vec![];
        for d in 0..31 {
            let (col, row) = ((1 + d) % 7, (1 + d) / 7);
            cells.push(r(18 + 42 * col, 84 + CAL_ROW * row, 60 + 42 * col, 84 + CAL_ROW * row + 40));
        }
        let mut nums = vec![];
        for cell in cells {
            nums.push((cell, day_num(cell, true), day_lunar(cell)));
        }
        crate::SCALE.set(prev);
        for (cell, num, lunar) in nums {
            assert!(cell.left >= 0 && cell.right <= pw && cell.bottom <= cal_h, "cell {},{},{}", cell.left, cell.top, cell.bottom);
            assert!(num.left == cell.left && num.right == cell.right, "the number stays in its column");
            assert_eq!(num.bottom, cell.top + step);
            assert!(lunar.bottom <= cell.bottom, "the lunar line stays in its row");
        }
    }

    #[test]
    fn ranking() {
        assert_eq!(score("visual studio code", "vis"), Some(0));
        assert_eq!(score("visual studio code", "cod"), Some(1));
        assert_eq!(score("visual studio code", "vsc"), Some(2));
        assert_eq!(score("calculator", "cul"), Some(3));
        assert_eq!(score("calculator", "xyz"), None);
        assert_eq!(score("calculator", ""), None);
        assert_eq!(score("v", "v"), Some(0)); // one-letter initials do not count, the prefix does
    }
}

#[cfg(test)]
mod tile_tests {
    use super::*;

    #[test]
    fn saved_order_survives_junk_and_moves() {
        assert_eq!(parse_order(""), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(parse_order("2 2 99 x 0"), [2, 0, 1, 3, 4, 5, 6, 7, 8]);
        let o = parse_order("");
        assert_eq!(moved(o, 0, 2), [1, 2, 0, 3, 4, 5, 6, 7, 8]);
        assert_eq!(moved(o, 8, 0), [8, 0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(moved(o, 4, 4), o);
    }
}
