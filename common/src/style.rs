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
    pub const DEFAULT: Style = Style::MacosDark;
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
        Pal { bg: rgb(243, 243, 243), line: rgb(224, 224, 224), hover: rgb(234, 234, 234), active: rgb(221, 221, 221), accent, text: rgb(26, 26, 26), dim: rgb(118, 118, 118), icon: rgb(26, 26, 26) }
    } else {
        Pal { bg: rgb(32, 32, 32), line: rgb(58, 58, 58), hover: rgb(44, 44, 44), active: rgb(54, 54, 54), accent, text: rgb(245, 245, 245), dim: rgb(148, 148, 148), icon: rgb(245, 245, 245) }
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

fn max_hide_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("max-hide.txt"))
}

static MHIDE: AtomicU8 = AtomicU8::new(1);
static MHIDE_AT: AtomicU64 = AtomicU64::new(0);

/// A maximized window takes the screen whole and the bar leaves it alone: it is not taken over, so its own caption stays where
/// Windows put it and the restored surface reaches the screen's top edge. On unless the file says 0 — that is what Windows does
/// with an auto-hidden taskbar — and it only means anything while `autohide` is on: a bar that is always on screen still needs
/// its strip, or a maximized window would stand under it. Re-read once a second.
pub fn max_hide() -> bool {
    if now_ms().saturating_sub(MHIDE_AT.load(Relaxed)) > 1000 {
        MHIDE.store(max_hide_file().and_then(|f| std::fs::read_to_string(f).ok()).is_none_or(|s| s.trim() != "0") as u8, Relaxed);
        MHIDE_AT.store(now_ms(), Relaxed);
    }
    MHIDE.load(Relaxed) == 1
}

pub fn set_max_hide(on: bool) {
    MHIDE.store(on as u8, Relaxed);
    MHIDE_AT.store(now_ms(), Relaxed);
    if let Some(f) = max_hide_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

/// Both switches the rule above needs: the bar may leave the screen, and the user asked it to do so for a maximized window.
pub fn max_hide_now() -> bool {
    autohide() && max_hide()
}

fn left_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("align-left.txt"))
}

static LEFT: AtomicU8 = AtomicU8::new(0);
static LEFT_AT: AtomicU64 = AtomicU64::new(0);

/// Start and the pinned apps sit at the bar's left end, like Windows 10 (off unless the file says 1: the shipped look centers
/// the app buttons, the way the Mac it copies does). Re-read once a second.
pub fn align_left() -> bool {
    if now_ms().saturating_sub(LEFT_AT.load(Relaxed)) > 1000 {
        LEFT.store(left_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.trim() == "1") as u8, Relaxed);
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
    /// The glyphs and icons drawn with the text face (the private-use characters the bar draws icons from). Text colour
    /// itself, until the user sets a colour of its own.
    pub icon: u32,
}

/// The glyph colour: the user's own icon colour, else the style's text colour.
pub fn icon_ink() -> u32 {
    pal().icon
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// In the order of `ALL`. Neutral, low-contrast surfaces and one restrained accent (the look of macOS / modern fintech apps).
pub const PALS: [Pal; 17] = [
    // normal: graphite with the Apple system blue
    Pal { bg: rgb(22, 22, 24), line: rgb(46, 46, 50), hover: rgb(36, 36, 40), active: rgb(44, 44, 49), accent: rgb(10, 132, 255), text: rgb(245, 245, 247), dim: rgb(142, 142, 147), icon: rgb(245, 245, 247) },
    // terminal: green on black
    Pal { bg: rgb(8, 11, 9), line: rgb(30, 48, 35), hover: rgb(16, 28, 20), active: rgb(22, 38, 27), accent: rgb(74, 222, 128), text: rgb(204, 232, 212), dim: rgb(98, 132, 108), icon: rgb(204, 232, 212) },
    // dock: midnight ink with indigo
    Pal { bg: rgb(17, 18, 25), line: rgb(40, 42, 56), hover: rgb(29, 31, 42), active: rgb(37, 40, 54), accent: rgb(124, 134, 255), text: rgb(240, 241, 246), dim: rgb(138, 142, 160), icon: rgb(240, 241, 246) },
    // tiling: dark with amber
    Pal { bg: rgb(16, 17, 20), line: rgb(38, 40, 46), hover: rgb(27, 29, 34), active: rgb(35, 37, 43), accent: rgb(245, 182, 82), text: rgb(224, 226, 231), dim: rgb(120, 125, 138), icon: rgb(224, 226, 231) },
    // white road: warm ivory with gold
    Pal { bg: rgb(247, 245, 240), line: rgb(226, 220, 207), hover: rgb(238, 233, 222), active: rgb(232, 225, 210), accent: rgb(176, 134, 52), text: rgb(28, 26, 22), dim: rgb(124, 117, 104), icon: rgb(28, 26, 22) },
    // ruby: deep garnet surfaces, a bright ruby accent, warm rose-white text
    Pal { bg: rgb(26, 7, 13), line: rgb(72, 22, 36), hover: rgb(46, 13, 24), active: rgb(60, 17, 31), accent: rgb(232, 52, 84), text: rgb(252, 238, 241), dim: rgb(178, 126, 139), icon: rgb(252, 238, 241) },
    // aurora: polar night navy, a cold mint accent, ice-white text
    Pal { bg: rgb(11, 22, 34), line: rgb(30, 50, 71), hover: rgb(20, 38, 58), active: rgb(26, 48, 73), accent: rgb(94, 234, 212), text: rgb(236, 246, 248), dim: rgb(122, 147, 166), icon: rgb(236, 246, 248) },
    // mist: cool paper grey, slate text, one calm blue accent
    Pal { bg: rgb(247, 249, 252), line: rgb(216, 224, 234), hover: rgb(233, 238, 244), active: rgb(221, 229, 239), accent: rgb(37, 99, 235), text: rgb(31, 41, 55), dim: rgb(107, 114, 128), icon: rgb(31, 41, 55) },
    // win98: button-face grey, navy title colour
    Pal { bg: rgb(192, 192, 192), line: rgb(128, 128, 128), hover: rgb(212, 208, 200), active: rgb(160, 160, 160), accent: rgb(0, 0, 128), text: rgb(0, 0, 0), dim: rgb(64, 64, 64), icon: rgb(0, 0, 0) },
    // win7: Aero glass blue
    Pal { bg: rgb(31, 58, 96), line: rgb(72, 108, 154), hover: rgb(58, 92, 138), active: rgb(74, 112, 160), accent: rgb(120, 190, 255), text: rgb(255, 255, 255), dim: rgb(176, 198, 226), icon: rgb(255, 255, 255) },
    // gnome: Adwaita dark graphite, GNOME blue, white text
    Pal { bg: rgb(36, 36, 36), line: rgb(59, 59, 59), hover: rgb(58, 58, 58), active: rgb(69, 69, 69), accent: rgb(53, 132, 228), text: rgb(255, 255, 255), dim: rgb(184, 184, 184), icon: rgb(255, 255, 255) },
    // ubuntu: Yaru aubergine panel, Ubuntu orange, white text
    Pal { bg: rgb(44, 0, 30), line: rgb(74, 36, 56), hover: rgb(61, 27, 46), active: rgb(76, 36, 56), accent: rgb(233, 84, 32), text: rgb(255, 255, 255), dim: rgb(201, 174, 190), icon: rgb(255, 255, 255) },
    // kde: Breeze dark slate (view background #2a2e32), Breeze blue #3daee9, light grey text
    Pal { bg: rgb(42, 46, 50), line: rgb(66, 72, 78), hover: rgb(58, 64, 70), active: rgb(70, 77, 84), accent: rgb(61, 174, 233), text: rgb(239, 240, 241), dim: rgb(160, 168, 176), icon: rgb(239, 240, 241) },
    // kde-light: Breeze light (widget background #eff0f1, #232629 text), the same Breeze blue #3daee9
    Pal { bg: rgb(239, 240, 241), line: rgb(201, 206, 211), hover: rgb(227, 230, 233), active: rgb(214, 219, 223), accent: rgb(61, 174, 233), text: rgb(35, 38, 41), dim: rgb(123, 134, 140), icon: rgb(35, 38, 41) },
    // macos: the light menu bar (translucent grey over the wallpaper), #1d1d1f ink, Apple system blue #007aff, #86868b secondary
    Pal { bg: rgb(246, 246, 248), line: rgb(212, 212, 219), hover: rgb(233, 233, 238), active: rgb(222, 222, 229), accent: rgb(0, 122, 255), text: rgb(29, 29, 31), dim: rgb(134, 134, 139), icon: rgb(29, 29, 31) },
    // macos-dark: the bar in dark mode, in the deep navy the shipped look wears — #10182a surfaces, the mint accent the
    // rainbow's own first stop is made of, #f4f8ff ink over #b9c7de secondary
    Pal { bg: rgb(16, 24, 42), line: rgb(44, 58, 85), hover: rgb(24, 35, 58), active: rgb(36, 49, 74), accent: rgb(43, 210, 198), text: rgb(244, 248, 255), dim: rgb(185, 199, 222), icon: rgb(244, 248, 255) },
    // auto: a placeholder -- the colours come from Windows itself (system_pal), 1:16 dark is what an unreachable registry falls back to
    Pal { bg: rgb(32, 32, 32), line: rgb(58, 58, 58), hover: rgb(44, 44, 44), active: rgb(54, 54, 54), accent: rgb(0, 120, 215), text: rgb(245, 245, 245), dim: rgb(148, 148, 148), icon: rgb(245, 245, 245) },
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
    static CACHE: std::sync::Mutex<Vec<(usize, [u32; 8], &'static Pal)>> = std::sync::Mutex::new(Vec::new());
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
fn custom_pal(base: &Pal, o: [u32; 8]) -> Pal {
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
        // no colour of its own: the glyphs wear the text colour, as they always did
        icon: get(7, text),
    }
}

/// Names of the colours the user can set, in the order of `Pal`'s fields (bg, line, hover, active, accent, text, dim, icon).
pub const COLOR_NAMES: [&str; 8] = ["bg", "line", "hover", "active", "accent", "text", "dim", "icon"];

fn colors_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("colors.txt"))
}

static COLORS: std::sync::Mutex<[u32; 8]> = std::sync::Mutex::new([u32::MAX; 8]); // COLORREF, u32::MAX = the style's own
static COLORS_AT: AtomicU64 = AtomicU64::new(0);

fn read_colors() -> [u32; 8] {
    parse_colors(&colors_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
}

/// `bg=RRGGBB` pairs, one per line or separated by `;` (colors.txt and the templates); unknown names and junk are skipped.
fn parse_colors(text: &str) -> [u32; 8] {
    let mut o = [u32::MAX; 8];
    for l in text.split(['\n', ';']) {
        if let Some((k, v)) = l.split_once('=') {
            if let (Some(i), Ok(v)) = (COLOR_NAMES.iter().position(|n| *n == k.trim()), u32::from_str_radix(v.trim(), 16)) {
                if v <= 0xFFFFFF { o[i] = rgb((v >> 16) as u8, (v >> 8) as u8, v as u8); }
            }
        }
    }
    o
}

fn colors_text(c: &[u32; 8], sep: &str) -> String {
    c.iter().enumerate().filter(|(_, v)| **v != u32::MAX).map(|(i, v)| format!("{}={:02X}{:02X}{:02X}{sep}", COLOR_NAMES[i], v & 255, (v >> 8) & 255, (v >> 16) & 255)).collect()
}

/// The user's colours (one per `COLOR_NAMES`, u32::MAX = not set), None when none is set. Re-read once a second.
pub fn custom_colors() -> Option<[u32; 8]> {
    let mut c = COLORS.lock().unwrap();
    if now_ms().saturating_sub(COLORS_AT.load(Relaxed)) > 1000 {
        *c = read_colors();
        COLORS_AT.store(now_ms(), Relaxed);
    }
    c.iter().any(|v| *v != u32::MAX).then_some(*c)
}

/// Re-reads the colours from disk now rather than at the next one-second tick: a window that has to know the palette the
/// moment the broadcast arrives — the settings window measures its own frame by it — calls this first.
pub fn reload_colors() {
    let c = read_colors();
    *COLORS.lock().unwrap() = c;
    COLORS_AT.store(now_ms(), Relaxed);
}

/// Sets colour `i` (COLORREF; None = back to the style's own) and tells the other RustShell windows to repaint.
pub fn set_custom_color(i: usize, c: Option<u32>) {
    let mut cur = read_colors();
    cur[i] = c.unwrap_or(u32::MAX);
    save_colors(cur);
}

/// Back to the shipped look: no colours of the user's own and the bar at its default opacity.
pub fn reset_custom() {
    save_colors([u32::MAX; 8]);
    set_bar_opacity(OPACITY_DEFAULT);
}

fn save_colors(c: [u32; 8]) {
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

/// What a machine without a bar-opacity.txt gets: the bar at 75 %, the see-through look RustShell ships as its own since the
/// frame learned to keep its icons solid (a plate below that and small labels stop reading).
pub const OPACITY_DEFAULT: u8 = 75;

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

/// A saved look (a "template"): the style, the user's colours, the bar's opacity and — for the 炫彩 looks — how strongly the
/// rainbow underlay is mixed into the bar's plate (0 = none). One per line of %ProgramData%\RustShell\themes.txt:
/// `name<TAB>style<TAB>opacity<TAB>bg=RRGGBB;text=RRGGBB;<TAB>aurora`.
#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    pub style: Style,
    pub colors: [u32; 8],
    pub opacity: u8,
    pub aurora: u8,
}

impl Theme {
    fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{}", self.name.replace(['\t', '\r', '\n'], " "), self.style.name(), self.opacity, colors_text(&self.colors, ";"), self.aurora)
    }
    fn parse(l: &str) -> Option<Theme> {
        let mut f = l.trim_end_matches('\r').splitn(5, '\t');
        let name = f.next().filter(|n| !n.trim().is_empty())?.to_string();
        let style = Style::parse(f.next()?);
        let opacity = f.next()?.trim().parse::<u8>().ok()?.clamp(30, 100);
        let colors = parse_colors(f.next().unwrap_or(""));
        // the fifth column is newer than most saved looks: a line without it is a look with no underlay
        let aurora = f.next().and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(0).min(100);
        Some(Theme { name, style, colors, opacity, aurora })
    }
    /// What is on screen now.
    pub fn current(name: &str) -> Theme {
        Theme { name: name.into(), style: style(), colors: read_colors(), opacity: bar_opacity(), aurora: aurora() }
    }
    /// Switches every RustShell window to this look.
    pub fn apply(&self) {
        set_bar_opacity(self.opacity);
        save_colors(self.colors);
        set_style(self.style);
        set_aurora(self.aurora);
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

/// The palettes that ship with RustShell, in the same one-line shape a saved look has (`name<TAB>style<TAB>opacity<TAB>
/// colours`), so any of them can be copied into a look of the user's own and tuned there. Kept in the binary rather than in
/// `themes.txt`: an update must never overwrite the looks somebody saved.
const SHIPPED: &str = "\
Mist Teal Light\tdock\t70\tbg=F5F7F8;line=C8D1D4;hover=E8EFF0;active=DCEBED;accent=16646A;text=1C2930;dim=42565D;icon=1C2930;
Mist Teal Dark\tdock\t70\tbg=1C2D31;line=3B5155;hover=2A4146;active=34555A;accent=80CFCA;text=E6F0F1;dim=A5B9BD;icon=E6F0F1;
Resource Blue Light\tmacos\t70\tbg=BAD1F0;line=A4B9D6;hover=B1C8E6;active=A0B6D2;accent=174582;text=0D1A2B;dim=37465B;icon=0D1A2B;
Resource Blue Dark\tmacos-dark\t70\tbg=0F1E31;line=2F3E50;hover=1C2B3D;active=314052;accent=9EC6FA;text=E6F1FE;dim=A5BAD5;icon=E6F1FE;
Resource Purple Light\tmacos\t70\tbg=D2BEEC;line=BAA7D3;hover=C9B5E2;active=B6A4CF;accent=49207E;text=1A1028;dim=473A58;icon=1A1028;
Resource Purple Dark\tmacos-dark\t70\tbg=1E122E;line=3E324D;hover=2B1F3A;active=40344F;accent=C7A5F3;text=F1E8FC;dim=BAA9D1;icon=F1E8FC;
Resource Green Light\tmacos\t70\tbg=C0EADC;line=A9D1C4;hover=B7E0D3;active=A6CDC0;accent=1B5A45;text=112720;dim=3B564D;icon=112720;
Resource Green Dark\tmacos-dark\t70\tbg=132C24;line=334B43;hover=203831;active=354D45;accent=7DD4B7;text=E9FBF5;dim=ABCFC3;icon=E9FBF5;
Resource Amber Light\tmacos\t70\tbg=F0DABA;line=D6C2A4;hover=E6D1B1;active=D2BEA0;accent=6A4713;text=2B1F0D;dim=5B4C37;icon=2B1F0D;
Resource Amber Dark\tmacos-dark\t70\tbg=31230F;line=50432F;hover=3D301C;active=524531;accent=E2B46F;text=FEF5E6;dim=D5C1A5;icon=FEF5E6;
Resource Red Light\tmacos\t70\tbg=EFBBC2;line=D5A5AB;hover=E5B2B9;active=D1A1A8;accent=7D1926;text=2A0E12;dim=58373B;icon=2A0E12;
Resource Red Dark\tmacos-dark\t70\tbg=301014;line=4F3034;hover=3C1D21;active=513236;accent=F8A0AC;text=FEE7EA;dim=D3A6AC;icon=FEE7EA;
Clay Light\tmacos\t70\tbg=EDE7E3;line=D6CCC6;hover=E2D9D4;active=D9CFC9;accent=B4512D;text=1C1917;dim=57534E;icon=1C1917;
Clay Dark\tmacos-dark\t70\tbg=121110;line=2A2725;hover=1C1A19;active=272422;accent=E07A5F;text=F2EDE9;dim=A8A29E;icon=F2EDE9;
炫彩\tmacos\t75\tbg=10182A;line=2C3A55;hover=18233A;active=24314A;accent=2BD2C6;text=F4F8FF;dim=B9C7DE;icon=F4F8FF;\t100
炫彩 浅色\tmacos\t65\tbg=F4F8FD;line=CFDCF0;hover=E6EFFB;active=DCE6F7;accent=4A6CFF;text=121A28;dim=5B6C86;icon=121A28;\t100
";

/// The palettes that ship, in the order above.
pub fn shipped_themes() -> Vec<Theme> {
    SHIPPED.lines().filter_map(Theme::parse).collect()
}

/// The looks the "My looks" list offers: the shipped palettes first, then the ones the user saved. A saved look under the
/// same name replaces its shipped palette, so a palette can be tuned and kept under the name it came with.
pub fn all_themes() -> Vec<Theme> {
    let mut v = shipped_themes();
    for t in themes() {
        match v.iter().position(|s| s.name == t.name) {
            Some(i) => v[i] = t,
            None => v.push(t),
        }
    }
    v
}

/// The prefix of a shared look: one line that fits in a chat message, carrying the style, the colours and the opacity.
const LOOK_PREFIX: &str = "RUSTSHELL-LOOK-1:";
const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (chunk.get(1).copied().unwrap_or(0) as u32) << 8 | chunk.get(2).copied().unwrap_or(0) as u32;
        for (i, sh) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(B64URL[(n >> sh & 63) as usize] as char);
            }
        }
    }
    out
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| B64URL.iter().position(|&b| b == c).map(|i| i as u32);
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        acc = acc << 6 | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits & 0xff) as u8);
        }
    }
    Some(out)
}

impl Theme {
    /// This look as one line of text, for a chat message or a forum post.
    pub fn share_code(&self) -> String {
        format!("{LOOK_PREFIX}{}", b64url_encode(self.line().as_bytes()))
    }
    /// Reads a code made by `share_code`; the text around it (backticks, quotes, a sentence) is ignored.
    pub fn from_share_code(code: &str) -> Option<Theme> {
        let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        let start = compact.find(LOOK_PREFIX)? + LOOK_PREFIX.len();
        let data: String = compact[start..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/')).collect();
        Theme::parse(std::str::from_utf8(&b64url_decode(&data)?).ok()?)
    }
}

fn glass_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("glass.txt"))
}

static GLASS: AtomicU8 = AtomicU8::new(1);
static GLASS_AT: AtomicU64 = AtomicU64::new(0);

/// Frosted glass behind the bar and its menus: on unless %ProgramData%\RustShell\glass.txt says 0. Re-read once a second.
pub fn glass() -> bool {
    if now_ms().saturating_sub(GLASS_AT.load(Relaxed)) > 1000 {
        let on = glass_file().and_then(|f| std::fs::read_to_string(f).ok()).map_or(true, |s| s.trim() != "0");
        GLASS.store(u8::from(on), Relaxed);
        GLASS_AT.store(now_ms(), Relaxed);
    }
    GLASS.load(Relaxed) != 0
}

pub fn set_glass(on: bool) {
    GLASS.store(u8::from(on), Relaxed);
    GLASS_AT.store(now_ms(), Relaxed);
    if let Some(f) = glass_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
}

fn aurora_file() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell").join("aurora.txt"))
}

static AURORA: AtomicU8 = AtomicU8::new(AURORA_DEFAULT);
static AURORA_AT: AtomicU64 = AtomicU64::new(0);

/// What a machine without an aurora.txt gets: the rainbow at full strength. Only the dark macOS look ever mixes it in (the
/// others pass 0 to the plate), so a light look on a fresh install still paints flat — this is the shipped look, as it is set
/// up here, and picking another look writes the number that look calls for anyway.
pub const AURORA_DEFAULT: u8 = 100;

/// How strongly the 炫彩 rainbow is mixed under the bar's plate: 0 leaves the bar as it is, 100 is the full colourful
/// underlay. Kept in %ProgramData%\RustShell\aurora.txt and re-read once a second, like the glass switch.
pub fn aurora() -> u8 {
    if now_ms().saturating_sub(AURORA_AT.load(Relaxed)) > 1000 {
        let v = aurora_file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(AURORA_DEFAULT)
            .min(100);
        AURORA.store(v, Relaxed);
        AURORA_AT.store(now_ms(), Relaxed);
    }
    AURORA.load(Relaxed)
}

pub fn set_aurora(v: u8) {
    let v = v.min(100);
    AURORA.store(v, Relaxed);
    AURORA_AT.store(now_ms(), Relaxed);
    if let Some(f) = aurora_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, v.to_string());
    }
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
}

/// Everything the gear menu sets, back to how a fresh install looks (the saved templates stay): the macOS shape on the top
/// edge, the bar's own opacity, the rainbow, and Start where it lands — the same numbers a machine with no files at all reads,
/// so "restore" can never disagree with the box someone just installed.
pub fn reset_all() {
    set_side(SIDE_DEFAULT);
    set_bar_size(1);
    set_icon_size(ICON_SIZE_DEFAULT);
    set_autohide(false);
    set_align_left(false);
    set_start_left(true);
    set_alttab_per_monitor(false);
    set_icon_shadow_strength(SHADOW_STR_DEFAULT);
    Theme { name: String::new(), style: Style::DEFAULT, colors: [u32::MAX; 8], opacity: OPACITY_DEFAULT, aurora: AURORA_DEFAULT }.apply();
}

/// A raised surface (a card, a tile): pure white on a light palette, a step up from the background on a dark one. The palette
/// decides, not the style's own day-or-night flag: a look can keep the macOS shape and still be a dark one (炫彩), and a
/// white card under it would swallow the white labels.
pub fn card() -> u32 {
    let p = pal();
    if palette_dark() {
        mix(p.bg, p.text, 0.06)
    } else {
        rgb(255, 255, 255)
    }
}

/// Whether the palette on screen is a dark one — light ink on a dark plate. The style's own `light()` flag does not say: a look
/// keeps a style's shape while its colours go the other way, so every surface should ask this instead.
pub fn palette_dark() -> bool {
    let p = pal();
    luma(p.text) > luma(p.bg)
}

fn luma(v: u32) -> f32 {
    0.2126 * (v & 255) as f32 + 0.7152 * (v >> 8 & 255) as f32 + 0.0722 * (v >> 16 & 255) as f32
}

/// The look the self-drawn caption belongs to: the macOS shape with a dark palette. Windows 10 will not colour a caption for
/// any window, so a dark macOS look draws its own (see `plugins/rust-settings`); every other look keeps the system's caption,
/// whose white strip is the right one on a light look and the neutral one on a dark Windows shape.
pub fn dark_macos() -> bool {
    style().mac_like() && palette_dark()
}

/// The 炫彩 underlay, as the colour at (x, y) of a w × h plate: a rainbow across the width (teal → blue → violet → pink) that
/// darkens a little toward the bottom edge, so a wide, short plate does not read as one flat stripe. The top bar and the
/// desktop's boxes both lay this under their plates, and both ask it with the plate's own x over the screen's width, so the
/// two carry the same rainbow in the same phase: a box shows the slice of it that stands over that box, not a squeezed copy.
pub fn aurora_at(x: i32, y: i32, w: i32, h: i32) -> u32 {
    const STOPS: [(f32, u32); 5] = [
        (0.00, 0x2BD2C6), // teal
        (0.26, 0x3D7BF7), // blue
        (0.52, 0x9B5CF6), // violet
        (0.78, 0xFF5FA8), // pink
        (1.00, 0xFF9A6B), // rose
    ];
    let t = (x as f32 / w.max(1) as f32).clamp(0.0, 1.0);
    let mut c = STOPS[STOPS.len() - 1].1;
    for k in 1..STOPS.len() {
        let (t0, c0) = STOPS[k - 1];
        let (t1, c1) = STOPS[k];
        if t <= t1 {
            c = mix(c0, c1, ((t - t0) / (t1 - t0).max(0.001)).clamp(0.0, 1.0));
            break;
        }
    }
    // a touch of depth: lighter along the top edge, deeper along the bottom
    let v = (y as f32 / h.max(1) as f32).clamp(0.0, 1.0);
    if v < 0.5 {
        mix(c, rgb(255, 255, 255), (0.5 - v) * 0.14)
    } else {
        mix(c, rgb(0, 0, 0), (v - 0.5) * 0.22)
    }
}

/// How strongly a plate takes the underlay at `strength` (0-100): a dark palette gets the rainbow deepened toward black, so
/// that white labels stay readable over it, and a light one gets it lifted toward white, so that the dark labels do.
pub fn aurora_mix(c: u32, under: u32, strength: u8, dark: bool) -> u32 {
    let (under, k) = if dark {
        (mix(under, rgb(0, 0, 0), 0.55), 0.80)
    } else {
        (mix(under, rgb(255, 255, 255), 0.35), 0.60)
    };
    mix(c, under, (strength.min(100) as f32 / 100.0) * k)
}

/// Makes the 炫彩 underlay follow the look: the macOS shape with a dark palette turns it on, any other look turns it off. Called
/// where the look is picked and not on every repaint, so switching the tint off by hand stays off until a look is picked again.
/// A saved look keeps the value written in its own line (`Theme::apply` sets it after this has run).
pub fn follow_aurora() {
    let want = if dark_macos() { 100 } else { 0 };
    if aurora() != want {
        set_aurora(want);
    }
}

/// Which side of the day/night line a look's colours land on: ink lighter than its own plate is a dark one.
fn theme_dark(t: &Theme) -> bool {
    let base: &Pal = if t.style == Style::Auto { system_pal() } else { &PALS[ALL.iter().position(|&s| s == t.style).unwrap_or(0)] };
    let p = custom_pal(base, t.colors);
    luma(p.text) > luma(p.bg)
}

/// The name a look's day or night cut shares with its twin: `炫彩` / `炫彩 浅色`, `Resource Blue Light` / `Resource Blue Dark`.
fn look_stem(name: &str) -> (String, Option<bool>) {
    let n = name.trim().to_lowercase();
    for (suffix, dark) in [(" 浅色", false), (" 深色", true), (" light", false), (" dark", true)] {
        if let Some(stem) = n.strip_suffix(suffix) {
            return (stem.trim().to_string(), Some(dark));
        }
    }
    (n, None)
}

/// Carries the colours across the 显示 → 深色外观 switch (and Windows' own light/dark change), which moves the shape only.
/// A look's palette is mixed for one side of that switch — 炫彩's navy on the light macOS shape leaves the bar, the desktop
/// and the folders wrong — so the same look's other cut is put on (`炫彩 浅色` with the light one, and back), and colours
/// that match no look are dropped, which returns the screen to the style's own palette instead of a hand-mixed one that
/// belongs to the other side. The rainbow is not touched here: `follow_aurora` says which looks wear it.
pub fn carry_palette(dark: bool) {
    let Some(cur) = custom_colors() else { return }; // no colours of the user's own: the style's palette already follows
    let looks = all_themes();
    if let Some(now) = looks.iter().find(|t| t.colors == cur) {
        if theme_dark(now) == dark {
            return;
        }
        let (stem, _) = look_stem(&now.name);
        return match looks.iter().find(|t| look_stem(&t.name).0 == stem && theme_dark(t) == dark) {
            Some(twin) => save_colors(twin.colors),
            None => save_colors([u32::MAX; 8]),
        };
    }
    // colours of one's own stay when they were mixed for this side, and are dropped when they belong to the other one
    let mine = Theme { name: String::new(), style: style(), colors: cur, opacity: bar_opacity(), aurora: aurora() };
    if theme_dark(&mine) != dark {
        save_colors([u32::MAX; 8]);
    }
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

/// The face of a row under the pointer: the palette's surface tinted with the accent. One recipe for the whole shell, so a
/// menu item, a flyout row and a selected desktop box read as the same material instead of three unrelated greys.
pub fn hover_face() -> u32 {
    mix(pal().bg, pal().accent, 0.34)
}

/// The hairline around that face: the accent itself, the colour a selected desktop box is outlined in.
pub fn hover_edge() -> u32 {
    pal().accent
}

/// The corner diameter of a row's chip: a lozenge, `min(height, width)` — the shape a rolled-up desktop box wears, so the
/// highlights of the shell are one shape. A square look keeps its square rows.
pub fn hover_round(r: windows_sys::Win32::Foundation::RECT) -> i32 {
    if style().square() {
        return 0;
    }
    (r.bottom - r.top).min(r.right - r.left).max(2)
}

/// Fills `r` in `c` with round corners of diameter `rad`, anti-aliased through GDI+, which the programs start for the
/// shapes they draw already. `rad` 0 fills a plain rectangle.
pub unsafe fn round_fill(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: windows_sys::Win32::Foundation::RECT, c: u32, rad: i32) {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let (wd, ht) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if wd <= 0.0 || ht <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = std::ptr::null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        if rad <= 0 {
            FillRect(dc, &r, b);
        } else {
            let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
            SelectObject(dc, ob);
            SelectObject(dc, op);
        }
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(wd).min(ht));
    let mut path: *mut GpPath = std::ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + wd - d, y + ht - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + ht - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = std::ptr::null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// Paints the chip under a hovered row at `r`: the hairline first, then the face one pixel inside it, so the accent shows as
/// an outline around the tint and both edges are the same anti-aliased arc.
pub unsafe fn hover_chip(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: windows_sys::Win32::Foundation::RECT) {
    if r.right - r.left < 6 || r.bottom - r.top < 6 {
        return;
    }
    let rad = hover_round(r);
    round_fill(dc, r, hover_edge(), rad);
    let inner = windows_sys::Win32::Foundation::RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 };
    round_fill(dc, inner, hover_face(), (rad - 2).max(2));
}

/// What the screen showed behind a popup just before the popup appeared.
///
/// A window region can only cut whole pixels and Windows 10 rounds no popup for us, so a card shaped by a region comes out
/// as a staircase. Blending the card's own hairline into these pixels instead gives the arc its in-between values, and a
/// pixel that ends up fully outside the card is the desktop itself, so the region's own steps vanish into it.
pub struct Shot {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bits: *mut u32,
    dib: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    old: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
}

impl Shot {
    /// Grabs the screen under `r` (screen coordinates). `None` when the bitmap cannot be made.
    pub unsafe fn take(r: windows_sys::Win32::Foundation::RECT) -> Option<Shot> {
        use windows_sys::Win32::Graphics::Gdi::*;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let sdc = GetDC(std::ptr::null_mut());
        if sdc.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(sdc);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // top-down: row 0 is the top of the rectangle
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            ReleaseDC(std::ptr::null_mut(), sdc);
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, dib as _);
        BitBlt(dc, 0, 0, w, h, sdc, r.left, r.top, SRCCOPY);
        ReleaseDC(std::ptr::null_mut(), sdc);
        Some(Shot { x: r.left, y: r.top, w, h, bits: bits as *mut u32, dib, dc, old })
    }

    /// The pixel at a screen point, in the palette's `0x00BBGGRR` order. A point outside the shot gives the nearest edge
    /// pixel, so a card hanging off the screen still fades into something rather than into black.
    pub fn at(&self, sx: i32, sy: i32) -> u32 {
        let (x, y) = ((sx - self.x).clamp(0, self.w - 1), (sy - self.y).clamp(0, self.h - 1));
        let p = unsafe { *self.bits.add((y * self.w + x) as usize) };
        (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF) // the DIB holds B,G,R,X
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        unsafe {
            use windows_sys::Win32::Graphics::Gdi::*;
            SelectObject(self.dc, self.old);
            DeleteObject(self.dib as _);
            DeleteDC(self.dc);
        }
    }
}

/// Paints the four corners of `rc` as an anti-aliased rounded card: `rad` is the corner diameter (the number the arc is
/// drawn with), `edge` the colour of the card's outer hairline, and `s`/`origin` say what the screen shows behind the
/// window, whose client origin sits at `origin`. Pixels just outside the arc become the desktop they covered, so the arc
/// reads smooth on a window that can only be clipped to whole pixels.
pub unsafe fn aa_corners(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    rc: windows_sys::Win32::Foundation::RECT,
    rad: i32,
    edge: u32,
    s: &Shot,
    origin: (i32, i32),
) {
    use windows_sys::Win32::Graphics::Gdi::*;
    let r = (rad / 2).max(2); // `rad` is the diameter (what the arc drawing calls it): the radius is half of it
    let d = r; // and the square a corner arc lives in is r by r
    if rc.right - rc.left < d * 2 || rc.bottom - rc.top < d * 2 {
        return; // no room for four corners: the card keeps its plain edge
    }
    let rf = r as f32;
    let mut px = vec![0u32; (d * d) as usize];
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = d;
    bi.bmiHeader.biHeight = -d;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB as u32;
    let corners = [(rc.left, rc.top, 1, 1), (rc.right - d, rc.top, -1, 1), (rc.left, rc.bottom - d, 1, -1), (rc.right - d, rc.bottom - d, -1, -1)];
    for (cx, cy, fx, fy) in corners {
        for j in 0..d {
            for i in 0..d {
                // mirror the corner square so all four are read from one arc centred at (r, r)
                let u = if fx > 0 { i as f32 + 0.5 } else { d as f32 - i as f32 - 0.5 };
                let v = if fy > 0 { j as f32 + 0.5 } else { d as f32 - j as f32 - 0.5 };
                let k = ((rf + 1.0 - ((u - rf).powi(2) + (v - rf).powi(2)).sqrt()) / 2.0).clamp(0.0, 1.0); // how much of this pixel the card covers, faded over two px so the arc reads soft
                let back = s.at(origin.0 + cx + i, origin.1 + cy + j);
                let c = if k >= 1.0 {
                    let own = GetPixel(dc, cx + i, cy + j); // inside the arc: the card's own painting stays, hairline included
                    if own == 0xFFFF_FFFF { edge } else { own }
                } else if k <= 0.0 {
                    back
                } else {
                    mix(back, edge, k)
                };
                px[(j * d + i) as usize] = (c & 0xFF) << 16 | (c & 0xFF00) | (c >> 16 & 0xFF); // back to B,G,R,X
            }
        }
        SetDIBitsToDevice(dc, cx, cy, d as u32, d as u32, 0, 0, 0, d as u32, px.as_ptr() as *const core::ffi::c_void, &bi, DIB_RGB_COLORS);
    }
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
        // vibrancy: the menu bar is a frosted pane, so the shade is nearly flat and one hairline marks its free edge; which way
        // the shade goes follows the palette, so a dark macOS-shaped look is frosted dark instead of white
        let (x, y, w, h) = (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let p = pal();
        // the palette alone says which way the shade goes: a dark macOS-shaped style can wear light colours (and a light one
        // dark ones), and then the shade has to follow the colours, not the style's own day flag
        let (top, bottom) = if palette_dark() {
            (mix(p.bg, p.text, 0.10), mix(p.bg, rgb(0, 0, 0), 0.30))
        } else {
            (rgb(251, 251, 252), rgb(238, 238, 242))
        };
        unsafe {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpLineGradient = std::ptr::null_mut();
            GdipCreateLineBrushI(&Point { X: x, Y: y }, &Point { X: x, Y: y + h }, argb(top, 1.0), argb(bottom, 1.0), WrapModeTileFlipXY, &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(br as *mut GpBrush);
            // the separator macOS draws under the menu bar: a dark hairline in the day, a light one at night
            let edge = if y <= 0 { y + h - 1 } else { y };
            let day = !palette_dark();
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
        let mut c = [u32::MAX; 8];
        c[0] = rgb(1, 2, 3);
        c[4] = rgb(250, 128, 0);
        let t = Theme { name: "Ночь\tтест".into(), style: Style::Ruby, colors: c, opacity: 70, aurora: 0 };
        let back = Theme::parse(&t.line()).unwrap();
        assert_eq!(back.name, "Ночь тест");
        assert_eq!((back.style, back.colors, back.opacity, back.aurora), (Style::Ruby, c, 70, 0));
        assert_eq!(Theme::parse("a\tnormal\t5\t").unwrap().opacity, 30);
        assert!(Theme::parse("").is_none() && Theme::parse("x\tnormal").is_none());
        let mut one = [u32::MAX; 8];
        one[0] = rgb(1, 2, 3);
        assert_eq!(parse_colors("bg=010203\nzz=1;text=GG"), one);
    }

    #[test]
    fn a_look_survives_the_share_code() {
        let mut c = [u32::MAX; 8];
        c[0] = rgb(1, 2, 3);
        c[5] = rgb(250, 251, 252);
        c[7] = rgb(9, 8, 7); // the eighth colour travels too
        let t = Theme { name: "我的外观 +/=?".into(), style: Style::Macos, colors: c, opacity: 85, aurora: 60 };
        let code = t.share_code();
        assert!(code.starts_with(LOOK_PREFIX), "{code}");
        // base64url: nothing an address bar or a chat window would mangle
        assert!(code[LOOK_PREFIX.len()..].chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'));
        let back = Theme::from_share_code(&code).expect("its own code parses");
        assert_eq!((back.name.as_str(), back.style, back.colors, back.opacity, back.aurora), (t.name.as_str(), Style::Macos, c, 85, 60));
        // whitespace around a pasted line is fine; another product's prefix, or junk, is not
        assert!(Theme::from_share_code(&format!("  {}  \r\n", code)).is_some());
        assert!(Theme::from_share_code("WINRUST-LOOK-1:AAAA").is_none());
        assert!(Theme::from_share_code("RUSTSHELL-LOOK-1:").is_none());
        assert!(Theme::from_share_code("hello").is_none());
    }

    #[test]
    fn shipped_palettes_parse_and_the_eighth_colour_is_set() {
        let v = shipped_themes();
        assert_eq!(v.len(), 16, "{} shipped palettes", v.len());
        for t in &v {
            assert!(!t.name.is_empty());
            assert!(t.colors.iter().all(|&c| c != u32::MAX), "{} lacks a colour", t.name);
            assert!((30..=100).contains(&t.opacity));
        }
        // the 炫彩 pair is macOS-shaped, see-through and carries the rainbow underlay
        let aurora: Vec<_> = v.iter().filter(|t| t.aurora > 0).collect();
        assert_eq!(aurora.len(), 2, "{} looks with an underlay", aurora.len());
        for t in aurora {
            assert!(matches!(t.style, Style::Macos | Style::MacosDark), "{}", t.name);
            assert!(t.opacity <= 80, "{} is too opaque for a glass look", t.name);
        }
        // a saved look of the same name takes the shipped one's place, and the shipped order is kept
        let all = all_themes();
        assert!(all.len() >= v.len());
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

pub const SHADOW_STR_DEFAULT: u8 = 90;
/// The strengths Settings offers: faint (the shipped default), normal, firm, deep.
pub const SHADOW_STR_STEPS: [u8; 4] = [SHADOW_STR_DEFAULT, 160, 200, 255];

/// How deep the shade under the plates is — the floating bar's and the desktop boxes' — as a percent of the depth they were
/// tuned at, 0..=150 (0: no shade at all). One setting for both, so the bar and the boxes read as the same material.
pub fn plate_shadow() -> u8 {
    if now_ms().saturating_sub(PLATE_SHADOW_AT.load(Relaxed)) > 1000 {
        let v = mag_file("plate-shadow.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok()).map_or(PLATE_SHADOW_DEFAULT, |v| v.min(150));
        PLATE_SHADOW.store(v, Relaxed);
        PLATE_SHADOW_AT.store(now_ms(), Relaxed);
    }
    PLATE_SHADOW.load(Relaxed)
}

pub fn set_plate_shadow(v: u8) {
    let v = v.min(150);
    PLATE_SHADOW.store(v, Relaxed);
    PLATE_SHADOW_AT.store(now_ms(), Relaxed);
    write_file(mag_file("plate-shadow.txt"), &v.to_string());
}

/// The depth the shade was drawn at before it became a setting: the bar's alpha and the boxes' were tuned together against it.
pub const PLATE_SHADOW_DEFAULT: u8 = 100;
/// The depths Settings offers: none, faint, the tuned one, deeper than it.
pub const PLATE_SHADOW_STEPS: [u8; 4] = [0, 45, PLATE_SHADOW_DEFAULT, 150];

/// Whether the desktop's boxes cast a shade at all, read once a second from %ProgramData%\RustShell\fence-shadow.txt (1/0).
/// Off unless the file says otherwise: the boxes' shade is the one surface where a rim reads as weight on a bright wallpaper,
/// so it is asked for rather than given. The depth above decides how deep it is once it is on — the floating bar keeps its own
/// lift either way, which is why the two are separate switches.
pub fn fence_shadow() -> bool {
    if now_ms().saturating_sub(FENCE_SHADOW_AT.load(Relaxed)) > 1000 {
        let v = mag_file("fence-shadow.txt").and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(FENCE_SHADOW_DEFAULT);
        FENCE_SHADOW.store(v.min(1), Relaxed);
        FENCE_SHADOW_AT.store(now_ms(), Relaxed);
    }
    FENCE_SHADOW.load(Relaxed) == 1
}

pub fn set_fence_shadow(on: bool) {
    FENCE_SHADOW.store(u8::from(on), Relaxed);
    FENCE_SHADOW_AT.store(now_ms(), Relaxed);
    write_file(mag_file("fence-shadow.txt"), &u8::from(on).to_string());
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
}

/// The boxes' shade is off until it is asked for.
pub const FENCE_SHADOW_DEFAULT: u8 = 0;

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

static PLATE_SHADOW: AtomicU8 = AtomicU8::new(PLATE_SHADOW_DEFAULT);
static PLATE_SHADOW_AT: AtomicU64 = AtomicU64::new(0);
static FENCE_SHADOW: AtomicU8 = AtomicU8::new(FENCE_SHADOW_DEFAULT);
static FENCE_SHADOW_AT: AtomicU64 = AtomicU64::new(0);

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

/// The restart and shut-down buttons of the bar's pill: off unless %APPDATA%\topbar-power.txt exists. They take the room the
/// clock and the system group want on a thin strip, and the Start menu has had both commands all along, so a fresh install
/// keeps that room for what it shows rather than for what it rarely acts on. Settings shows the switch, and it can always be
/// turned back on.
pub fn power_buttons() -> bool {
    appdata("topbar-power.txt").is_some_and(|f| f.exists())
}

pub fn set_power_buttons(on: bool) {
    let f = appdata("topbar-power.txt");
    if on {
        write_file(f, "1");
    } else if let Some(f) = f {
        let _ = std::fs::remove_file(f);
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
