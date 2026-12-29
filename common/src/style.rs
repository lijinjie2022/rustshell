// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! The UI style shared by the RustShell programs: %ProgramData%\RustShell\style.txt holds its name (the topbar gear menu writes it).
//! Programs re-read it at most once a second and repaint at once on the broadcast `set_style` sends (`msg()`).
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Normal,
    Terminal, // monospace, green on black, square corners
    Dock,     // the bar is a floating pill in the middle
    Tiling,   // a thin status strip at the top, windows side by side
    Road,     // "White road": light ivory, faint triangles in the background
    Ruby,     // deep ruby, a smooth glossy gradient
    Aurora,   // polar night: deep navy-teal with a mint accent and a cold gradient
    Mist,     // morning mist: cool light grey-blue with slate text and a soft gradient
    Win98,    // BETA: classic grey, navy accent, square corners, Tahoma
    Win7,     // BETA: Aero-like glass blue
    Gnome,    // GNOME / Adwaita: flat dark graphite, one blue accent, no gloss
    Ubuntu,   // Ubuntu / Yaru: aubergine panel, Ubuntu orange accent
    Kde,      // KDE Plasma / Breeze: dark slate panel, Breeze blue accent, hairline separators
    KdeLight, // KDE Plasma / Breeze (light): Breeze paper panel, the same blue accent
    Macos,    // macOS Sonoma: vibrancy grey menu bar, Apple system blue, one hairline on the free edge
    MacosDark, // macOS Sonoma in dark mode
    Auto,     // follows Windows: its light/dark choice and its accent colour, surfaces in the Mac layout
}

pub const ALL: [Style; 17] = [Style::Normal, Style::Terminal, Style::Dock, Style::Tiling, Style::Road, Style::Ruby, Style::Aurora, Style::Mist, Style::Win98, Style::Win7, Style::Gnome, Style::Ubuntu, Style::Kde, Style::KdeLight, Style::Macos, Style::MacosDark, Style::Auto];

impl Style {
    pub fn name(self) -> &'static str {
        match self {
            Style::Normal => "normal",
            Style::Terminal => "terminal",
            Style::Dock => "dock",
            Style::Tiling => "tiling",
            Style::Road => "road",
            Style::Ruby => "ruby",
            Style::Aurora => "aurora",
            Style::Mist => "mist",
            Style::Win98 => "win98",
            Style::Win7 => "win7",
            Style::Gnome => "gnome",
            Style::Ubuntu => "ubuntu",
            Style::Kde => "kde",
            Style::KdeLight => "kde-light",
            Style::Macos => "macos",
            Style::MacosDark => "macos-dark",
            Style::Auto => "auto",
        }
    }
    /// Unknown or empty text (a hand edit, a template line that lost its style) is the normal style.
    pub fn parse(s: &str) -> Style {
        ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(s.trim())).unwrap_or(Style::Normal)
    }
    /// The style a machine without a style.txt starts in: macOS, the look RustShell ships as its own.
    pub const DEFAULT: Style = Style::Macos;
    /// Square corners everywhere.
    // only the terminal keeps the monospace, square look; tiling uses the same sans and rounded shapes as the rest
    pub fn square(self) -> bool {
        matches!(self, Style::Terminal | Style::Win98)
    }
    /// Still unfinished: the menu marks it with a red BETA.
    pub fn beta(self) -> bool {
        matches!(self, Style::Win98 | Style::Win7)
    }
    pub fn mono(self) -> bool {
        self == Style::Terminal
    }
    /// Dark text on a light background. The Auto style asks Windows which one it is in.
    pub fn light(self) -> bool {
        match self {
            Style::Auto => system_light(),
            _ => matches!(self, Style::Road | Style::Mist | Style::Win98 | Style::KdeLight | Style::Macos),
        }
    }
    /// The macOS family: the vibrancy bar, the dock, the in-bar menu row. Auto belongs to it, only its shades come from Windows.
    pub fn mac_like(self) -> bool {
        matches!(self, Style::Macos | Style::MacosDark | Style::Auto)
    }
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";

fn reg_dword(key: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let k: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
    let n: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let (mut v, mut sz) = (0u32, 4u32);
    let rc = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut sz) };
    (rc == 0).then_some(v)
}

static SYS_LIGHT: AtomicU8 = AtomicU8::new(1);
static SYS_ACCENT: AtomicU32 = AtomicU32::new(0);
static SYS_AT: AtomicU64 = AtomicU64::new(0);

/// Windows' own light choice (AppsUseLightTheme; 0 = dark) and its accent colour as a COLORREF (AccentColorMenu holds it in
/// its low 24 bits, ABGR). Re-read once a second, so a theme switch in Windows shows up without any broadcast.
fn system_colors() -> (bool, u32) {
    if now_ms().saturating_sub(SYS_AT.load(Relaxed)) > 1000 {
        let light = reg_dword(PERSONALIZE, "AppsUseLightTheme").map_or(true, |v| v != 0);
        let accent = reg_dword(ACCENT, "AccentColorMenu").map_or(0, |v| v & 0x00FF_FFFF);
        SYS_LIGHT.store(light as u8, Relaxed);
        SYS_ACCENT.store(if accent == 0 { rgb(0, 120, 215) } else { accent }, Relaxed);
        SYS_AT.store(now_ms(), Relaxed);
    }
    (SYS_LIGHT.load(Relaxed) == 1, SYS_ACCENT.load(Relaxed))
}

fn system_light() -> bool {
    system_colors().0
}

/// Windows' surfaces in the Mac layout: Mica-ish paper when Windows is light, the dark sheet when it is not, one accent --
/// the user's own, so a RustShell window and a Windows window carry the same highlight.
fn system_pal_of(light: bool, accent: u32) -> Pal {
    if light {
        Pal { bg: rgb(243, 243, 243), line: rgb(224, 224, 224), hover: rgb(234, 234, 234), active: rgb(221, 221, 221), accent, text: rgb(26, 26, 26), dim: rgb(118, 118, 118) }
    } else {
        Pal { bg: rgb(32, 32, 32), line: rgb(58, 58, 58), hover: rgb(44, 44, 44), active: rgb(54, 54, 54), accent, text: rgb(245, 245, 245), dim: rgb(148, 148, 148) }
    }
}

fn system_pal() -> &'static Pal {
    let key = system_colors();
    static CACHE: std::sync::Mutex<Option<((bool, u32), &'static Pal)>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((k, p)) = *c {
        if k == key {
            return p;
        }
    }
    let p: &'static Pal = Box::leak(Box::new(system_pal_of(key.0, key.1)));
    *c = Some((key, p));
    p
}

static CUR: AtomicU8 = AtomicU8::new(u8::MAX); // index into ALL; MAX = not read yet
static READ_AT: AtomicU64 = AtomicU64::new(0); // when the file was last read, ms since the epoch

fn file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("style.txt"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn store(s: Style) {
    CUR.store(ALL.iter().position(|&v| v == s).unwrap_or(0) as u8, Relaxed);
    READ_AT.store(now_ms(), Relaxed);
}

/// Reads the file again now (on the "style changed" broadcast).
pub fn reload() {
    crate::reload_lang(); // the same broadcast also announces a language switch
    // RUSTSHELL_STYLE overrides the file for this process only (to look at a style without switching every window)
    let name = std::env::var("RUSTSHELL_STYLE").ok().or_else(|| file().and_then(|f| std::fs::read_to_string(f).ok()));
    store(name.as_deref().map_or(Style::DEFAULT, Style::parse));
}

/// The current style. The file is read again at most once a second, so a program that missed the broadcast still follows.
pub fn style() -> Style {
    if CUR.load(Relaxed) == u8::MAX || now_ms().saturating_sub(READ_AT.load(Relaxed)) > 1000 {
        reload();
    }
    ALL[CUR.load(Relaxed) as usize % ALL.len()]
}

/// Switches this process, writes the choice and tells the other RustShell windows to repaint in it.
pub fn set_style(s: Style) {
    store(s);
    if let Some(f) = file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, s.name());
    }
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
}

fn autohide_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("autohide.txt"))
}

/// The bar hides when the pointer is away and comes back at the screen edge (off unless the file says 1). Re-read once a second.
pub fn autohide() -> bool {
    if now_ms().saturating_sub(HIDE_AT.load(Relaxed)) > 1000 {
        HIDE.store(autohide_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.trim() == "1") as u8, Relaxed);
        HIDE_AT.store(now_ms(), Relaxed);
    }
    HIDE.load(Relaxed) == 1
}

static HIDE: AtomicU8 = AtomicU8::new(0);
static HIDE_AT: AtomicU64 = AtomicU64::new(0);

pub fn set_autohide(on: bool) {
    HIDE.store(on as u8, Relaxed);
    HIDE_AT.store(now_ms(), Relaxed);
    if let Some(f) = autohide_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

fn left_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("align-left.txt"))
}

static LEFT: AtomicU8 = AtomicU8::new(1);
static LEFT_AT: AtomicU64 = AtomicU64::new(0);

/// Start and the pinned apps sit at the bar's left end, like Windows 10 (on unless the file says 0). Re-read once a second.
pub fn align_left() -> bool {
    if now_ms().saturating_sub(LEFT_AT.load(Relaxed)) > 1000 {
        LEFT.store(on_unless_zero(left_file()) as u8, Relaxed);
        LEFT_AT.store(now_ms(), Relaxed);
    }
    LEFT.load(Relaxed) == 1
}

pub fn set_align_left(on: bool) {
    LEFT.store(on as u8, Relaxed);
    LEFT_AT.store(now_ms(), Relaxed);
    if let Some(f) = left_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

fn mods_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("mods-allow-elevated.txt"))
}

static MODS_ELEV: AtomicU8 = AtomicU8::new(1);
static MODS_ELEV_AT: AtomicU64 = AtomicU64::new(0);

/// Load mods (hotkeys, commands, scripts) even when the process runs elevated. On unless the file says 0: the shell this
/// ships as runs on machines whose UAC is off, where every process is elevated and the rule below would silently drop every
/// mod. A card with admin rights running a file the user can write is what that rule guards against, so a machine that does
/// keep UAC on can turn it back off. Re-read once a second.
pub fn mods_allow_elevated() -> bool {
    if now_ms().saturating_sub(MODS_ELEV_AT.load(Relaxed)) > 1000 {
        MODS_ELEV.store(on_unless_zero(mods_file()) as u8, Relaxed);
        MODS_ELEV_AT.store(now_ms(), Relaxed);
    }
    MODS_ELEV.load(Relaxed) == 1
}

pub fn set_mods_allow_elevated(on: bool) {
    MODS_ELEV.store(on as u8, Relaxed);
    MODS_ELEV_AT.store(now_ms(), Relaxed);
    if let Some(f) = mods_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

fn start_left_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("start-left.txt"))
}

static START_LEFT: AtomicU8 = AtomicU8::new(1);
static START_LEFT_AT: AtomicU64 = AtomicU64::new(0);

/// Start (Windows) button sits at the bar's far left end next to the gear, even when app buttons stay centered (on unless\n/// the file says 0). Re-read once a second.
pub fn start_left() -> bool {
    if now_ms().saturating_sub(START_LEFT_AT.load(Relaxed)) > 1000 {
        START_LEFT.store(on_unless_zero(start_left_file()) as u8, Relaxed);
        START_LEFT_AT.store(now_ms(), Relaxed);
    }
    START_LEFT.load(Relaxed) == 1
}

pub fn set_start_left(on: bool) {
    START_LEFT.store(on as u8, Relaxed);
    START_LEFT_AT.store(now_ms(), Relaxed);
    if let Some(f) = start_left_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

/// Which screen edge the topbar sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Bottom,
    Top,
    Left,
    Right,
}

impl Side {
    pub fn parse(s: &str) -> Side {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Side::Top,
            "left" => Side::Left,
            "right" => Side::Right,
            _ => Side::Bottom,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Side::Bottom => "bottom",
            Side::Top => "top",
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

fn side_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("side.txt"))
}

static SIDE: AtomicU8 = AtomicU8::new(3); // Side::Top, see SIDE_DEFAULT
static SIDE_AT: AtomicU64 = AtomicU64::new(0);

fn side_code(s: Side) -> u8 {
    match s {
        Side::Bottom => 0,
        Side::Left => 1,
        Side::Right => 2,
        Side::Top => 3,
    }
}

/// The edge the bar ships on: the top one, as a Mac's menu bar and as this shell is tuned to look. A machine whose
/// %ProgramData%\RustShell\side.txt names another edge gets that one. Re-read once a second.
pub const SIDE_DEFAULT: Side = Side::Top;

/// The bar's edge (SIDE_DEFAULT unless %ProgramData%\RustShell\side.txt names another edge). Re-read once a second.
pub fn side() -> Side {
    if now_ms().saturating_sub(SIDE_AT.load(Relaxed)) > 1000 {
        let s = side_file().and_then(|f| std::fs::read_to_string(f).ok()).map_or(SIDE_DEFAULT, |s| Side::parse(&s));
        SIDE.store(side_code(s), Relaxed);
        SIDE_AT.store(now_ms(), Relaxed);
    }
    match SIDE.load(Relaxed) {
        1 => Side::Left,
        2 => Side::Right,
        3 => Side::Top,
        _ => Side::Bottom,
    }
}

pub fn set_side(s: Side) {
    SIDE.store(side_code(s), Relaxed);
    SIDE_AT.store(now_ms(), Relaxed);
    if let Some(f) = side_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, s.name());
    }
}

/// The broadcast message a window gets when the style changed: call `reload()` and repaint.
pub fn msg() -> u32 {
    static M: AtomicU32 = AtomicU32::new(0);
    match M.load(Relaxed) {
        0 => {
            let n: Vec<u16> = "RustShellStyleChanged\0".encode_utf16().collect();
            let m = unsafe { RegisterWindowMessageW(n.as_ptr()) };
            M.store(m, Relaxed);
            m
        }
        m => m,
    }
}

/// Colours of one style, as COLORREF (0x00BBGGRR) like GDI wants them.
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: u32,
    pub line: u32,
    pub hover: u32,
    pub active: u32,
    pub accent: u32,
    pub text: u32,
    pub dim: u32,
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// In the order of `ALL`. Neutral, low-contrast surfaces and one restrained accent (the look of macOS / modern fintech apps).
pub const PALS: [Pal; 17] = [
    // normal: graphite with the Apple system blue
    Pal { bg: rgb(22, 22, 24), line: rgb(46, 46, 50), hover: rgb(36, 36, 40), active: rgb(44, 44, 49), accent: rgb(10, 132, 255), text: rgb(245, 245, 247), dim: rgb(142, 142, 147) },
    // terminal: green on black
    Pal { bg: rgb(8, 11, 9), line: rgb(30, 48, 35), hover: rgb(16, 28, 20), active: rgb(22, 38, 27), accent: rgb(74, 222, 128), text: rgb(204, 232, 212), dim: rgb(98, 132, 108) },
    // dock: midnight ink with indigo
    Pal { bg: rgb(17, 18, 25), line: rgb(40, 42, 56), hover: rgb(29, 31, 42), active: rgb(37, 40, 54), accent: rgb(124, 134, 255), text: rgb(240, 241, 246), dim: rgb(138, 142, 160) },
    // tiling: dark with amber
    Pal { bg: rgb(16, 17, 20), line: rgb(38, 40, 46), hover: rgb(27, 29, 34), active: rgb(35, 37, 43), accent: rgb(245, 182, 82), text: rgb(224, 226, 231), dim: rgb(120, 125, 138) },
    // white road: warm ivory with gold
    Pal { bg: rgb(247, 245, 240), line: rgb(226, 220, 207), hover: rgb(238, 233, 222), active: rgb(232, 225, 210), accent: rgb(176, 134, 52), text: rgb(28, 26, 22), dim: rgb(124, 117, 104) },
    // ruby: deep garnet surfaces, a bright ruby accent, warm rose-white text
    Pal { bg: rgb(26, 7, 13), line: rgb(72, 22, 36), hover: rgb(46, 13, 24), active: rgb(60, 17, 31), accent: rgb(232, 52, 84), text: rgb(252, 238, 241), dim: rgb(178, 126, 139) },
    // aurora: polar night navy, a cold mint accent, ice-white text
    Pal { bg: rgb(11, 22, 34), line: rgb(30, 50, 71), hover: rgb(20, 38, 58), active: rgb(26, 48, 73), accent: rgb(94, 234, 212), text: rgb(236, 246, 248), dim: rgb(122, 147, 166) },
    // mist: cool paper grey, slate text, one calm blue accent
    Pal { bg: rgb(247, 249, 252), line: rgb(216, 224, 234), hover: rgb(233, 238, 244), active: rgb(221, 229, 239), accent: rgb(37, 99, 235), text: rgb(31, 41, 55), dim: rgb(107, 114, 128) },
    // win98: button-face grey, navy title colour
    Pal { bg: rgb(192, 192, 192), line: rgb(128, 128, 128), hover: rgb(212, 208, 200), active: rgb(160, 160, 160), accent: rgb(0, 0, 128), text: rgb(0, 0, 0), dim: rgb(64, 64, 64) },
    // win7: Aero glass blue
    Pal { bg: rgb(31, 58, 96), line: rgb(72, 108, 154), hover: rgb(58, 92, 138), active: rgb(74, 112, 160), accent: rgb(120, 190, 255), text: rgb(255, 255, 255), dim: rgb(176, 198, 226) },
    // gnome: Adwaita dark graphite, GNOME blue, white text
    Pal { bg: rgb(36, 36, 36), line: rgb(59, 59, 59), hover: rgb(58, 58, 58), active: rgb(69, 69, 69), accent: rgb(53, 132, 228), text: rgb(255, 255, 255), dim: rgb(184, 184, 184) },
    // ubuntu: Yaru aubergine panel, Ubuntu orange, white text
    Pal { bg: rgb(44, 0, 30), line: rgb(74, 36, 56), hover: rgb(61, 27, 46), active: rgb(76, 36, 56), accent: rgb(233, 84, 32), text: rgb(255, 255, 255), dim: rgb(201, 174, 190) },
    // kde: Breeze dark slate (view background #2a2e32), Breeze blue #3daee9, light grey text
    Pal { bg: rgb(42, 46, 50), line: rgb(66, 72, 78), hover: rgb(58, 64, 70), active: rgb(70, 77, 84), accent: rgb(61, 174, 233), text: rgb(239, 240, 241), dim: rgb(160, 168, 176) },
    // kde-light: Breeze light (widget background #eff0f1, #232629 text), the same Breeze blue #3daee9
    Pal { bg: rgb(239, 240, 241), line: rgb(201, 206, 211), hover: rgb(227, 230, 233), active: rgb(214, 219, 223), accent: rgb(61, 174, 233), text: rgb(35, 38, 41), dim: rgb(123, 134, 140) },
    // macos: the light menu bar (translucent grey over the wallpaper), #1d1d1f ink, Apple system blue #007aff, #86868b secondary
    Pal { bg: rgb(246, 246, 248), line: rgb(212, 212, 219), hover: rgb(233, 233, 238), active: rgb(222, 222, 229), accent: rgb(0, 122, 255), text: rgb(29, 29, 31), dim: rgb(134, 134, 139) },
    // macos-dark: the same bar in dark mode, #0a84ff accent, #98989d secondary
    Pal { bg: rgb(30, 30, 32), line: rgb(58, 58, 60), hover: rgb(44, 44, 46), active: rgb(54, 54, 58), accent: rgb(10, 132, 255), text: rgb(245, 245, 247), dim: rgb(152, 152, 157) },
    // auto: a placeholder -- the colours come from Windows itself (system_pal), 1:16 dark is what an unreachable registry falls back to
    Pal { bg: rgb(32, 32, 32), line: rgb(58, 58, 58), hover: rgb(44, 44, 44), active: rgb(54, 54, 54), accent: rgb(0, 120, 215), text: rgb(245, 245, 245), dim: rgb(148, 148, 148) },
];

/// Status colours shared by every style (Apple's dark-mode system green, yellow, red).
pub const GOOD: u32 = rgb(48, 209, 88);
pub const WARN: u32 = rgb(255, 214, 10);
pub const BAD: u32 = rgb(255, 69, 58);

pub fn pal() -> &'static Pal {
    let cur = style();
    let base: &'static Pal = if cur == Style::Auto { system_pal() } else { &PALS[ALL.iter().position(|&s| s == cur).unwrap_or(0)] };
    let Some(o) = custom_colors() else { return base };
    // one leaked copy per (style, overrides): a handful at most, and pal() has to hand out a reference
    static CACHE: std::sync::Mutex<Vec<(usize, [u32; 7], &'static Pal)>> = std::sync::Mutex::new(Vec::new());
    let key = base as *const Pal as usize;
    let mut v = CACHE.lock().unwrap();
    if let Some(e) = v.iter().find(|e| e.0 == key && e.1 == o) {
        return e.2;
    }
    let p: &'static Pal = Box::leak(Box::new(custom_pal(base, o)));
    v.push((key, o, p));
    p
}

/// The style's palette with the user's colours on top. Lines, hover and pressed colours that were not set follow the
/// background and text colours, so changing just the background still gives a consistent bar.
fn custom_pal(base: &Pal, o: [u32; 7]) -> Pal {
    let get = |i: usize, d: u32| if o[i] == u32::MAX { d } else { o[i] };
    let bg = get(0, base.bg);
    let text = get(5, base.text);
    let derive = o[0] != u32::MAX || o[5] != u32::MAX;
    Pal {
        bg,
        line: get(1, if derive { mix(bg, text, 0.12) } else { base.line }),
        hover: get(2, if derive { mix(bg, text, 0.07) } else { base.hover }),
        active: get(3, if derive { mix(bg, text, 0.12) } else { base.active }),
        accent: get(4, base.accent),
        text,
        dim: get(6, if derive { mix(bg, text, 0.55) } else { base.dim }),
    }
}

/// Names of the colours the user can set, in the order of `Pal`'s fields (bg, line, hover, active, accent, text, dim).
pub const COLOR_NAMES: [&str; 7] = ["bg", "line", "hover", "active", "accent", "text", "dim"];

fn colors_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("colors.txt"))
}

static COLORS: std::sync::Mutex<[u32; 7]> = std::sync::Mutex::new([u32::MAX; 7]); // COLORREF, u32::MAX = the style's own
static COLORS_AT: AtomicU64 = AtomicU64::new(0);

fn read_colors() -> [u32; 7] {
    parse_colors(&colors_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
}

/// `bg=RRGGBB` pairs, one per line or separated by `;` (colors.txt and the templates); unknown names and junk are skipped.
fn parse_colors(text: &str) -> [u32; 7] {
    let mut o = [u32::MAX; 7];
    for l in text.split(['\n', ';']) {
        if let Some((k, v)) = l.split_once('=') {
            if let (Some(i), Ok(v)) = (COLOR_NAMES.iter().position(|n| *n == k.trim()), u32::from_str_radix(v.trim(), 16)) {
                if v <= 0xFFFFFF { o[i] = rgb((v >> 16) as u8, (v >> 8) as u8, v as u8); }
            }
        }
    }
    o
}

fn colors_text(c: &[u32; 7], sep: &str) -> String {
    c.iter().enumerate().filter(|(_, v)| **v != u32::MAX).map(|(i, v)| format!("{}={:02X}{:02X}{:02X}{sep}", COLOR_NAMES[i], v & 255, (v >> 8) & 255, (v >> 16) & 255)).collect()
}

/// The user's colours (one per `COLOR_NAMES`, u32::MAX = not set), None when none is set. Re-read once a second.
pub fn custom_colors() -> Option<[u32; 7]> {
    let mut c = COLORS.lock().unwrap();
    if now_ms().saturating_sub(COLORS_AT.load(Relaxed)) > 1000 {
        *c = read_colors();
        COLORS_AT.store(now_ms(), Relaxed);
    }
    c.iter().any(|v| *v != u32::MAX).then_some(*c)
}

/// Sets colour `i` (COLORREF; None = back to the style's own) and tells the other RustShell windows to repaint.
pub fn set_custom_color(i: usize, c: Option<u32>) {
    let mut cur = read_colors();
    cur[i] = c.unwrap_or(u32::MAX);
    save_colors(cur);
}

/// Back to the shipped look: no colours of the user's own and the bar at its default opacity.
pub fn reset_custom() {
    save_colors([u32::MAX; 7]);
    set_bar_opacity(OPACITY_DEFAULT);
}

fn save_colors(c: [u32; 7]) {
    let text = colors_text(&c, "\n");
    if let Some(f) = colors_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = if text.is_empty() { std::fs::remove_file(f) } else { std::fs::write(f, text) };
    }
    *COLORS.lock().unwrap() = c;
    COLORS_AT.store(now_ms(), Relaxed);
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
}

fn opacity_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("bar-opacity.txt"))
}

static OPACITY: AtomicU8 = AtomicU8::new(OPACITY_DEFAULT);
static OPACITY_AT: AtomicU64 = AtomicU64::new(0);

/// What a machine without a bar-opacity.txt gets: the bar at 70 %, the see-through look RustShell ships as its own since the
/// frame learned to keep its icons solid (a plate below that and small labels stop reading).
pub const OPACITY_DEFAULT: u8 = 70;

/// How opaque the topbar is, percent (30..=100). Re-read once a second.
pub fn bar_opacity() -> u8 {
    if now_ms().saturating_sub(OPACITY_AT.load(Relaxed)) > 1000 {
        let v = opacity_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<u8>().ok()).map_or(OPACITY_DEFAULT, |v| v.clamp(30, 100));
        OPACITY.store(v, Relaxed);
        OPACITY_AT.store(now_ms(), Relaxed);
    }
    OPACITY.load(Relaxed)
}

pub fn set_bar_opacity(v: u8) {
    let v = v.clamp(30, 100);
    OPACITY.store(v, Relaxed);
    OPACITY_AT.store(now_ms(), Relaxed);
    if let Some(f) = opacity_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, v.to_string());
    }
}

/// A saved look (a "template"): the style, the user's colours and the bar's opacity. One per line of
/// %ProgramData%\RustShell\themes.txt: `name<TAB>style<TAB>opacity<TAB>bg=RRGGBB;text=RRGGBB;`.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    pub style: Style,
    pub colors: [u32; 7],
    pub opacity: u8,
}

impl Theme {
    fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}", self.name.replace(['\t', '\r', '\n'], " "), self.style.name(), self.opacity, colors_text(&self.colors, ";"))
    }
    fn parse(l: &str) -> Option<Theme> {
        let mut f = l.trim_end_matches('\r').splitn(4, '\t');
        let name = f.next().filter(|n| !n.trim().is_empty())?.to_string();
        let style = Style::parse(f.next()?);
        let opacity = f.next()?.trim().parse::<u8>().ok()?.clamp(30, 100);
        Some(Theme { name, style, colors: parse_colors(f.next().unwrap_or("")), opacity })
    }
    /// What is on screen now.
    pub fn current(name: &str) -> Theme {
        Theme { name: name.into(), style: style(), colors: read_colors(), opacity: bar_opacity() }
    }
    /// Switches every RustShell window to this look.
    pub fn apply(&self) {
        set_bar_opacity(self.opacity);
        save_colors(self.colors);
        set_style(self.style);
    }
}

fn themes_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("themes.txt"))
}

/// The saved templates, oldest first.
pub fn themes() -> Vec<Theme> {
    themes_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default().lines().filter_map(Theme::parse).collect()
}

pub fn save_themes(t: &[Theme]) {
    if let Some(f) = themes_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, t.iter().map(|t| t.line() + "\n").collect::<String>());
    }
}

/// Everything the gear menu sets, back to how a fresh install looks (the saved templates stay).
pub fn reset_all() {
    set_side(Side::Bottom);
    set_bar_size(1);
    set_icon_size(60);
    set_autohide(false);
    set_align_left(false);
    set_start_left(false);
    set_alttab_per_monitor(false);
    Theme { name: String::new(), style: Style::Normal, colors: [u32::MAX; 7], opacity: 100 }.apply();
}

/// A raised surface (a card, a tile): pure white on the light style, a step up from the background on the dark ones.
pub fn card() -> u32 {
    if style().light() { rgb(255, 255, 255) } else { mix(pal().bg, pal().text, 0.06) }
}

/// Text and glyphs drawn on an accent fill.
pub fn on_accent() -> u32 {
    let s = style();
    if s == Style::Auto {
        // Windows' accent can be anything from pale sand to deep navy: the ink is whichever of the two the fill carries
        let a = pal().accent;
        let lum = (a & 255) as f32 * 0.299 + ((a >> 8) & 255) as f32 * 0.587 + ((a >> 16) & 255) as f32 * 0.114;
        return if lum > 150.0 { rgb(20, 20, 20) } else { rgb(255, 255, 255) };
    }
    if s.light() || s == Style::Ruby { rgb(255, 255, 255) } else { pal().bg }
}

/// `a` moved toward `b` by `t` (0..1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    ch(0) | ch(8) << 8 | ch(16) << 16
}

/// The White road background over `r`: faceted ivory triangles, a few of them traced in gold.
/// Does nothing in the other styles. Needs GDI+ started (GdiplusStartup) by the program.
pub unsafe fn backdrop(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: windows_sys::Win32::Foundation::RECT, scale: f32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let cur_style = style();
    let ruby = cur_style == Style::Ruby;
    let aurora = cur_style == Style::Aurora;
    let mist = cur_style == Style::Mist;
    let linux = matches!(cur_style, Style::Gnome | Style::Ubuntu | Style::Kde | Style::KdeLight);
    let macos = cur_style.mac_like();
    if !cur_style.light() && !ruby && !aurora && !linux && !macos {
        return;
    }
    let mut g: *mut GpGraphics = std::ptr::null_mut();
    if unsafe { GdipCreateFromHDC(dc, &mut g) } != 0 || g.is_null() {
        return;
    }
    let argb = |c: u32, a: f32| ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255);
    if ruby {
        // smooth: a vertical ruby gradient (lighter on top, near-black garnet below) and a soft gloss over the upper third
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(mix(pal().bg, rgb(150, 18, 42), 0.62), 1.0), argb(mix(pal().bg, rgb(0, 0, 0), 0.25), 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            let gh = (h / 3).max(1);
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + gh }, argb(rgb(255, 255, 255), 0.09), argb(rgb(255, 255, 255), 0.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, gh);
            GdipDeleteBrush(br as *mut GpBrush);
            GdipDeleteGraphics(g);
        }
        return;
    }
    if aurora {
        // cold: navy fading into teal night, with a faint mint glow along the upper edge
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(mix(pal().bg, rgb(26, 84, 96), 0.55), 1.0), argb(mix(pal().bg, rgb(0, 0, 0), 0.35), 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            let gh = (h / 2).max(1);
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + gh }, argb(pal().accent, 0.10), argb(pal().accent, 0.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, gh);
            GdipDeleteBrush(br as *mut GpBrush);
            GdipDeleteGraphics(g);
        }
        return;
    }
    if mist {
        // daylight through frosted glass: cool paper that darkens slightly downward, a white sheen on top
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(rgb(252, 254, 255), 1.0), argb(rgb(230, 237, 246), 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            let gh = (h / 3).max(1);
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + gh }, argb(rgb(255, 255, 255), 0.55), argb(rgb(255, 255, 255), 0.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, gh);
            GdipDeleteBrush(br as *mut GpBrush);
            GdipDeleteGraphics(g);
        }
        return;
    }
    if linux {
        // the Linux panels are flat: no gloss and no facets, only a barely-there vertical shade for depth
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let (top, bottom) = match cur_style {
            Style::Gnome => (rgb(44, 44, 44), rgb(28, 28, 28)),
            Style::Ubuntu => (rgb(60, 8, 40), rgb(32, 0, 24)),
            // KDE Breeze: the plasma panel slides from #31363b at the top edge to #232629
            Style::Kde => (rgb(49, 54, 59), rgb(35, 38, 42)),
            // Breeze light: the panel fades from paper white to the widget grey
            Style::KdeLight => (rgb(250, 250, 251), rgb(226, 229, 232)),
            _ => (rgb(49, 54, 59), rgb(35, 38, 42)),
        };
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(top, 1.0), argb(bottom, 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            if matches!(cur_style, Style::Kde | Style::KdeLight) {
                // on the panel's free edge: the top when the bar stands at the bottom of the screen, the bottom when it is at
                // the top; a vertical panel gets it at its top, which reads fine too. Light ink on the dark panel, a faint
                // shade on the light one (a white hairline would not show there)
                let edge = if y <= 0 { y + h - 1 } else { y };
                let mut sb: *mut GpSolidFill = std::ptr::null_mut();
                GdipCreateSolidFill(argb(if cur_style == Style::KdeLight { rgb(0, 0, 0) } else { rgb(255, 255, 255) }, if cur_style == Style::KdeLight { 0.10 } else { 0.07 }), &mut sb);
                GdipFillRectangleI(g, sb as *mut GpBrush, x, edge, w, 1);
                GdipDeleteBrush(sb as *mut GpBrush);
            }
            GdipDeleteGraphics(g);
        }
        return;
    }
    if macos {
        // vibrancy: the menu bar is a frosted pane, so the shade is nearly flat and one hairline marks its free edge
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let day = cur_style.light();
        let (top, bottom) = if day { (rgb(251, 251, 252), rgb(238, 238, 242)) } else { (rgb(48, 48, 50), rgb(26, 26, 28)) };
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(top, 1.0), argb(bottom, 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            // the separator macOS draws under the menu bar: a dark hairline in the day, a light one at night
            let edge = if y <= 0 { y + h - 1 } else { y };
            let mut sb: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(argb(if day { rgb(0, 0, 0) } else { rgb(255, 255, 255) }, if day { 0.11 } else { 0.08 }), &mut sb);
            GdipFillRectangleI(g, sb as *mut GpBrush, x, edge, w, 1);
            GdipDeleteBrush(sb as *mut GpBrush);
            GdipDeleteGraphics(g);
        }
        return;
    }
    let (x0, y0, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let s = 58.0 * scale.max(0.5);
    let (cols, rows) = ((w / s) as i32 + 2, (h / (s * 0.866)) as i32 + 2);
    // a lattice of equilateral-ish triangles; each vertex nudged by a hash so the facets look cut by hand
    let pt = |i: i32, j: i32| {
        let (hx, hy) = (hash(i, j, 1) - 0.5, hash(i, j, 2) - 0.5);
        let off = if j & 1 == 1 { s * 0.5 } else { 0.0 };
        PointF { X: x0 + i as f32 * s - off + hx * s * 0.34, Y: y0 + j as f32 * s * 0.866 + hy * s * 0.3 - s * 0.4 }
    };
    let gold = pal().accent;
    unsafe {
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let mut br: *mut GpSolidFill = std::ptr::null_mut();
        GdipCreateSolidFill(0, &mut br);
        let mut pen: *mut GpPen = std::ptr::null_mut();
        GdipCreatePen1(0, 1.0, UnitPixel, &mut pen);
        for j in 0..rows {
            for i in 0..cols {
                let (a, b, c, d) = if j & 1 == 0 { (pt(i, j), pt(i + 1, j), pt(i, j + 1), pt(i + 1, j + 1)) } else { (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i + 2, j + 1)) };
                for (k, tri) in [[a, b, c], [b, d, c]].iter().enumerate() {
                    let v = hash(i, j, 3 + k as u32);
                    // light from the top left: most facets near white, some a touch warmer or greyer
                    let shade = if v < 0.5 { mix(pal().bg, rgb(255, 255, 255), 0.25 + v) } else { mix(pal().bg, rgb(226, 214, 190), (v - 0.5) * 0.45) };
                    GdipSetSolidFillColor(br, argb(shade, 1.0));
                    GdipFillPolygon(g, br as *mut GpBrush, tri.as_ptr(), 3, FillModeAlternate);
                    // facet edges: a hairline of white; one triangle in nine traced in gold
                    let (edge, wd) = if hash(i, j, 7 + k as u32) > 0.84 { (argb(gold, 0.6), 1.0 * scale) } else { (argb(rgb(255, 255, 255), 0.7), 0.6) };
                    GdipSetPenColor(pen, edge);
                    GdipSetPenWidth(pen, wd);
                    GdipDrawPolygon(g, pen, tri.as_ptr(), 3);
                }
            }
        }
        GdipDeletePen(pen);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeleteGraphics(g);
    }
}

/// 0..1 from a lattice point (stable between paints).
fn hash(i: i32, j: i32, salt: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77) ^ salt.wrapping_mul(0xC2B2_AE3D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

fn font_file(name: &str) -> bool {
    std::env::var_os("WINDIR").is_some_and(|w| PathBuf::from(w).join("Fonts").join(name).is_file())
}

/// The proportional UI font: Windows 11's Segoe UI Variable where it is installed, else Segoe UI.
pub fn sans_face() -> &'static str {
    static F: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    F.get_or_init(|| if font_file("SegUIVar.ttf") { "Segoe UI Variable Text" } else { "Segoe UI" })
}

/// The UI font of the current style.
pub fn ui_face() -> &'static str {
    match style() {
        s if s.mono() => "Consolas",
        Style::Win98 => "Tahoma",
        _ => sans_face(),
    }
}

/// The icon font: Segoe Fluent Icons (Windows 11, same code points) or Segoe MDL2 Assets.
pub fn icon_face() -> &'static str {
    static F: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    F.get_or_init(|| if font_file("SegoeIcons.ttf") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_junk_is_normal() {
        for s in ALL {
            assert_eq!(Style::parse(s.name()), s);
        }
        assert_eq!(Style::parse(" Tiling\r\n"), Style::Tiling);
        assert_eq!(Style::parse(""), Style::Normal);
        assert_eq!(Style::parse("neon"), Style::Normal);
        assert_eq!(PALS.len(), ALL.len());
    }

    #[test]
    fn hash_is_stable_and_in_range() {
        assert_eq!(hash(3, 4, 1), hash(3, 4, 1));
        assert!((0..50).all(|i| (0.0..=1.0).contains(&hash(i, -i, 2))));
        assert_eq!(mix(rgb(0, 0, 0), rgb(200, 100, 50), 0.5), rgb(100, 50, 25));
    }

    #[test]
    fn theme_line_round_trips() {
        let mut c = [u32::MAX; 7];
        c[0] = rgb(1, 2, 3);
        c[4] = rgb(250, 128, 0);
        let t = Theme { name: "Ночь\tтест".into(), style: Style::Ruby, colors: c, opacity: 70 };
        let back = Theme::parse(&t.line()).unwrap();
        assert_eq!(back.name, "Ночь тест");
        assert_eq!((back.style, back.colors, back.opacity), (Style::Ruby, c, 70));
        assert_eq!(Theme::parse("a\tnormal\t5\t").unwrap().opacity, 30);
        assert!(Theme::parse("").is_none() && Theme::parse("x\tnormal").is_none());
        let mut one = [u32::MAX; 7];
        one[0] = rgb(1, 2, 3);
        assert_eq!(parse_colors("bg=010203\nzz=1;text=GG"), one);
    }

    #[test]
    fn side_parses_and_defaults_to_bottom() {
        assert_eq!(Side::parse(" Left
"), Side::Left);
        assert_eq!(Side::parse("right"), Side::Right);
        assert_eq!(Side::parse("TOP"), Side::Top);
        assert_eq!(Side::Top.name(), "top");
        assert_eq!(Side::parse(""), Side::Bottom);
        assert_eq!(Side::parse("unknown"), Side::Bottom);
    }

    #[test]
    fn icon_size_accepts_menu_choices_only() {
        assert_eq!(valid_icon_size(50), Some(50));
        assert_eq!(valid_icon_size(60), Some(60));
        assert_eq!(valid_icon_size(100), Some(100));
        assert_eq!(valid_icon_size(55), None);
        assert_eq!(valid_icon_size(0), None);
    }
}

fn size_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("bar-size.txt"))
}

static SIZE: AtomicU8 = AtomicU8::new(1);
static SIZE_AT: AtomicU64 = AtomicU64::new(0);

/// Height class of the topbar: 0 small, 1 normal (default), 2 large. Re-read once a second.
pub fn bar_size() -> u8 {
    if now_ms().saturating_sub(SIZE_AT.load(Relaxed)) > 1000 {
        let v = size_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<u8>().ok()).filter(|v| *v <= 2).unwrap_or(1);
        SIZE.store(v, Relaxed);
        SIZE_AT.store(now_ms(), Relaxed);
    }
    SIZE.load(Relaxed)
}

pub fn set_bar_size(v: u8) {
    SIZE.store(v.min(2), Relaxed);
    SIZE_AT.store(now_ms(), Relaxed);
    if let Some(f) = size_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, v.min(2).to_string());
    }
}

fn icon_size_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("icon-size.txt"))
}

static ICON_SIZE: AtomicU8 = AtomicU8::new(ICON_SIZE_DEFAULT);
static ICON_SIZE_AT: AtomicU64 = AtomicU64::new(0);

/// What a machine without an icon-size.txt draws icons at: 100 %, the size Windows itself uses.
pub const ICON_SIZE_DEFAULT: u8 = 100;

fn valid_icon_size(v: u8) -> Option<u8> {
    (50..=100).contains(&v).then_some(v).filter(|v| v % 10 == 0)
}

/// Icon size as a percentage of the original: ICON_SIZE_DEFAULT unless the file says another step. Re-read once a second.
pub fn icon_size() -> u8 {
    if now_ms().saturating_sub(ICON_SIZE_AT.load(Relaxed)) > 1000 {
        let v = icon_size_file().and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok()).and_then(valid_icon_size).unwrap_or(ICON_SIZE_DEFAULT);
        ICON_SIZE.store(v, Relaxed);
        ICON_SIZE_AT.store(now_ms(), Relaxed);
    }
    ICON_SIZE.load(Relaxed)
}

pub fn set_icon_size(v: u8) {
    let v = valid_icon_size(v).unwrap_or(ICON_SIZE_DEFAULT);
    ICON_SIZE.store(v, Relaxed);
    ICON_SIZE_AT.store(now_ms(), Relaxed);
    if let Some(f) = icon_size_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, v.to_string());
    }
}

fn mon_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("alttab-monitor.txt"))
}

static MON: AtomicU8 = AtomicU8::new(0);
static MON_AT: AtomicU64 = AtomicU64::new(0);

/// Alt+Tab lists only the windows of the monitor the active window is on (off unless the file says 1). Re-read once a second.
pub fn alttab_per_monitor() -> bool {
    if now_ms().saturating_sub(MON_AT.load(Relaxed)) > 1000 {
        MON.store(mon_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.trim() == "1") as u8, Relaxed);
        MON_AT.store(now_ms(), Relaxed);
    }
    MON.load(Relaxed) == 1
}

pub fn set_alttab_per_monitor(on: bool) {
    MON.store(on as u8, Relaxed);
    MON_AT.store(now_ms(), Relaxed);
    if let Some(f) = mon_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

fn appdata(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join(name))
}

/// A flag that is on unless its file says 0: the magnifications were there before the switch that turns them off.
fn on_unless_zero(f: Option<PathBuf>) -> bool {
    f.and_then(|f| std::fs::read_to_string(f).ok()).is_none_or(|s| s.trim() != "0")
}

fn write_file(f: Option<PathBuf>, text: &str) -> bool {
    f.is_some_and(|f| {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        std::fs::write(f, text).is_ok()
    })
}

/// The hovered Dock icon grows to twice its size (#dock). On unless %ProgramData%\RustShell\dock-magnify.txt says 0.
pub fn dock_magnify() -> bool {
    if now_ms().saturating_sub(DOCK_MAG_AT.load(Relaxed)) > 1000 {
        DOCK_MAG.store(on_unless_zero(mag_file("dock-magnify.txt")) as u8, Relaxed);
        DOCK_MAG_AT.store(now_ms(), Relaxed);
    }
    DOCK_MAG.load(Relaxed) == 1
}

pub fn set_dock_magnify(on: bool) {
    DOCK_MAG.store(on as u8, Relaxed);
    DOCK_MAG_AT.store(now_ms(), Relaxed);
    write_file(mag_file("dock-magnify.txt"), if on { "1" } else { "0" });
}

/// The same for the icons of the desktop. Off unless %ProgramData%\RustShell\desk-magnify.txt says 1.
pub fn desk_magnify() -> bool {
    if now_ms().saturating_sub(DESK_MAG_AT.load(Relaxed)) > 1000 {
        DESK_MAG.store(mag_file("desk-magnify.txt").and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.trim() == "1") as u8, Relaxed);
        DESK_MAG_AT.store(now_ms(), Relaxed);
    }
    DESK_MAG.load(Relaxed) == 1
}

pub fn set_desk_magnify(on: bool) {
    DESK_MAG.store(on as u8, Relaxed);
    DESK_MAG_AT.store(now_ms(), Relaxed);
    write_file(mag_file("desk-magnify.txt"), if on { "1" } else { "0" });
}

/// The soft shadow under icon pictures: the Dock's icons (#dock) and, through the same switch, the desktop's. On unless
/// %ProgramData%\RustShell\dock-icon-shadow.txt says 0: the icons were drawn flat before the switch, and a shadow that a
/// user never asked to lose is the safer default.
pub fn dock_icon_shadow() -> bool {
    if now_ms().saturating_sub(DOCK_SHADOW_AT.load(Relaxed)) > 1000 {
        DOCK_SHADOW.store(on_unless_zero(mag_file("dock-icon-shadow.txt")) as u8, Relaxed);
        DOCK_SHADOW_AT.store(now_ms(), Relaxed);
    }
    DOCK_SHADOW.load(Relaxed) == 1
}

pub fn set_dock_icon_shadow(on: bool) {
    DOCK_SHADOW.store(on as u8, Relaxed);
    DOCK_SHADOW_AT.store(now_ms(), Relaxed);
    write_file(mag_file("dock-icon-shadow.txt"), if on { "1" } else { "0" });
}

/// How dense the desktop icons' shadow is, 0..=255 of black at the darkest point (the Dock's own icons keep their fixed
/// strength: they sit on a dark bar, where another value is not what a desktop asks for). Settings offers the steps.
pub fn icon_shadow_strength() -> u8 {
    if now_ms().saturating_sub(SHADOW_STR_AT.load(Relaxed)) > 1000 {
        let v = mag_file("icon-shadow-strength.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(SHADOW_STR_DEFAULT);
        SHADOW_STR.store(v, Relaxed);
        SHADOW_STR_AT.store(now_ms(), Relaxed);
    }
    SHADOW_STR.load(Relaxed)
}

pub fn set_icon_shadow_strength(v: u8) {
    SHADOW_STR.store(v, Relaxed);
    SHADOW_STR_AT.store(now_ms(), Relaxed);
    write_file(mag_file("icon-shadow-strength.txt"), &v.to_string());
}

pub const SHADOW_STR_DEFAULT: u8 = 160;
/// The strengths Settings offers: faint, the default (a lift off the wallpaper), firm, deep.
pub const SHADOW_STR_STEPS: [u8; 4] = [90, SHADOW_STR_DEFAULT, 200, 255];

fn mag_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join(name))
}

/// How deep the plate behind a chosen desktop icon is, as the alpha `fill_alpha` takes (0: no plate at all).
/// %ProgramData%\RustShell\desk-plate.txt, PLATE_DEFAULT by default (the deepest step): the pale one Windows paints is 36\n/// and reads too faint on a pale wallpaper.
pub fn desk_plate() -> u8 {
    if now_ms().saturating_sub(PLATE_AT.load(Relaxed)) > 1000 {
        let v = mag_file("desk-plate.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(PLATE_DEFAULT); // a value over 255 cannot be an u8 at all
        PLATE.store(v, Relaxed);
        PLATE_AT.store(now_ms(), Relaxed);
    }
    PLATE.load(Relaxed)
}

pub fn set_desk_plate(v: u8) {
    PLATE.store(v, Relaxed);
    PLATE_AT.store(now_ms(), Relaxed);
    write_file(mag_file("desk-plate.txt"), &v.to_string());
}

pub const PLATE_DEFAULT: u8 = 76;
/// The plates the Settings window offers: off, pale (what this had before), the old default, the default (deep).
pub const PLATE_STEPS: [u8; 4] = [0, 36, 52, PLATE_DEFAULT];

/// The family the desktop draws its icon names with. %ProgramData%\RustShell\desk-font.txt, empty by default: the face
/// the rest of the shell uses. Kept as the family's own name (Microsoft YaHei, SimSun…), which resolves in every
/// language, so one value works on a Chinese, Japanese or English Windows alike. Re-read once a second.
pub fn desk_face() -> String {
    if now_ms().saturating_sub(FACE_AT.load(Relaxed)) > 1000 {
        let v = mag_file("desk-font.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_default();
        if let Ok(mut g) = FACE.lock() { *g = Some(v); }
        FACE_AT.store(now_ms(), Relaxed);
    }
    FACE.lock().ok().and_then(|g| g.clone()).unwrap_or_default()
}

pub fn set_desk_face(name: &str) {
    if let Ok(mut g) = FACE.lock() { *g = Some(name.trim().to_string()); }
    FACE_AT.store(now_ms(), Relaxed);
    write_file(mag_file("desk-font.txt"), name.trim());
}

/// The size of the desktop's icon names, in points. %ProgramData%\RustShell\desk-size.txt, 10 by default (13 pixels at
/// 96 dpi: what the desktop has always used).
pub fn desk_pt() -> i32 {
    if now_ms().saturating_sub(PT_AT.load(Relaxed)) > 1000 {
        let v = mag_file("desk-size.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<i32>().ok()).filter(|v| (6..=32).contains(v)).unwrap_or(PT_DEFAULT);
        PT.store(v, Relaxed);
        PT_AT.store(now_ms(), Relaxed);
    }
    PT.load(Relaxed)
}

pub fn set_desk_pt(v: i32) {
    let v = v.clamp(6, 32);
    PT.store(v, Relaxed);
    PT_AT.store(now_ms(), Relaxed);
    write_file(mag_file("desk-size.txt"), &v.to_string());
}

pub const PT_DEFAULT: i32 = 10;
/// The sizes the Settings window offers, in points.
pub const PT_STEPS: [i32; 7] = [8, 9, 10, 11, 12, 14, 16];

/// The size of the bar's own menu titles (File / Edit / ...) and of the menus they open, in points. 0 - the default - means
/// "as large as the system's own menu font", which is what this kind of bar follows on a Mac; anything else pins it.
/// %ProgramData%\RustShell\menu-size.txt.
pub fn menu_pt() -> i32 {
    if now_ms().saturating_sub(MENU_AT.load(Relaxed)) > 1000 {
        let v = mag_file("menu-size.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<i32>().ok()).filter(|v| (0..=20).contains(v)).unwrap_or(MENU_DEFAULT);
        MENU.store(v, Relaxed);
        MENU_AT.store(now_ms(), Relaxed);
    }
    MENU.load(Relaxed)
}

pub fn set_menu_pt(v: i32) {
    let v = v.clamp(0, 20);
    MENU.store(v, Relaxed);
    MENU_AT.store(now_ms(), Relaxed);
    write_file(mag_file("menu-size.txt"), &v.to_string());
}

/// The menu font size by default: the system's own.
pub const MENU_DEFAULT: i32 = 0;
/// The sizes the Settings window offers, in points; the first, 0, is "跟随系统" (the system's menu font).
pub const MENU_STEPS: [i32; 6] = [0, 9, 10, 11, 12, 14];
/// The families the Settings window offers (the first entry, empty, means "the shell's own face"). English family names
/// on purpose: they resolve on every localized Windows.
pub const FACES: [&str; 9] = ["", "Microsoft YaHei", "DengXian", "SimSun", "SimHei", "KaiTi", "FangSong", "Segoe UI", "Arial"];

static PLATE: AtomicU8 = AtomicU8::new(PLATE_DEFAULT);
static PLATE_AT: AtomicU64 = AtomicU64::new(0);
static FACE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static FACE_AT: AtomicU64 = AtomicU64::new(0);
static PT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(PT_DEFAULT);
static PT_AT: AtomicU64 = AtomicU64::new(0);
static MENU: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(MENU_DEFAULT);
static MENU_AT: AtomicU64 = AtomicU64::new(0);

static DOCK_MAG: AtomicU8 = AtomicU8::new(1);
static DOCK_MAG_AT: AtomicU64 = AtomicU64::new(0);
static DESK_MAG: AtomicU8 = AtomicU8::new(0);
static DESK_MAG_AT: AtomicU64 = AtomicU64::new(0);
static DOCK_SHADOW: AtomicU8 = AtomicU8::new(1);
static DOCK_SHADOW_AT: AtomicU64 = AtomicU64::new(0);
static SHADOW_STR: AtomicU8 = AtomicU8::new(SHADOW_STR_DEFAULT);
static SHADOW_STR_AT: AtomicU64 = AtomicU64::new(0);

static STICK: AtomicU8 = AtomicU8::new(1);
static STICK_AT: AtomicU64 = AtomicU64::new(0);

/// Windows snap to the screen edges and to each other. On unless %APPDATA%\topbar-stick.txt says 0: it is what this shell
/// ships with, and a window that will not snap reads as broken rather than as a choice. Re-read once a second.
pub fn stick() -> bool {
    if now_ms().saturating_sub(STICK_AT.load(Relaxed)) > 1000 {
        STICK.store(on_unless_zero(appdata("topbar-stick.txt")) as u8, Relaxed);
        STICK_AT.store(now_ms(), Relaxed);
    }
    STICK.load(Relaxed) == 1
}

pub fn set_stick(on: bool) {
    STICK.store(on as u8, Relaxed);
    STICK_AT.store(now_ms(), Relaxed);
    write_file(appdata("topbar-stick.txt"), if on { "1" } else { "0" });
}

/// The restart and shut-down buttons of the bar's pill (on unless %APPDATA%\topbar-no-power.txt exists).
pub fn power_buttons() -> bool {
    !appdata("topbar-no-power.txt").is_some_and(|f| f.exists())
}

pub fn set_power_buttons(on: bool) {
    let f = appdata("topbar-no-power.txt");
    if on {
        if let Some(f) = f {
            let _ = std::fs::remove_file(f);
        }
    } else {
        write_file(f, "1");
    }
}

/// A bar on every monitor (on unless %APPDATA%\topbar-primary-only.txt exists).
pub fn bar_per_monitor() -> bool {
    !appdata("topbar-primary-only.txt").is_some_and(|f| f.exists())
}

pub fn set_bar_per_monitor(on: bool) {
    let f = appdata("topbar-primary-only.txt");
    if on {
        if let Some(f) = f {
            let _ = std::fs::remove_file(f);
        }
    } else {
        write_file(f, "1");
    }
}
