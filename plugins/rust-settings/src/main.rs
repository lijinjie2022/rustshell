// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
#![windows_subsystem = "windows"]
// rust-settings [page]   A small Settings window that does not need Explorer or the Store Settings app.
// Pages: Display (resolution, refresh rate, scale, orientation, HDR, night light, arrangement of several displays by dragging), Sound (output/input
// device, volume, mute, volume per app), Power & storage (battery, power plan, drives, disk cleanup), Network (adapters, Wi-Fi on every adapter:
// radio, connect with a password or 802.1X user name/password, hidden networks, disconnect/forget on right click; mobile hotspot; VPN; proxy), Bluetooth (radio,
// airplane mode, paired and nearby devices), Apps (installed programs, uninstall), Windows Update (check, install), Personalization, About.
// `page` is a name or an ms-settings: address; anything unknown opens the first page. Esc closes, Up/Down change the page.
// A new resolution or refresh rate is temporary until confirmed: Enter keeps it, Esc or 15 s without a key goes back.
// Safety: only documented Win32/WinRT calls (the one undocumented piece is the default-device switch of the sound panel, see audio.rs);
// written are the HKCU values in `pages()`, the proxy values, the display mode and layout, the audio volume/mute/default device,
// Wi-Fi profiles through the WLAN API (a password typed here goes only into the profile Windows stores), the night-light setting;
// started: a program's own uninstaller after a second click, and this exe again for the night-light filter. No shell, no strings run as commands.
// Display: resolution, refresh rate, scale (undocumented DisplayConfig type -4, the one Windows' Settings uses), orientation, HDR.
// Several displays: pick the display the rows act on, extend/duplicate/one screen only (confirmed like a resolution), make main.
// shortcut: night light is a colour filter of our own (a gamma ramp kept by a helper process), not Windows' schedule-driven one (an undocumented per-build blob).
#[macro_use]
extern crate rustshell_common;
mod audio;
mod bt;
mod display;
mod ext;
mod hotspot;
mod net;
mod power;
mod sys;
mod wifi;
mod wu;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    },
};
use sys::wide;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    NetworkManagement::WiFi::wlan_notification_acm_connection_complete,
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        SystemInformation::*,
    },
    UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";
const STORAGE_SENSE: &str = r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy";
const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

enum Row {
    /// On when the DWORD equals `on_when`; a missing value counts as `default`. Switched off it is written as `off`
    /// (Windows' FontSmoothing is 2 for on and 0 for off, so "one less" is not always the off value).
    Toggle { label: String, key: &'static str, name: &'static str, on_when: u32, default: u32, off: u32 },
    Info(String, String),
    /// A click does `Op`; the value shown is read live.
    Cycle(String, fn() -> String, Op),
    /// The volume of the speakers, the microphone or one app.
    Slider(String, audio::Src),
    /// A row that does `Cmd` on a click; the value is shown dim on the right.
    Item(String, String, Cmd),
    /// Like `Item`, but the value is read on every paint: the page is built once, so a value that changes while the row
    /// is on screen (the update's progress) has to come from a function.
    Now(String, fn() -> String, Cmd),
    /// One of the four slots of the display-arrangement picture; every slot draws its own quarter of it.
    Arrange(u8),
    /// A network adapter; a click shows or hides its details (the Info rows after it) when `bool` is set.
    Adapter(net::Adapter, bool),
    /// A section title above a group of rows (not clickable).
    Header(String),
    /// A switch whose state is read live (None: no such device, drawn disabled); a click does `Op`.
    Switch(String, fn() -> Option<bool>, Op),
    /// A visible Wi-Fi network and its status text: a click connects (asking for a password when it has no profile),
    /// a right click disconnects or forgets a saved one.
    Wifi(wifi::Net, String),
}

#[derive(Clone, Copy)]
enum Op {
    Res,
    Hz,
    Mute,
    MicMute,
    Orient,
    Scale,
    Hdr,
    Monitor,  // which display the rows below act on
    Topology, // extend / duplicate / one screen only
    Primary,  // make the selected display the main one
    Screen,
    Sleep,
    Plan,
    Radio,  // Wi-Fi on/off
    Hidden, // asks for the name of a hidden network
    Nop, // a live value that does nothing when clicked
    OutDev, // playback device
    InDev,  // recording device
    Night,  // night-light strength
    Proxy,  // asks for the proxy address
    Pac,    // asks for the proxy script address
    Bt,     // Bluetooth radio
    Air,    // airplane mode
    Hot,    // mobile hotspot on/off
    HotName, // asks for the hotspot's network name
    HotPass, // asks for the hotspot's password
    UiLang, // the language of every RustShell program
    Autohide, // the RustShell bar: hidden until the pointer reaches its edge
    MaxHide, // with auto-hide on: a maximized window takes the whole screen and the bar steps aside for it
    BarSize,  // small, normal, large
    IconSize, // the icons of the bar, as a percentage
    BarSide,  // which edge of the screen the bar sits on
    DockMag,  // the hovered Dock icon grows to twice its size
    DockShadow, // a soft shadow under the Dock's icons
    DeskMag,  // the same for the icons of the desktop
    ShadowStr, // how dense the desktop icons' shadow is
    DeskPlate, // how deep the background of a chosen desktop icon is
    DeskFace,  // the family the desktop's icon names are drawn with
    DeskPt,    // their size, in points
    MenuPt,    // the size of the bar's own menu titles and menus, in points (0: the system's menu font)
    Smooth,     // Windows' font smoothing on/off
    SmoothType, // Windows' font smoothing: ClearType (subpixel) or plain grayscale
    Theme,    // the look of the bar and of every RustShell window
    Align,    // app buttons centered (Windows 11) or on the left (Windows 10)
    StartPos, // Start with the app buttons, or alone in the corner
    Stick,    // windows snap to the screen edges and to each other
    PerMon,   // a bar on every monitor
    AltTabMon, // Alt+Tab lists only the windows of this monitor
    Power,    // the restart and shut-down buttons of the bar
    Opacity,  // the bar's transparency
    Glass,    // frosted glass behind the bar (DWM blur)
    Aurora,   // the 炫彩 rainbow mixed into the bar's plate
    Shade,    // how deep the shade under the bar and the desktop boxes is
    FenceShadow, // whether the desktop boxes cast that shade at all (off unless asked for)
    Look,     // a saved look (theme + colours + transparency), applied on a pick
    Every,    // how often the About page's update check runs on its own
    Source,   // where an update is looked for and downloaded from (GitHub, GitCode, a proxy, or an address of one's own)
    SrcUrl,   // asks for that address
    ModsElev, // load mods even when the shell runs elevated (a machine with UAC switched off)
}

/// The languages the drop-down offers, in the order it shows them.
const LANGS: [rustshell_common::Lang; 5] = [rustshell_common::Lang::En, rustshell_common::Lang::Ru, rustshell_common::Lang::Ja, rustshell_common::Lang::Pt, rustshell_common::Lang::Zh];

fn lang_text() -> String {
    lang!().name().to_string()
}

#[derive(Clone)]
enum Cmd {
    Vpn(ext::Vpn),
    CleanTemp,
    EmptyBin,
    Uninstall(String),
    BtPair(String),
    BtUnpair(String),
    BtScan,
    Check,
    Install,
    /// The About page's own two: look for a newer RustShell now, or run the scheduled task that installs it.
    CheckShell,
    UpdateShell,
    /// Ends and starts the bar and the desktop, which is what puts files an update installed to use.
    RestartShell,
    Wallpaper,
    /// Opens Windows' own ClearType tuning wizard (cttune.exe).
    CTune,
    /// Opens a web page in the browser.
    Link(&'static str),
    /// The Windows colour dialog for one of the seven colours of the shared look.
    Color(u8),
    /// The same for all seven and for the transparency.
    ResetColors,
    /// Saves the look on screen as a look of the user's own, or deletes the saved ones, or resets everything.
    SaveLook,
    /// The look on screen as one line of text (to paste into a chat), or a line from somebody else applied here.
    CopyLook,
    PasteLook,
    DelLook,
    ResetAll,
}

const CONFIRM_SECS: u32 = 15;
const WM_MOUSELEAVE: u32 = 0x02A3; // not in windows-sys' enabled modules

struct Page {
    title: String,
    rows: Vec<Row>,
}

#[derive(Default)]
struct App {
    pages: Vec<Page>,
    page: usize,
    dpi: i32,
    fonts: [isize; 6], // see refresh_fonts
    mono: bool,        // the fonts are the monospace ones of the terminal/tiling styles
    pending: u32,      // seconds left to confirm a display change; 0 = nothing to confirm
    drag: Option<audio::Src>, // a volume slider is being dragged
    scroll: i32,       // how far the rows are scrolled up, logical px
    sbar: Option<i32>, // the scrollbar's thumb is being dragged: the pointer's offset from its top, device px
    hover: Option<usize>, // the clickable row under the pointer
    prompt: Option<Prompt>, // the bottom bar asks for a Wi-Fi password or a hidden network's name
    edit: isize,            // its text field (HWND), 0 when no prompt
    brush: isize,           // the field's background brush
    msg: Option<String>,    // a Wi-Fi status shown in the bottom bar
    connecting: Option<(String, String, bool)>, // (SSID, profile, profile made just now): waiting for the result
    ticks: u32,             // network refreshes since start: every 8th also scans
    pick: Option<Pick>,     // an open drop-down list of values
    arr: Option<ArrDrag>,   // a display of the arrangement picture is being dragged
    layout: Vec<display::Mon>, // the displays as the picture shows them
    armed: Option<String>,  // the row (by label) whose destructive action waits for a second click
    nc_hover: Option<u8>,   // the caption button under the pointer: 0 minimise, 1 maximise, 2 close (see nc_paint)
}

/// A display being dragged in the arrangement picture (desktop pixels).
struct ArrDrag {
    idx: usize,
    grab: (i32, i32), // pointer minus the display's corner
    cur: (i32, i32),  // where the corner is now
    moved: bool,
}

/// A drop-down list under a row: the values to choose from, the current one, and its animation.
struct Pick {
    op: Op,
    row: usize,
    items: Vec<String>,
    cur: Option<usize>,
    hover: Option<usize>,
    top: usize, // first visible item when the list is longer than PICK_MAX
    t0: std::time::Instant,
}

const PICK_ROW: i32 = 36;
const PICK_MAX: usize = 8;

enum Prompt {
    Ssid,
    /// The proxy address (false) or the proxy script address (true).
    Proxy(bool),
    /// An 802.1X network: first the user name, then the password.
    EapUser(wifi::Net),
    EapPass(wifi::Net, String),
    /// The network and whether it is a hidden one (then an empty password means an open network).
    Key(wifi::Net, bool),
    /// The mobile hotspot's network name / password.
    HotName,
    HotPass,
    /// The address of an update source of one's own: a release host (`.../releases`) or a proxy prefix.
    SrcUrl,
}
thread_local! { static APP: RefCell<App> = RefCell::new(App::default()) }

fn is_on(val: Option<u32>, on_when: u32, default: u32) -> bool {
    val.unwrap_or(default) == on_when
}

fn row_at(y: i32, top: i32, h: i32, n: usize) -> Option<usize> {
    if y < top {
        return None;
    }
    let i = ((y - top) / h) as usize;
    (i < n).then_some(i)
}

fn os_name(product: &str, build: u32) -> String {
    // the registry still says "Windows 10" on Windows 11
    if build >= 22000 { product.replace("Windows 10", "Windows 11") } else { product.to_string() }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

/// Words that select each page, in the order of `pages()`.
const PAGE_KEYS: [&[&str]; 10] = [&["display"], &["sound"], &["power", "battery", "storage"], &["network", "wifi", "ethernet"], &["bluetooth", "airplane"], &["apps"], &["update"], &["personal", "color", "theme"], &["taskbar", "dock", "tray"], &["about"]];

/// The page a name or an ms-settings: address points at; the first page when nothing matches.
fn page_for(arg: &str) -> usize {
    let a = arg.to_ascii_lowercase();
    PAGE_KEYS.iter().position(|ks| ks.iter().any(|k| a.contains(k))).unwrap_or(0)
}

fn res_text() -> String {
    display::current().map_or("?".into(), |m| format!("{} x {}", m.w, m.h))
}

fn hz_text() -> String {
    display::current().map_or("?".into(), |m| format!("{} Hz", m.hz))
}

fn monitor_text() -> String {
    match display::monitor_info() {
        Some((n, total, name, _)) if total > 1 => format!("{n}/{total} · {name}"),
        Some((_, _, name, _)) => name,
        None => "?".into(),
    }
}

fn topo_text() -> String {
    if display::connected() < 2 {
        return t!("Один экран", "Single display", ja: "単一ディスプレイ", pt: "Tela única", zh: "单显示器").into();
    }
    display::topology().map_or("?".into(), |t| topo_name(t).into())
}

fn topo_name(t: display::Topo) -> &'static str {
    use display::Topo::*;
    match t {
        Extend => t!("Расширить", "Extend", ja: "拡張", pt: "Estender", zh: "扩展"),
        Duplicate => t!("Повторять", "Duplicate", ja: "複製", pt: "Duplicar", zh: "复制"),
        PcOnly => t!("Только этот ПК", "PC screen only", ja: "PC 画面のみ", pt: "Somente a tela do PC", zh: "仅电脑屏幕"),
        SecondOnly => t!("Только второй экран", "Second screen only", ja: "2 番目の画面のみ", pt: "Somente a segunda tela", zh: "仅第二屏幕"),
    }
}

fn primary_text() -> String {
    match display::monitor_info() {
        Some((_, _, _, true)) => t!("Этот дисплей основной", "This is the main display", ja: "これがメイン ディスプレイです", pt: "Esta é a tela principal", zh: "这是主显示器").into(),
        Some(_) => t!("Сделать основным", "Make main", ja: "メインにする", pt: "Tornar principal", zh: "设为主显示器").into(),
        None => "?".into(),
    }
}

fn scale_text() -> String {
    display::scale().map_or("?".into(), |p| format!("{p}%"))
}

fn bar_size_text() -> String {
    [t!("Маленькая", "Small", ja: "小", pt: "Pequena", zh: "小"), t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "标准"), t!("Большая", "Large", ja: "大", pt: "Grande", zh: "大")]
        [rustshell_common::style::bar_size().min(2) as usize]
        .to_string()
}

fn icon_size_text() -> String {
    format!("{}%", rustshell_common::style::icon_size())
}

fn bar_side_text() -> String {
    use rustshell_common::style::Side;
    let names = [t!("Снизу", "Bottom", ja: "下", pt: "Inferior", zh: "底部"), t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧"), t!("Справа", "Right", ja: "右", pt: "Direita", zh: "右侧"), t!("Сверху", "Top", ja: "上", pt: "Superior", zh: "顶部")];
    names[match rustshell_common::style::side() {
        Side::Left => 1,
        Side::Right => 2,
        Side::Top => 3,
        Side::Bottom => 0,
    }]
    .to_string()
}

/// The HDR switch: None (drawn disabled) when the display cannot do HDR.
fn hdr_on() -> Option<bool> {
    display::hdr()
}

/// The names of the looks, in the order of `rustshell_common::style::ALL` (the old gear menu's theme page).
fn theme_names() -> [&'static str; 17] {
    [
        t!("Обычный", "Normal", ja: "通常", pt: "Normal", zh: "正常"),
        t!("Терминал", "Terminal", ja: "ターミナル", pt: "Terminal", zh: "终端"),
        t!("Плавающий док", "Floating dock", ja: "フローティング ドック", pt: "Dock flutuante", zh: "悬浮停靠"),
        t!("Тайлинг", "Tiling", ja: "タイル表示", pt: "Lado a lado", zh: "平铺"),
        t!("Белая дорога", "White road", ja: "白い道", pt: "Estrada branca", zh: "白色道路"),
        t!("Рубин", "Ruby", ja: "ルビー", pt: "Rubi", zh: "红宝石"),
        t!("Полярное сияние", "Aurora", ja: "オーロラ", pt: "Aurora", zh: "极光"),
        t!("Утренний туман", "Morning mist", ja: "朝もや", pt: "Névoa da manhã", zh: "晨雾"),
        "Windows 98",
        "Windows 7",
        t!("Рабочий стол GNOME", "GNOME desktop", ja: "GNOME デスクトップ", pt: "Área de trabalho GNOME", zh: "GNOME 桌面"),
        t!("Рабочий стол Ubuntu", "Ubuntu desktop", ja: "Ubuntu デスクトップ", pt: "Área de trabalho Ubuntu", zh: "Ubuntu 桌面"),
        t!("Рабочий стол KDE Plasma", "KDE Plasma desktop", ja: "KDE Plasma デスクトップ", pt: "Área de trabalho KDE Plasma", zh: "KDE Plasma 桌面"),
        t!("Рабочий стол KDE Plasma (светлый)", "KDE Plasma desktop (light)", ja: "KDE Plasma デスクトップ (ライト)", pt: "Área de trabalho KDE Plasma (clara)", zh: "KDE Plasma 桌面（浅色）"),
        t!("Рабочий стол macOS", "macOS desktop", ja: "macOS デスクトップ", pt: "Área de trabalho macOS", zh: "macOS 桌面"),
        t!("Рабочий стол macOS (тёмный)", "macOS desktop (dark)", ja: "macOS デスクトップ (ダーク)", pt: "Área de trabalho macOS (escura)", zh: "macOS 桌面（深色）"),
        t!("Как в Windows", "Follow Windows", ja: "Windows に合わせる", pt: "Seguir o Windows", zh: "跟随系统"),
    ]
}

fn theme_text() -> String {
    use rustshell_common::style::{style, ALL};
    let k = ALL.iter().position(|&s| s == style()).unwrap_or(0);
    theme_names().get(k).copied().unwrap_or("?").to_string()
}

fn align_text() -> String {
    if rustshell_common::style::align_left() {
        t!("Слева, как в Windows 10", "On the left, like Windows 10", ja: "左 (Windows 10 風)", pt: "À esquerda, como no Windows 10", zh: "靠左，如同 Windows 10")
    } else {
        t!("По центру, как в Windows 11", "Centered, like Windows 11", ja: "中央 (Windows 11 風)", pt: "No centro, como no Windows 11", zh: "居中，如同 Windows 11")
    }
    .to_string()
}

fn start_pos_text() -> String {
    if rustshell_common::style::start_left() {
        t!("Отдельно, в самом углу", "On its own, in the corner", ja: "単独で隅に配置", pt: "Sozinho, no canto", zh: "单独放在角落")
    } else {
        t!("Вместе с кнопками программ", "With the app buttons", ja: "アプリのボタンと一緒", pt: "Junto com os botões dos aplicativos", zh: "与应用按钮在一起")
    }
    .to_string()
}

/// The four depths of the plate behind a chosen desktop icon, named.
fn plate_names() -> [&'static str; 4] {
    [
        t!("Нет", "None", ja: "なし", pt: "Nenhum", zh: "无"),
        t!("Светлая", "Pale", ja: "淡い", pt: "Clara", zh: "淡"),
        t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "标准"),
        t!("Тёмная", "Deep", ja: "濃い", pt: "Escura", zh: "深"),
    ]
}

/// How dense the desktop icons' shadow is: the value the slider-less cycle stands for.
fn shadow_text() -> String {
    let v = rustshell_common::style::icon_shadow_strength();
    let i = rustshell_common::style::SHADOW_STR_STEPS.iter().position(|&s| s == v).unwrap_or(1);
    shadow_names()[i].to_string()
}

fn shadow_names() -> [&'static str; 4] {
    [
        t!("Едва заметная", "Barely there", ja: "ごく薄い", pt: "Quase invisível", zh: "极淡"),
        t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "标准"),
        t!("Заметная", "Firm", ja: "やや強い", pt: "Firme", zh: "明显"),
        t!("Густая", "Deep", ja: "濃い", pt: "Densa", zh: "浓重"),
    ]
}

/// How deep the shade under the plates is (the floating bar and the desktop boxes): the value the cycle stands for.
fn shade_text() -> String {
    let v = rustshell_common::style::plate_shadow();
    let i = rustshell_common::style::PLATE_SHADOW_STEPS.iter().position(|&s| s == v).unwrap_or(2);
    shade_names()[i].to_string()
}

fn shade_names() -> [&'static str; 4] {
    [
        t!("Нет", "None", ja: "なし", pt: "Nenhuma", zh: "关闭"),
        t!("Лёгкая", "Faint", ja: "薄い", pt: "Leve", zh: "浅"),
        t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "标准"),
        t!("Глубокая", "Deep", ja: "深い", pt: "Densa", zh: "深"),
    ]
}

fn plate_text() -> String {
    let v = rustshell_common::style::desk_plate();
    let i = rustshell_common::style::PLATE_STEPS.iter().position(|&s| s == v).unwrap_or(2);
    plate_names()[i].to_string()
}

/// The face of the desktop's names: "the shell's own" when the setting is empty, else the family itself (a face typed
/// into desk-font.txt by hand shows as it is, even when the list does not offer it).
fn face_text() -> String {
    let f = rustshell_common::style::desk_face();
    if f.is_empty() { t!("Как в оболочке", "Same as the shell", ja: "シェルと同じ", pt: "Como o shell", zh: "跟随系统").to_string() } else { f }
}

fn face_names() -> Vec<String> {
    rustshell_common::style::FACES.iter().map(|f| if f.is_empty() { t!("Как в оболочке", "Same as the shell", ja: "シェルと同じ", pt: "Como o shell", zh: "跟随系统").to_string() } else { (*f).to_string() }).collect()
}

fn desk_pt_text() -> String {
    format!("{} pt", rustshell_common::style::desk_pt())
}

/// The bar's menu size: "跟随系统" when the setting is 0, else the pinned size.
fn menu_pt_text() -> String {
    match rustshell_common::style::menu_pt() {
        0 => t!("Как в системе", "Same as the system", ja: "システムと同じ", pt: "Como o sistema", zh: "跟随系统").to_string(),
        p => format!("{p} pt"),
    }
}

/// Windows' font smoothing as it is in force: 2 = ClearType, 1 = grayscale, 0 = off (the third is not offered here; the
/// switch above the row turns it off). The value is REG_SZ, hence `sys::num`.
fn smooth_type() -> u32 {
    let v = sys::num(HKEY_CURRENT_USER, SMOOTH_KEY, "FontSmoothingType").unwrap_or(2);
    if v == 1 { 1 } else { 2 }
}

fn smooth_on() -> bool {
    sys::num(HKEY_CURRENT_USER, SMOOTH_KEY, "FontSmoothing").unwrap_or(2) != 0
}

fn set_smooth_on(on: bool) {
    sys::set_hkcu_string(SMOOTH_KEY, "FontSmoothing", if on { "2" } else { "0" });
    sys::font_smoothing_changed();
}

fn smooth_type_names() -> [&'static str; 2] {
    [t!("ClearType (субпиксельное)", "ClearType (subpixel)", ja: "ClearType (サブピクセル)", pt: "ClearType (subpixel)", zh: "ClearType（次像素）"), t!("Сглаженное, в оттенках серого", "Smoothed, in grayscale", ja: "グレースケールでスムージング", pt: "Suavizado, em tons de cinza", zh: "灰度平滑")]
}

fn set_smooth_type(t: u32) {
    // choosing a method means wanting smoothing: a machine where it was off gets it back on with this click
    sys::set_hkcu_dword(SMOOTH_KEY, "FontSmoothingType", t);
    sys::set_hkcu_string(SMOOTH_KEY, "FontSmoothing", "2");
    sys::font_smoothing_changed();
}

/// The method, or that there is none while the switch above is off.
fn smooth_type_text() -> String {
    if !smooth_on() {
        return t!("Выключено", "Off", ja: "オフ", pt: "Desligado", zh: "已关闭").to_string();
    }
    smooth_type_names()[usize::from(smooth_type() != 2)].to_string()
}

fn opacity_text() -> String {    let v = rustshell_common::style::bar_opacity();
    if v == 100 { t!("100 %, без прозрачности", "100 %, solid", ja: "100 %、不透明", pt: "100 %, sólida", zh: "100 %，不透明").to_string() } else { format!("{v} %") }
}

/// The look that is on screen now, named, beside how many looks the list offers (the palettes that ship and the ones the
/// user saved).
fn look_text() -> String {
    let list = rustshell_common::style::all_themes();
    if list.is_empty() {
        return t!("Пока пусто", "None yet", ja: "まだありません", pt: "Nenhum ainda", zh: "暂无").to_string();
    }
    let cur = rend_cur_name(&list);
    // The list is the shipped palettes plus the user's own, and saying "21 saved" when 14 of those came with the release
    // would be a lie: the two are counted apart.
    let ship = rustshell_common::style::shipped_themes().len();
    let mine = list.len().saturating_sub(ship);
    format!(
        "{} · {}",
        cur,
        tf!("{} в поставке, {} своих", "{} shipped, {} of yours", ja: "{} 同梱、{} 自作", pt: "{} incluídos, {} seus", zh: "内置 {} · 已存 {}", ship, mine)
    )
}

/// The name of the palette the screen's colours match, or "свои цвета" when they match none of them.
fn rend_cur_name(list: &[rustshell_common::style::Theme]) -> String {
    use rustshell_common::style::{bar_opacity, style, Theme};
    let now = Theme { name: String::new(), style: style(), colors: rustshell_common::style::custom_colors().unwrap_or([u32::MAX; 8]), opacity: bar_opacity(), aurora: rustshell_common::style::aurora() };
    list.iter().find(|t| t.style == now.style && t.colors == now.colors && t.opacity.abs_diff(now.opacity) <= 5).map(|t| t.name.clone()).unwrap_or_else(|| t!("Свои цвета", "Own colours", ja: "独自の色", pt: "Cores próprias", zh: "自定义配色").to_string())
}

/// A colour as `#RRGGBB` (the eight of the shared look, read in the order the colours page lists them).
fn color_text(i: usize) -> String {
    let c = color_at(i);
    format!("#{:02X}{:02X}{:02X}", c & 255, c >> 8 & 255, c >> 16 & 255)
}

/// One of the eight colours the bar uses, in the order the colours page lists them.
fn color_at(i: usize) -> u32 {
    let p = rustshell_common::style::pal();
    [p.bg, p.line, p.hover, p.active, p.accent, p.text, p.dim, p.icon][i.min(7)]
}

fn orient_text() -> String {
    display::orientation().and_then(|o| orient_names().get(o as usize).copied()).unwrap_or("?").into()
}

fn orient_names() -> [&'static str; 4] {
    [t!("Альбомная", "Landscape", ja: "横", pt: "Paisagem", zh: "横向"), t!("Книжная", "Portrait", ja: "縦", pt: "Retrato", zh: "纵向"), t!("Альбомная (перевёрнутая)", "Landscape (flipped)", ja: "横 (反転)", pt: "Paisagem (invertida)", zh: "横向（翻转）"), t!("Книжная (перевёрнутая)", "Portrait (flipped)", ja: "縦 (反転)", pt: "Retrato (invertido)", zh: "纵向（翻转）")]
}

/// Where Windows keeps the font-smoothing switch: `FontSmoothing` 2 = on, 0 = off (any non-zero counts as on).
const SMOOTH_KEY: &str = r"Control Panel\Desktop";

/// Rows whose value is picked from a list (the others act on a click). Screen modes need a second screen.
fn listed(op: Op) -> bool {
    matches!(op, Op::Res | Op::Hz | Op::Orient | Op::Scale | Op::Monitor | Op::Plan | Op::Screen | Op::Sleep | Op::OutDev | Op::InDev | Op::Night | Op::UiLang | Op::BarSize | Op::IconSize | Op::BarSide | Op::ShadowStr | Op::Shade | Op::DeskPlate | Op::DeskFace | Op::DeskPt | Op::MenuPt | Op::SmoothType)
        || matches!(op, Op::Theme | Op::Align | Op::StartPos | Op::Opacity | Op::Look | Op::Every | Op::Source)
        || (matches!(op, Op::Topology) && display::connected() > 1)
}

/// The values a list offers and the index of the current one. None when there is nothing to choose.
fn choices(op: Op) -> Option<(Vec<String>, Option<usize>)> {
    let list = match op {
        Op::UiLang => (LANGS.iter().map(|l| l.name().to_string()).collect(), LANGS.iter().position(|l| *l == lang!())),
        Op::Res => {
            let (modes, c) = (display::modes(), display::current()?);
            let r = display::resolutions(&modes);
            (r.iter().map(|(w, h)| format!("{w} x {h}")).collect(), r.iter().position(|&x| x == (c.w, c.h)))
        }
        Op::Hz => {
            let (modes, c) = (display::modes(), display::current()?);
            let r = display::rates_at(&modes, c);
            (r.iter().map(|h| format!("{h} Hz")).collect(), r.iter().position(|&h| h == c.hz))
        }
        Op::Orient => (orient_names().iter().map(|s| s.to_string()).collect(), display::orientation().map(|o| o as usize)),
        Op::Scale => {
            let (v, i) = display::scales()?;
            (v.iter().map(|p| format!("{p}%")).collect(), Some(i))
        }
        Op::Monitor => (display::monitor_names(), Some(display::selected_index())),
        Op::Topology if display::connected() > 1 => {
            let cur = display::topology();
            (display::Topo::ALL.iter().map(|&t| topo_name(t).to_string()).collect(), display::Topo::ALL.iter().position(|&t| Some(t) == cur))
        }
        Op::OutDev | Op::InDev => {
            let d = audio::devices(matches!(op, Op::InDev));
            (d.iter().map(|d| d.name.clone()).collect(), d.iter().position(|d| d.default))
        }
        Op::Night => (night_labels(), ext::NIGHT_STEPS.iter().position(|&k| k == ext::night_kelvin())),
        Op::Plan => power::plans(),
        Op::Screen => power::timeouts(power::Timeout::Screen),
        Op::Sleep => power::timeouts(power::Timeout::Sleep),
        // the three of the RustShell bar: the same choices its gear menu offers
        Op::BarSize => (
            [t!("Маленькая", "Small", ja: "小", pt: "Pequena", zh: "小"), t!("Обычная", "Normal", ja: "標準", pt: "Normal", zh: "标准"), t!("Большая", "Large", ja: "大", pt: "Grande", zh: "大")].iter().map(|s| s.to_string()).collect(),
            Some(rustshell_common::style::bar_size().min(2) as usize),
        ),
        Op::IconSize => {
            let v: Vec<u8> = (50..=100).step_by(10).collect();
            (v.iter().map(|p| format!("{p}%")).collect(), v.iter().position(|&p| p == rustshell_common::style::icon_size()))
        }
        Op::BarSide => {
            use rustshell_common::style::Side::*;
            let cur = match rustshell_common::style::side() {
                Bottom => 0,
                Left => 1,
                Right => 2,
                Top => 3,
            };
            let names = [t!("Снизу", "Bottom", ja: "下", pt: "Inferior", zh: "底部"), t!("Слева", "Left", ja: "左", pt: "Esquerda", zh: "左侧"), t!("Справа", "Right", ja: "右", pt: "Direita", zh: "右侧"), t!("Сверху", "Top", ja: "上", pt: "Superior", zh: "顶部")];
            (names.iter().map(|s| s.to_string()).collect(), Some(cur))
        }
        Op::Theme => {
            use rustshell_common::style::{style, ALL};
            (theme_names().iter().map(|s| s.to_string()).collect(), ALL.iter().position(|&s| s == style()))
        }
        Op::StartPos | Op::Opacity | Op::Look | Op::Align | Op::Every => choices_of(op)?,
        // where an update comes from: the list, each entry naming what it does
        Op::Source => {
            use rustshell_common::updatesrc::SOURCES;
            let names = SOURCES.iter().map(|id| source_name(id).to_string()).collect();
            let cur = rustshell_common::updatesrc::chosen();
            (names, SOURCES.iter().position(|id| *id == cur).or(Some(0)))
        }
        Op::ShadowStr => {
            use rustshell_common::style::SHADOW_STR_STEPS;
            let cur = rustshell_common::style::icon_shadow_strength();
            (shadow_names().iter().map(|s| s.to_string()).collect(), SHADOW_STR_STEPS.iter().position(|&s| s == cur))
        }
        Op::Shade => {
            use rustshell_common::style::PLATE_SHADOW_STEPS;
            let cur = rustshell_common::style::plate_shadow();
            (shade_names().iter().map(|s| s.to_string()).collect(), PLATE_SHADOW_STEPS.iter().position(|&s| s == cur))
        }
        Op::DeskPlate => {
            use rustshell_common::style::PLATE_STEPS;
            let cur = rustshell_common::style::desk_plate();
            (plate_names().iter().map(|s| s.to_string()).collect(), PLATE_STEPS.iter().position(|&s| s == cur))
        }
        Op::DeskFace => {
            let cur = rustshell_common::style::desk_face();
            (face_names(), rustshell_common::style::FACES.iter().position(|f| *f == cur))
        }
        Op::DeskPt => {
            use rustshell_common::style::PT_STEPS;
            let cur = rustshell_common::style::desk_pt();
            (PT_STEPS.iter().map(|p| format!("{p} pt")).collect(), PT_STEPS.iter().position(|&p| p == cur))
        }
        Op::MenuPt => {
            use rustshell_common::style::{menu_pt, MENU_STEPS};
            let cur = menu_pt();
            let names = MENU_STEPS
                .iter()
                .map(|&p| if p == 0 { t!("Как в системе", "Same as the system", ja: "システムと同じ", pt: "Como o sistema", zh: "跟随系统").to_string() } else { format!("{p} pt") })
                .collect();
            (names, MENU_STEPS.iter().position(|&p| p == cur))
        }
        Op::SmoothType => (smooth_type_names().iter().map(|s| s.to_string()).collect(), Some(usize::from(smooth_type() != 2))),
        _ => return None,
    };
    (!list.0.is_empty()).then_some(list)
}

/// The two-value lists of the bar's page (kept out of the `match` above so every arm stays short).
fn choices_of(op: Op) -> Option<(Vec<String>, Option<usize>)> {
    Some(match op {
        Op::Align => {
            let names = [
                t!("По центру, как в Windows 11", "Centered, like Windows 11", ja: "中央 (Windows 11 風)", pt: "No centro, como no Windows 11", zh: "居中，如同 Windows 11"),
                t!("Слева, как в Windows 10", "On the left, like Windows 10", ja: "左 (Windows 10 風)", pt: "À esquerda, como no Windows 10", zh: "靠左，如同 Windows 10"),
            ];
            (names.iter().map(|s| s.to_string()).collect(), Some(usize::from(rustshell_common::style::align_left())))
        }
        Op::StartPos => {
            let names = [
                t!("Вместе с кнопками программ", "With the app buttons", ja: "アプリのボタンと一緒", pt: "Junto com os botões dos aplicativos", zh: "与应用按钮在一起"),
                t!("Отдельно, в самом углу", "On its own, in the corner", ja: "単独で隅に配置", pt: "Sozinho, no canto", zh: "单独放在角落"),
            ];
            (names.iter().map(|s| s.to_string()).collect(), Some(usize::from(rustshell_common::style::start_left())))
        }
        Op::Opacity => {
            let v: [u8; 5] = [100, 85, 70, 55, 40];
            let cur = rustshell_common::style::bar_opacity();
            (v.iter().map(|p| format!("{p} %")).collect(), v.iter().position(|&p| p == cur))
        }
        Op::Look => {
            // the palettes that ship first, then the looks saved on this machine (a saved look of the same name replaces
            // the shipped one, so a palette can be tuned and still be found here)
            let list = rustshell_common::style::all_themes();
            (list.iter().map(|th| th.name.clone()).collect(), None)
        }
        Op::Every => (every_names().iter().map(|s| s.to_string()).collect(), Some(rustshell_common::updatecheck::interval())),
        _ => return None,
    })
}

/// Applies entry `i` of `choices(op)`. Display modes are temporary until confirmed (the 15 s countdown in the bottom bar).
unsafe fn choose(hwnd: HWND, op: Op, i: usize) {
    let confirm = || unsafe {
        APP.with_borrow_mut(|a| a.pending = CONFIRM_SECS);
        SetTimer(hwnd, 1, 1000, None);
    };
    let (modes, cur) = (display::modes(), display::current());
    match (op, cur) {
        (Op::Res, Some(c)) => {
            if let Some(&(w, h)) = display::resolutions(&modes).get(i) {
                let m = display::with_res(&modes, c, w, h);
                if m != c && display::apply(m, false) {
                    confirm();
                }
            }
        }
        (Op::Hz, Some(c)) => {
            if let Some(&hz) = display::rates_at(&modes, c).get(i) {
                if hz != c.hz && display::apply(display::Mode { hz, ..c }, false) {
                    confirm();
                }
            }
        }
        (Op::Orient, _) if display::orientation() != Some(i as u32) && display::set_orientation(i as u32, false) => confirm(),
        (Op::Scale, _) => drop(display::set_scale_index(i)),
        (Op::Monitor, _) => display::select_monitor(i),
        (Op::UiLang, _) => {
            if let Some(&l) = LANGS.get(i) {
                if l != lang!() {
                    let written = rustshell_common::set_lang(l);
                    // the titles and rows of this window are read again right away; the other programs follow the broadcast
                    APP.with_borrow_mut(|a| a.pages = pages());
                    unsafe { refresh_page(hwnd) };
                    note(if written {
                        t!(
                            "Язык изменён во всех программах RustShell.",
                            "Language changed in every RustShell program.",
                            ja: "すべての RustShell プログラムの言語を変更しました。",
                            pt: "Idioma alterado em todos os programas da RustShell.",
                            zh: "所有 RustShell 程序的语言都已切换。"
                        )
                    } else {
                        t!(
                            "Язык переключён только в этом окне: %ProgramData%\\RustShell\\lang.txt защищён от записи. Запустите установщик от имени администратора, чтобы он применился везде.",
                            "Only this window switched: %ProgramData%\\RustShell\\lang.txt could not be written. Run the installer as administrator to apply the language everywhere.",
                            ja: "このウィンドウだけが切り替わりました: %ProgramData%\\RustShell\\lang.txt に書き込めません。すべてに反映するにはインストーラーを管理者として実行してください。",
                            pt: "Somente esta janela mudou: não foi possível gravar %ProgramData%\\RustShell\\lang.txt. Execute o instalador como administrador para aplicar o idioma em todos.",
                            zh: "只有这个窗口切换了：无法写入 %ProgramData%\\RustShell\\lang.txt。请以管理员身份运行安装程序，才能让所有程序都生效。"
                        )
                    }.to_string());
                }
            }
        }
        (Op::Topology, _) => {
            if display::Topo::ALL.get(i).is_some_and(|&t| display::set_topology_to(t)) {
                confirm();
            }
        }
        (Op::OutDev | Op::InDev, _) => {
            if let Some(d) = audio::devices(matches!(op, Op::InDev)).get(i) {
                audio::set_default(&d.id);
            }
        }
        (Op::Night, _) => ext::set_night(ext::NIGHT_STEPS.get(i).copied().unwrap_or(0)),
        (Op::Plan, _) => power::set_plan(i),
        (Op::BarSize, _) => rustshell_common::style::set_bar_size(i as u8),
        (Op::IconSize, _) => rustshell_common::style::set_icon_size((50 + (i.min(5) as u8) * 10) as u8),
        (Op::BarSide, _) => {
            use rustshell_common::style::Side;
            rustshell_common::style::set_side([Side::Bottom, Side::Left, Side::Right, Side::Top][i.min(3)]);
        }
        (Op::Theme, _) => {
            if let Some(&s) = rustshell_common::style::ALL.get(i) {
                rustshell_common::style::set_style(s);
                // the dock only exists with the bar at the top (the two would fight over the bottom edge), so choosing a
                // macOS look puts the bar where macOS keeps it and the dock appears on its own
                if matches!(s, rustshell_common::style::Style::Macos | rustshell_common::style::Style::MacosDark | rustshell_common::style::Style::Auto) {
                    rustshell_common::style::set_side(rustshell_common::style::Side::Top);
                }
                // the 炫彩 underlay belongs to the macOS dark looks: picked with one, it comes on, picked with any other, it goes
                rustshell_common::style::follow_aurora();
                rustshell_common::style::reload(); // this window at once; the bar, the desktop and the dock on their watch tick
                refresh_fonts(); // a terminal look is monospace
                sync_system(Some(s), None); // Windows wears the same day or night the new look does
                unsafe { SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED) };
            }
        }
        (Op::Align, _) => rustshell_common::style::set_align_left(i == 1),
        (Op::StartPos, _) => rustshell_common::style::set_start_left(i == 1),
        (Op::Opacity, _) => rustshell_common::style::set_bar_opacity([100, 85, 70, 55, 40][i.min(4)]),
        (Op::Look, _) => {
            if let Some(th) = rustshell_common::style::all_themes().get(i) {
                th.apply();
                settle_aurora(); // the rainbow belongs to the dark macOS looks: on there, off everywhere else
                rustshell_common::style::reload();
                refresh_fonts();
                sync_system(Some(th.style), th.colors.get(4).copied()); // a saved look carries Windows along too
                unsafe { SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED) };
            }
        }
        (Op::Screen, _) => power::set_timeout(power::Timeout::Screen, i),
        (Op::Sleep, _) => power::set_timeout(power::Timeout::Sleep, i),
        (Op::Every, _) => rustshell_common::updatecheck::set_interval(i),
        (Op::Source, _) => {
            use rustshell_common::updatesrc::SOURCES;
            rustshell_common::updatesrc::set_chosen(SOURCES.get(i).copied().unwrap_or("auto"));
            // a source of one's own is only a source once there is an address: ask for it right away
            if SOURCES.get(i) == Some(&"custom") && rustshell_common::updatesrc::custom().trim().is_empty() {
                unsafe { open_prompt(hwnd, Prompt::SrcUrl) };
            }
        }
        (Op::ShadowStr, _) => rustshell_common::style::set_icon_shadow_strength(*rustshell_common::style::SHADOW_STR_STEPS.get(i).unwrap_or(&rustshell_common::style::SHADOW_STR_DEFAULT)),
        // a depth change is picked up by the bar and by the desktop's boxes on their next paint: nothing to restart
        (Op::Shade, _) => rustshell_common::style::set_plate_shadow(*rustshell_common::style::PLATE_SHADOW_STEPS.get(i).unwrap_or(&rustshell_common::style::PLATE_SHADOW_DEFAULT)),
        (Op::DeskPlate, _) => rustshell_common::style::set_desk_plate(*rustshell_common::style::PLATE_STEPS.get(i).unwrap_or(&rustshell_common::style::PLATE_DEFAULT)),
        (Op::DeskFace, _) => rustshell_common::style::set_desk_face(rustshell_common::style::FACES.get(i).copied().unwrap_or("")),
        (Op::DeskPt, _) => rustshell_common::style::set_desk_pt(*rustshell_common::style::PT_STEPS.get(i).unwrap_or(&rustshell_common::style::PT_DEFAULT)),
        (Op::MenuPt, _) => rustshell_common::style::set_menu_pt(*rustshell_common::style::MENU_STEPS.get(i).unwrap_or(&rustshell_common::style::MENU_DEFAULT)),
        (Op::SmoothType, _) => set_smooth_type(if i == 0 { 2 } else { 1 }),
        _ => {}
    }
}

unsafe fn open_pick(hwnd: HWND, op: Op, row: usize) {
    let Some((items, cur)) = choices(op) else { return };
    let top = cur.unwrap_or(0).saturating_sub(PICK_MAX / 2).min(items.len().saturating_sub(PICK_MAX));
    APP.with_borrow_mut(|a| a.pick = Some(Pick { op, row, items, cur, hover: cur, top, t0: std::time::Instant::now() }));
    unsafe { SetTimer(hwnd, 4, 15, None) }; // animation frames
}

/// Where the open list sits (device px), how many items show, and whether it opens downward from its row.
fn pick_geom(a: &App, cw: i32, ch: i32) -> Option<(RECT, usize, bool)> {
    let pk = a.pick.as_ref()?;
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let (cl, cr) = col(cw, a.dpi);
    let scroll = a.scroll.min(max_scroll(a.pages.get(a.page).map_or(0, |pg| pg.rows.len()), ch * 96 / a.dpi.max(1)));
    let row_top = p(ROWS_TOP + ROW_H * pk.row as i32 - scroll);
    let n = pk.items.len().min(PICK_MAX);
    let (w, h) = (p(280).min(cr - cl), p(12 + PICK_ROW * n as i32));
    let left = cr - w - p(6);
    let down = row_top + p(ROW_H) + h + p(12) <= ch || row_top - h < p(12);
    let top = if down { row_top + p(ROW_H) - p(2) } else { row_top - h + p(2) };
    Some((RECT { left, top, right: left + w, bottom: top + h }, n, down))
}

/// The list item under (x, y), as an index into its items.
fn pick_item(a: &App, cw: i32, ch: i32, x: i32, y: i32) -> Option<usize> {
    let (r, n, _) = pick_geom(a, cw, ch)?;
    let row = a.dpi * PICK_ROW / 96;
    let pad = a.dpi * 6 / 96;
    (x >= r.left && x < r.right && y >= r.top + pad && y < r.top + pad + row * n as i32).then(|| a.pick.as_ref().unwrap().top + ((y - r.top - pad) / row) as usize)
}

fn night_labels() -> Vec<String> {
    ext::NIGHT_STEPS
        .iter()
        .map(|&k| match k {
            0 => t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "关").to_string(),
            5500 => tf!("Слабый · {} K", "Low · {} K", ja: "弱 · {} K", pt: "Fraco · {} K", zh: "弱 · {} K", k),
            4800 => tf!("Средний · {} K", "Medium · {} K", ja: "中 · {} K", pt: "Médio · {} K", zh: "中 · {} K", k),
            4200 => tf!("Сильный · {} K", "Strong · {} K", ja: "強 · {} K", pt: "Forte · {} K", zh: "强 · {} K", k),
            _ => tf!("Максимальный · {} K", "Maximum · {} K", ja: "最大 · {} K", pt: "Máximo · {} K", zh: "最高 · {} K", k),
        })
        .collect()
}

fn out_dev_text() -> String {
    audio::default_name(false)
}

fn in_dev_text() -> String {
    audio::default_name(true)
}

fn bt_on() -> Option<bool> {
    bt::state().bt
}

fn air_on() -> Option<bool> {
    bt::state().air
}

fn hot_on() -> Option<bool> {
    hotspot::state().on
}

fn hot_name() -> String {
    hotspot::state().ssid
}

fn hot_pass() -> String {
    hotspot::state().pass
}

fn screen_text() -> String {
    power::timeout_text(power::Timeout::Screen)
}

fn sleep_text() -> String {
    power::timeout_text(power::Timeout::Sleep)
}

const NET_PAGE: usize = 3;
const BT_PAGE: usize = 4;
const APPS_PAGE: usize = 5;
const WU_PAGE: usize = 6;

// These two are read and written by the threads that read the pages, so they are not thread-local. `EXPANDED` holds the
// adapter whose details show; `RADIO` holds bit 0 = known, bit 1 = the software switch is on, bit 2 = the hardware one is.
static EXPANDED: Mutex<Option<String>> = Mutex::new(None);

/// The Wi-Fi radio as the last read of the network page found it (see `EXPANDED`).
static RADIO: AtomicU32 = AtomicU32::new(0);

/// The Wi-Fi switch: None (drawn disabled) without an adapter or with the hardware switch off.
fn radio_on() -> Option<bool> {
    let r = RADIO.load(Ordering::SeqCst);
    (r & 4 != 0).then(|| r & 2 != 0)
}

fn sound_muted() -> Option<bool> {
    audio::muted(false)
}

fn mic_muted() -> Option<bool> {
    audio::muted(true)
}

/// Lit bars (1..=4) for a WLAN signal quality (0..=100).
fn bars(q: u32) -> u32 {
    match q {
        0..=19 => 1,
        20..=44 => 2,
        45..=69 => 3,
        _ => 4,
    }
}

fn wifi_note(n: &wifi::Net) -> String {
    use wifi::Sec::*;
    match (n.connected, &n.profile, n.sec) {
        (true, ..) => t!("Подключено  ·  правый клик: отключить, забыть", "Connected  ·  right click: disconnect, forget", ja: "接続済み  ·  右クリック: 切断、削除", pt: "Conectado  ·  botão direito: desconectar, esquecer", zh: "已连接  ·  右键：断开、忘记").into(),
        (_, Some(_), _) => t!("Сохранена", "Saved", ja: "保存済み", pt: "Salva", zh: "已保存").into(),
        (_, _, None) if n.eap.is_some() => t!("Корпоративная (802.1X)  ·  имя и пароль", "Enterprise (802.1X)  ·  user name and password", ja: "エンタープライズ (802.1X)  ·  ユーザー名とパスワード", pt: "Empresarial (802.1X)  ·  nome de usuário e senha", zh: "企业级 (802.1X)  ·  用户名和密码").into(),
        (_, _, None) => t!("Корпоративная, сертификатом: не поддерживается", "Enterprise with certificates: not supported", ja: "証明書を使うエンタープライズ: 非対応", pt: "Empresarial com certificados: sem suporte", zh: "证书认证的企业级网络：不支持").into(),
        (_, _, Some(Open | Owe)) => t!("Открытая сеть", "Open network", ja: "オープン ネットワーク", pt: "Rede aberta", zh: "开放网络").into(),
        (_, _, Some(s)) => {
            let kind = match s {
                Wep { .. } => "WEP",
                Wpa { .. } => "WPA",
                Wpa3 => "WPA3",
                _ => "WPA2",
            };
            tf!("Защищена  ·  {}", "Secured  ·  {}", ja: "セキュリティ保護あり  ·  {}", pt: "Protegida  ·  {}", zh: "已加密  ·  {}", kind)
        }
    }
}

/// Adapters with their addresses, Wi-Fi on/off, the visible networks, then the system pages for VPN and proxy.
fn network_rows() -> Vec<Row> {
    let mut rows = vec![];
    let adapters = net::cached().unwrap_or_default();
    if adapters.is_empty() {
        // the read runs on its own thread (it can stall for seconds); the page fills in when it is done
        rows.push(Row::Info(t!("Подключения", "Connections", ja: "接続", pt: "Conexões", zh: "连接").into(), t!("чтение…", "reading…", ja: "読み取り中…", pt: "lendo…", zh: "正在读取…").into()));
        if !net::reading() {
            net::refresh(ping); // one read at a time: this very page is drawn again when it lands
        }
    }
    if !adapters.is_empty() {
        rows.push(Row::Header(t!("Подключения", "Connections", ja: "接続", pt: "Conexões", zh: "连接").into()));
    }
    for a in adapters {
        let open = EXPANDED.lock().map(|e| e.as_deref() == Some(a.name.as_str())).unwrap_or(false);
        let details = if open { a.details() } else { vec![] };
        rows.push(Row::Adapter(a, open));
        rows.extend(details.into_iter().map(|(l, v)| Row::Info(l, v)));
    }
    let radio = wifi::radio();
    RADIO.store(radio.map_or(0, |(s, h)| 1 | (s as u32) << 1 | (h as u32) << 2), Ordering::SeqCst);
    if let Some((_, hw)) = radio {
        rows.push(Row::Header("Wi-Fi".into()));
        let label = if hw { "Wi-Fi".into() } else { t!("Wi-Fi выключен кнопкой на устройстве", "Wi-Fi is off by the hardware switch", ja: "Wi-Fi がハードウェア スイッチでオフになっています", pt: "O Wi-Fi está desligado pela chave de hardware", zh: "Wi-Fi 已被硬件开关关闭").into() };
        rows.push(Row::Switch(label, radio_on, Op::Radio));
        for n in wifi::list().into_iter().take(12) {
            let note = wifi_note(&n);
            rows.push(Row::Wifi(n, note));
        }
        if radio.is_some_and(|r| r.0 && r.1) {
            rows.push(Row::Cycle(t!("Другая сеть…", "Other network…", ja: "その他のネットワーク…", pt: "Outra rede…", zh: "其他网络…").into(), String::new, Op::Hidden));
        }
    }
    rows.push(Row::Header(t!("Мобильная точка доступа", "Mobile hotspot", ja: "モバイル ホットスポット", pt: "Hotspot móvel", zh: "移动热点").into()));
    let hs = hotspot::state();
    let label = if hs.on.is_some() { t!("Раздавать интернет по Wi-Fi", "Share the internet over Wi-Fi", ja: "Wi-Fi でインターネットを共有", pt: "Compartilhar a internet por Wi-Fi", zh: "通过 Wi-Fi 共享网络") } else { t!("Точка доступа: нет подключения к интернету для раздачи", "Hotspot: no internet connection to share", ja: "ホットスポット: 共有できるインターネット接続がありません", pt: "Hotspot: sem conexão com a internet para compartilhar", zh: "移动热点：没有可共享的互联网连接") };
    rows.push(Row::Switch(label.into(), hot_on, Op::Hot));
    if hs.on.is_some() {
        rows.push(Row::Cycle(t!("Имя сети", "Network name", ja: "ネットワーク名", pt: "Nome da rede", zh: "网络名称").into(), hot_name, Op::HotName));
        rows.push(Row::Cycle(t!("Пароль сети", "Network password", ja: "ネットワーク パスワード", pt: "Senha da rede", zh: "网络密码").into(), hot_pass, Op::HotPass));
    }
    if !hs.note.is_empty() {
        rows.push(Row::Info(t!("Последняя ошибка", "Last error", ja: "最後のエラー", pt: "Último erro", zh: "上次错误").into(), hs.note));
    }
    rows.push(Row::Header("VPN".into()));
    let vpns = ext::vpns();
    if vpns.is_empty() {
        rows.push(Row::Info(t!("VPN-подключения", "VPN connections", ja: "VPN 接続", pt: "Conexões VPN", zh: "VPN 连接").into(), t!("не настроены", "none set up", ja: "未設定", pt: "nenhuma configurada", zh: "尚未设置").into()));
    }
    for v in vpns {
        let state = if v.on { t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接") } else { t!("Отключено", "Disconnected", ja: "切断", pt: "Desconectado", zh: "已断开") };
        rows.push(Row::Item(v.name.clone(), state.into(), Cmd::Vpn(v)));
    }
    rows.push(Row::Header(t!("Прокси-сервер", "Proxy", ja: "プロキシ", pt: "Proxy", zh: "代理").into()));
    rows.push(toggle_row(t!("Использовать прокси-сервер", "Use a proxy server", ja: "プロキシ サーバーを使う", pt: "Usar um servidor proxy", zh: "使用代理服务器"), ext::INET, "ProxyEnable", 1, 0));
    rows.push(Row::Cycle(t!("Адрес прокси-сервера", "Proxy address", ja: "プロキシ アドレス", pt: "Endereço do proxy", zh: "代理地址").into(), ext::proxy_text, Op::Proxy));
    rows.push(Row::Cycle(t!("Скрипт настройки (PAC)", "Setup script (PAC)", ja: "セットアップ スクリプト (PAC)", pt: "Script de configuração (PAC)", zh: "设置脚本 (PAC)").into(), ext::pac_text, Op::Pac));
    rows
}

fn toggle_row(label: &str, key: &'static str, name: &'static str, on_when: u32, default: u32) -> Row {
    // the two states have to differ: a switch is 0/1 or 2/0, but Windows' dark-theme ones are 1/0 read the other way round --
    // their "on" is 0 (0 means dark), so their "off" is 1. Anything whose "on" is not 0 keeps 0 for "off"
    Row::Toggle { label: label.into(), key, name, on_when, default, off: u32::from(on_when == 0) }
}

fn display_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let mut rows = vec![head(t!("Дисплеи", "Displays", ja: "ディスプレイ", pt: "Telas", zh: "显示器"))];
    if display::layout().len() > 1 {
        rows.extend((0..4).map(Row::Arrange));
    }
    rows.extend([
        Row::Cycle(t!("Дисплей", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器").into(), monitor_text, Op::Monitor),
        Row::Cycle(t!("Несколько экранов", "Multiple displays", ja: "複数のディスプレイ", pt: "Várias telas", zh: "多显示器").into(), topo_text, Op::Topology),
        Row::Cycle(t!("Основной дисплей", "Main display", ja: "メイン ディスプレイ", pt: "Tela principal", zh: "主显示器").into(), primary_text, Op::Primary),
        head(t!("Выбранный дисплей", "Selected display", ja: "選択したディスプレイ", pt: "Tela selecionada", zh: "所选显示器")),
        Row::Cycle(t!("Разрешение", "Resolution", ja: "解像度", pt: "Resolução", zh: "分辨率").into(), res_text, Op::Res),
        Row::Cycle(t!("Частота обновления", "Refresh rate", ja: "リフレッシュ レート", pt: "Taxa de atualização", zh: "刷新率").into(), hz_text, Op::Hz),
        Row::Cycle(t!("Масштаб", "Scale", ja: "拡大縮小", pt: "Escala", zh: "缩放").into(), scale_text, Op::Scale),
        Row::Cycle(t!("Ориентация", "Orientation", ja: "向き", pt: "Orientação", zh: "方向").into(), orient_text, Op::Orient),
        Row::Switch(t!("HDR", "HDR", ja: "HDR", pt: "HDR", zh: "HDR").into(), hdr_on, Op::Hdr),
        head(t!("Цвет", "Colour", ja: "色", pt: "Cor", zh: "颜色")),
        Row::Cycle(t!("Ночной свет", "Night light", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式").into(), ext::night_text, Op::Night),
    ]);
    rows
}

fn sound_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let mut rows = vec![
        head(t!("Вывод", "Output", ja: "出力", pt: "Saída", zh: "输出")),
        Row::Cycle(t!("Устройство вывода", "Output device", ja: "出力デバイス", pt: "Dispositivo de saída", zh: "输出设备").into(), out_dev_text, Op::OutDev),
        Row::Slider(t!("Громкость", "Volume", ja: "音量", pt: "Volume", zh: "音量").into(), audio::Src::Out),
        Row::Switch(t!("Без звука", "Mute", ja: "ミュート", pt: "Silenciar", zh: "静音").into(), sound_muted, Op::Mute),
        head(t!("Ввод", "Input", ja: "入力", pt: "Entrada", zh: "输入")),
        Row::Cycle(t!("Устройство ввода", "Input device", ja: "入力デバイス", pt: "Dispositivo de entrada", zh: "输入设备").into(), in_dev_text, Op::InDev),
        Row::Slider(t!("Микрофон", "Microphone", ja: "マイク", pt: "Microfone", zh: "麦克风").into(), audio::Src::Mic),
        Row::Switch(t!("Микрофон выключен", "Microphone muted", ja: "マイクをミュート中", pt: "Microfone silenciado", zh: "麦克风已静音").into(), mic_muted, Op::MicMute),
        head(t!("Громкость приложений", "Volume per app", ja: "アプリごとの音量", pt: "Volume por app", zh: "应用音量")),
    ];
    let apps = audio::apps();
    if apps.is_empty() {
        rows.push(Row::Info(t!("Приложения со звуком", "Apps with sound", ja: "音を出しているアプリ", pt: "Apps com som", zh: "正在发声的应用").into(), t!("сейчас нет", "none right now", ja: "現在なし", pt: "nenhum no momento", zh: "当前没有").into()));
    }
    rows.extend(apps.into_iter().map(|(pid, name)| Row::Slider(name, audio::Src::App(pid))));
    rows
}

fn power_rows() -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let bin = ext::bin_bytes();
    [
        vec![
            head(t!("Питание", "Power", ja: "電源", pt: "Energia", zh: "电源")),
            Row::Cycle(t!("Батарея", "Battery", ja: "バッテリー", pt: "Bateria", zh: "电池").into(), power::battery_text, Op::Nop),
            Row::Cycle(t!("Схема питания", "Power plan", ja: "電源プラン", pt: "Plano de energia", zh: "电源计划").into(), power::plan_text, Op::Plan),
            Row::Cycle(t!("Отключать экран через", "Turn screen off after", ja: "ディスプレイの電源を切るまでの時間", pt: "Desligar a tela após", zh: "在此时间后关闭屏幕").into(), screen_text, Op::Screen),
            Row::Cycle(t!("Переходить в сон через", "Sleep after", ja: "スリープするまでの時間", pt: "Suspender após", zh: "在此时间后进入睡眠").into(), sleep_text, Op::Sleep),
            head(t!("Хранилище", "Storage", ja: "ストレージ", pt: "Armazenamento", zh: "存储")),
            toggle_row(t!("Контроль памяти (автоочистка)", "Storage Sense (auto cleanup)", ja: "ストレージ センサー (自動クリーンアップ)", pt: "Sensor de Armazenamento (limpeza automática)", zh: "存储感知（自动清理）"), STORAGE_SENSE, "01", 1, 0),
        ],
        power::drives().into_iter().map(|(l, free, total)| Row::Info(tf!("Диск {}:", "Drive {}:", ja: "ドライブ {}:", pt: "Unidade {}:", zh: "驱动器 {}:", l), tf!("{} свободно из {}", "{} free of {}", ja: "{} 空き / {}", pt: "{} livres de {}", zh: "{} 可用，共 {}", power::size(free), power::size(total)))).collect(),
        vec![
            head(t!("Очистка диска", "Disk cleanup", ja: "ディスク クリーンアップ", pt: "Limpeza de disco", zh: "磁盘清理")),
            Row::Item(t!("Временные файлы (старше суток)", "Temporary files (older than a day)", ja: "一時ファイル (1 日以上前)", pt: "Arquivos temporários (com mais de um dia)", zh: "临时文件（超过一天）").into(), ext::temp_text(), Cmd::CleanTemp),
            Row::Item(t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站").into(), if bin == 0 { t!("пуста", "empty", ja: "空", pt: "vazia", zh: "空").into() } else { power::size(bin) }, Cmd::EmptyBin),
        ],
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn bt_rows() -> Vec<Row> {
    let s = bt::state();
    let head = |x: &str| Row::Header(x.into());
    let label = if s.bt.is_some() { "Bluetooth".into() } else { t!("Bluetooth: адаптера нет", "Bluetooth: no adapter", ja: "Bluetooth: アダプターなし", pt: "Bluetooth: sem adaptador", zh: "蓝牙：没有适配器").into() };
    let mut rows = vec![head("Bluetooth"), Row::Switch(label, bt_on, Op::Bt), Row::Switch(t!("Режим «в самолёте»", "Airplane mode", ja: "機内モード", pt: "Modo avião", zh: "飞行模式").into(), air_on, Op::Air)];
    if s.bt == Some(true) {
        rows.push(head(t!("Сопряжённые устройства", "Paired devices", ja: "ペアリング済みデバイス", pt: "Dispositivos pareados", zh: "已配对设备")));
        if s.paired.is_empty() {
            rows.push(Row::Info(t!("Устройства", "Devices", ja: "デバイス", pt: "Dispositivos", zh: "设备").into(), t!("нет", "none", ja: "なし", pt: "nenhum", zh: "无").into()));
        }
        for d in &s.paired {
            let st = if d.connected { t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接") } else { t!("Сопряжено", "Paired", ja: "ペアリング済み", pt: "Pareado", zh: "已配对") };
            rows.push(Row::Item(d.name.clone(), st.into(), Cmd::BtUnpair(d.id.clone())));
        }
        rows.push(head(t!("Устройства поблизости", "Nearby devices", ja: "近くのデバイス", pt: "Dispositivos próximos", zh: "附近的设备")));
        rows.push(Row::Item(t!("Найти устройства", "Find devices", ja: "デバイスを検索", pt: "Procurar dispositivos", zh: "查找设备").into(), if s.scanning { t!("поиск…", "searching…", ja: "検索中…", pt: "procurando…", zh: "正在搜索…").into() } else { String::new() }, Cmd::BtScan));
        for d in s.nearby.iter().filter(|d| !s.paired.iter().any(|p| p.id == d.id)) {
            rows.push(Row::Item(d.name.clone(), t!("Сопрячь", "Pair", ja: "ペアリング", pt: "Parear", zh: "配对").into(), Cmd::BtPair(d.id.clone())));
        }
    }
    rows
}

fn apps_rows(list: &[ext::App]) -> Vec<Row> {
    let mut rows = vec![Row::Header(tf!("Установленные программы: {}", "Installed programs: {}", ja: "インストール済みのプログラム: {}", pt: "Programas instalados: {}", zh: "已安装程序：{}", list.len()))];
    rows.extend(list.iter().take(400).map(|a| Row::Item(a.name.clone(), a.version.clone(), Cmd::Uninstall(a.uninstall.clone()))));
    rows
}

fn wu_rows() -> Vec<Row> {
    let s = wu::state();
    let status = match (&s.busy, &s.found) {
        (Some(b), _) => b.clone(),
        (_, None) => t!("Ещё не проверялось", "Not checked yet", ja: "まだ確認していません", pt: "Ainda não verificado", zh: "尚未检查").into(),
        (_, Some(f)) if f.is_empty() => t!("Всё установлено", "Up to date", ja: "最新の状態です", pt: "Atualizado", zh: "已是最新").into(),
        (_, Some(f)) => tf!("Доступно обновлений: {}", "Updates available: {}", ja: "利用可能な更新プログラム: {}", pt: "Atualizações disponíveis: {}", zh: "可用更新：{}", f.len()),
    };
    let mut rows = vec![Row::Header(t!("Центр обновления Windows", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新").into()), Row::Info(t!("Состояние", "Status", ja: "状態", pt: "Status", zh: "状态").into(), status)];
    if !s.note.is_empty() {
        rows.push(Row::Info(t!("Результат", "Result", ja: "結果", pt: "Resultado", zh: "结果").into(), s.note.clone()));
    }
    for title in s.found.iter().flatten().take(30) {
        rows.push(Row::Info(t!("Обновление", "Update", ja: "更新", pt: "Atualizar", zh: "更新").into(), title.clone()));
    }
    if s.busy.is_none() {
        rows.push(Row::Item(t!("Проверить наличие обновлений", "Check for updates", ja: "更新プログラムのチェック", pt: "Verificar atualizações", zh: "检查更新").into(), String::new(), Cmd::Check));
        if s.found.as_ref().is_some_and(|f| !f.is_empty()) {
            rows.push(Row::Item(t!("Скачать и установить", "Download and install", ja: "ダウンロードしてインストール", pt: "Baixar e instalar", zh: "下载并安装").into(), t!("нужны права администратора", "needs administrator rights", ja: "管理者権限が必要です", pt: "requer direitos de administrador", zh: "需要管理员权限").into(), Cmd::Install));
        }
    }
    rows
}

/// The rows of the pages that change by themselves; the ones that never change are built once in `pages`.
fn build_rows(page: usize) -> Vec<Row> {
    match page {
        0 => display_rows(),
        1 => sound_rows(),
        2 => power_rows(),
        NET_PAGE => network_rows(),
        BT_PAGE => bt_rows(),
        APPS_PAGE => apps_rows(&apps()),
        WU_PAGE => wu_rows(),
        _ => vec![],
    }
}

/// True for the pages `build_rows` fills: these are read on a thread of their own every time they are shown.
fn live_page(page: usize) -> bool {
    matches!(page, 0 | 1 | 2 | NET_PAGE | BT_PAGE | APPS_PAGE | WU_PAGE)
}

/// The installed programs, kept so that showing the page again does not scan the registry again; `None` asks for a
/// new scan the next time the page is opened.
static APPS: Mutex<Option<Vec<ext::App>>> = Mutex::new(None);

/// The programs of the installed-programs page (reading them takes a while, so they are cached).
fn apps() -> Vec<ext::App> {
    if let Ok(Some(list)) = APPS.lock().map(|c| c.clone()) {
        return list;
    }
    let list = ext::programs();
    if let Ok(mut c) = APPS.lock() {
        *c = Some(list.clone());
    }
    list
}

/// The pages being read right now, one bit each: a page asked for twice while it is being read is not read again.
static READING: AtomicU32 = AtomicU32::new(0);

/// Reads the rows of `page` on a thread and posts them back as `WM_ROWS`. This used to run inside the window procedure,
/// which is what made the window go "not responding" when a page was opened or refreshed: the network stack, the audio
/// endpoints, the temp-file scan and the installed-programs scan can all take seconds.
unsafe fn request_rows(hwnd: HWND, page: usize) {
    let bit = 1u32 << page;
    if READING.fetch_or(bit, Ordering::SeqCst) & bit != 0 {
        return;
    }
    let h = hwnd as isize;
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let rows = build_rows(page);
        READING.fetch_and(!bit, Ordering::SeqCst);
        let b = Box::into_raw(Box::new((page, rows)));
        if unsafe { PostMessageW(h as HWND, WM_ROWS, 0, b as isize) } == 0 {
            drop(unsafe { Box::from_raw(b) });
        }
    });
}

fn pages() -> Vec<Page> {
    let reg = |n| sys::string(HKEY_LOCAL_MACHINE, NT, n).unwrap_or_default();
    let build: u32 = reg("CurrentBuild").parse().unwrap_or(0);
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    let ram = if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 { gb(mem.ullTotalPhys) } else { "?".into() };
    let head = |s: &str| Row::Header(s.into());
    // only the pages that are pure registry reads are filled here: everything else is read when it is opened (or when
    // the timer asks for it), so opening the window does not wait for the network stack, the audio endpoints, the
    // recycle bin and the rest of them all at once
    vec![
        Page { title: t!("Экран", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器").into(), rows: vec![] },
        Page { title: t!("Звук", "Sound", ja: "サウンド", pt: "Som", zh: "声音").into(), rows: vec![] },
        Page { title: t!("Питание и диски", "Power & storage", ja: "電源とストレージ", pt: "Energia e armazenamento", zh: "电源和存储").into(), rows: vec![] },
        Page { title: t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络").into(), rows: vec![] },
        Page { title: "Bluetooth".into(), rows: vec![] },
        Page { title: t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用").into(), rows: vec![] }, // read when the page opens
        Page { title: t!("Центр обновления", "Windows Update", ja: "Windows Update", pt: "Windows Update", zh: "Windows 更新").into(), rows: vec![] },
        Page {
            title: t!("Персонализация", "Personalization", ja: "個人用設定", pt: "Personalização", zh: "个性化").into(),
            rows: vec![
                Row::Cycle(t!("Язык интерфейса", "Interface language", ja: "表示言語", pt: "Idioma da interface", zh: "界面语言").into(), lang_text, Op::UiLang),
                head(t!("Фон рабочего стола", "Desktop background", ja: "デスクトップの背景", pt: "Plano de fundo", zh: "桌面背景")),
                Row::Item(t!("Выбрать картинку…", "Choose a picture…", ja: "画像を選択…", pt: "Escolher imagem…", zh: "选择图片…").into(), sys::wallpaper_name(), Cmd::Wallpaper),
                head(t!("Оформление", "Appearance", ja: "外観", pt: "Aparência", zh: "外观")),
                // one switch for the whole machine: Windows' app mode, its system mode and the RustShell skin all take
                // the same side, so there is no split to explain and no second switch to keep in step by hand
                toggle_row(t!("Тёмная тема", "Dark theme", ja: "ダーク テーマ", pt: "Tema escuro", zh: "深色主题"), PERSONALIZE, "AppsUseLightTheme", 0, 1),
                toggle_row(t!("Эффекты прозрачности", "Transparency effects", ja: "透明効果", pt: "Efeitos de transparência", zh: "透明效果"), PERSONALIZE, "EnableTransparency", 1, 1),
                toggle_row(t!("Акцентный цвет на заголовках окон", "Accent color on title bars", ja: "タイトル バーにアクセント カラーを表示", pt: "Cor de destaque nas barras de título", zh: "标题栏上的强调色"), r"Software\Microsoft\Windows\DWM", "ColorPrevalence", 1, 0),
                head(t!("Увеличение значков", "Icon magnification", ja: "アイコンの拡大", pt: "Ampliação dos ícones", zh: "图标放大")),
                Row::Switch(
                    t!("Значки на панели (Dock) увеличиваются под курсором", "Dock icons grow under the pointer", ja: "ポインター上の Dock のアイコンを拡大", pt: "Os ícones do Dock crescem sob o ponteiro", zh: "Dock 上的图标在鼠标移到时放大").into(),
                    || Some(rustshell_common::style::dock_magnify()),
                    Op::DockMag,
                ),
                Row::Switch(
                    t!("Значки рабочего стола увеличиваются под курсором", "Desktop icons grow under the pointer", ja: "ポインター上のデスクトップのアイコンを拡大", pt: "Os ícones da área de trabalho crescem sob o ponteiro", zh: "桌面图标在鼠标移到时放大").into(),
                    || Some(rustshell_common::style::desk_magnify()),
                    Op::DeskMag,
                ),
                Row::Switch(
                    t!("Тень под значками Dock и рабочего стола", "Shadow under the Dock and desktop icons", ja: "Dock とデスクトップのアイコンの影", pt: "Sombra sob os ícones do Dock e da área de trabalho", zh: "Dock 与桌面图标阴影").into(),
                    || Some(rustshell_common::style::dock_icon_shadow()),
                    Op::DockShadow,
                ),
                Row::Cycle(t!("Густота тени значков рабочего стола", "Desktop icon shadow density", ja: "デスクトップ アイコンの影の濃さ", pt: "Densidade da sombra dos ícones", zh: "桌面图标阴影浓度").into(), shadow_text, Op::ShadowStr),
                Row::Cycle(t!("Подсветка выбранного значка", "Selected icon background", ja: "選択したアイコンの背景", pt: "Fundo do ícone selecionado", zh: "选中图标的底色").into(), plate_text, Op::DeskPlate),
                head(t!("Шрифт подписей на рабочем столе", "Desktop name font", ja: "デスクトップの名前のフォント", pt: "Fonte dos nomes da área de trabalho", zh: "桌面图标的字体")),
                Row::Cycle(t!("Гарнитура", "Family", ja: "書体", pt: "Família", zh: "字体").into(), face_text, Op::DeskFace),
                Row::Cycle(t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "字号").into(), desk_pt_text, Op::DeskPt),
                head(t!("Сглаживание шрифтов Windows (ClearType)", "Windows font smoothing (ClearType)", ja: "Windows のフォント スムージング (ClearType)", pt: "Suavização de fontes do Windows (ClearType)", zh: "Windows 字体平滑（ClearType）")),
                Row::Switch(
                    t!("Сглаживать края текста", "Smooth the edges of text", ja: "テキストの端をスムージング", pt: "Suavizar as bordas do texto", zh: "平滑屏幕字体边缘").into(),
                    || Some(smooth_on()),
                    Op::Smooth,
                ),
                Row::Cycle(t!("Способ", "Method", ja: "方法", pt: "Método", zh: "平滑方式").into(), smooth_type_text, Op::SmoothType),
                Row::Item(t!("Настроить ClearType…", "Tune ClearType…", ja: "ClearType を調整…", pt: "Ajustar ClearType…", zh: "调整 ClearType 文本…").into(), String::new(), Cmd::CTune),
            ],
        },
        // what Windows' 任务栏和导航 opens in Settings, as a page of our own: every switch the bar's gear menu used to hold,
        // since that gear is gone (its files are the ones in the shared style store, read by the bar once a second)
        Page {
            title: t!("Панель задач", "Taskbar", ja: "タスク バー", pt: "Barra de tarefas", zh: "任务栏").into(),
            rows: vec![
                Row::Header(t!("Панель RustShell", "The RustShell bar", ja: "RustShell バー", pt: "A barra RustShell", zh: "RustShell 任务栏").into()),
                Row::Switch(
                    t!("Скрывать, пока не нужна", "Hide it until needed", ja: "必要なときまで隠す", pt: "Ocultar quando não for precisa", zh: "不用时自动隐藏").into(),
                    || Some(rustshell_common::style::autohide()),
                    Op::Autohide,
                ),
                Row::Switch(
                    t!(
                        "Развёрнутое окно на весь экран",
                        "A maximized window takes the whole screen",
                        ja: "最大化したウィンドウを全画面に",
                        pt: "Uma janela maximizada ocupa a tela toda",
                        zh: "应用最大化时顶栏让位（窗口占满全屏）"
                    )
                    .into(),
                    || Some(rustshell_common::style::max_hide()),
                    Op::MaxHide,
                ),
                Row::Cycle(t!("Размер панели", "Bar size", ja: "バーのサイズ", pt: "Tamanho da barra", zh: "任务栏大小").into(), bar_size_text, Op::BarSize),
                Row::Cycle(t!("Размер значков", "Icon size", ja: "アイコンのサイズ", pt: "Tamanho dos ícones", zh: "图标大小").into(), icon_size_text, Op::IconSize),
                Row::Cycle(t!("Где панель", "Where the bar is", ja: "バーの位置", pt: "Onde fica a barra", zh: "任务栏位置").into(), bar_side_text, Op::BarSide),
                Row::Cycle(t!("Кнопки программ", "App buttons", ja: "アプリのボタン", pt: "Botões dos aplicativos", zh: "应用按钮").into(), align_text, Op::Align),
                Row::Cycle(t!("Кнопка Пуск", "Start button", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮").into(), start_pos_text, Op::StartPos),
                Row::Switch(
                    t!("Панель на каждом мониторе", "A bar on every monitor", ja: "すべてのモニターにバー", pt: "Uma barra em cada monitor", zh: "每个显示器都有任务栏").into(),
                    || Some(rustshell_common::style::bar_per_monitor()),
                    Op::PerMon,
                ),
                Row::Switch(
                    t!("Alt+Tab показывает окна только своего монитора", "Alt+Tab shows only this monitor's windows", ja: "Alt+Tab はそのモニターのウィンドウだけを表示", pt: "Alt+Tab mostra só as janelas do próprio monitor", zh: "Alt+Tab 只显示本显示器上的窗口").into(),
                    || Some(rustshell_common::style::alttab_per_monitor()),
                    Op::AltTabMon,
                ),
                Row::Switch(
                    t!("Кнопки перезагрузки и выключения", "Restart and shut down buttons", ja: "再起動とシャットダウンのボタン", pt: "Botões de reiniciar e desligar", zh: "重启和关机按钮").into(),
                    || Some(rustshell_common::style::power_buttons()),
                    Op::Power,
                ),
                Row::Header(t!("Внешний вид", "Look", ja: "外観", pt: "Aparência", zh: "外观").into()),
                Row::Cycle(t!("Тема", "Theme", ja: "テーマ", pt: "Tema", zh: "主题").into(), theme_text, Op::Theme),
                Row::Cycle(t!("Прозрачность панели", "Bar opacity", ja: "バーの不透明度", pt: "Opacidade da barra", zh: "任务栏不透明度").into(), opacity_text, Op::Opacity),
                Row::Switch(
                    t!("Матовое стекло за панелью", "Frosted glass behind the bar", ja: "バーの後ろをぼかす", pt: "Vidro fosco atrás da barra", zh: "任务栏毛玻璃（模糊背景）").into(),
                    || Some(rustshell_common::style::glass()),
                    Op::Glass,
                ),
                Row::Switch(
                    t!("Радужная подложка", "Rainbow underlay", ja: "虹の下地", pt: "Fundo arco-íris", zh: "炫彩打底（彩虹渐变）").into(),
                    || Some(rustshell_common::style::aurora() > 0),
                    Op::Aurora,
                ),
                Row::Switch(
                    t!("Тень под рамками на рабочем столе", "Shade under the desktop boxes", ja: "デスクトップ枠の影", pt: "Sombra sob as caixas da área de trabalho", zh: "分类框阴影").into(),
                    || Some(rustshell_common::style::fence_shadow()),
                    Op::FenceShadow,
                ),
                Row::Cycle(
                    t!("Глубина тени под панелью и рамками", "Shadow depth under the bar and boxes", ja: "バーと枠の影の深さ", pt: "Profundidade da sombra", zh: "阴影深度（任务栏与分类框）").into(),
                    shade_text,
                    Op::Shade,
                ),
                Row::Cycle(t!("Размер шрифта меню", "Menu font size", ja: "メニューの文字サイズ", pt: "Tamanho da fonte do menu", zh: "菜单字号").into(), menu_pt_text, Op::MenuPt),
                Row::Header(t!("Цвета (справа: сейчас)", "Colors (right: what is shown)", ja: "色 (右: 現在)", pt: "Cores (direita: o que aparece)", zh: "颜色（右侧为当前值）").into()),
                Row::Item(t!("Фон", "Background", ja: "背景", pt: "Fundo", zh: "背景").into(), color_text(0), Cmd::Color(0)),
                Row::Item(t!("Линии и рамки", "Lines and borders", ja: "線と枠", pt: "Linhas e bordas", zh: "线条与边框").into(), color_text(1), Cmd::Color(1)),
                Row::Item(t!("Наведение", "Hover", ja: "ホバー", pt: "Passar o mouse", zh: "悬停").into(), color_text(2), Cmd::Color(2)),
                Row::Item(t!("Нажатие и выбранное", "Pressed and selected", ja: "押下中と選択中", pt: "Pressionado e selecionado", zh: "按下和选中").into(), color_text(3), Cmd::Color(3)),
                Row::Item(t!("Акцент", "Accent", ja: "アクセント", pt: "Destaque", zh: "强调色").into(), color_text(4), Cmd::Color(4)),
                Row::Item(t!("Текст", "Text", ja: "テキスト", pt: "Texto", zh: "文本").into(), color_text(5), Cmd::Color(5)),
                Row::Item(t!("Второстепенный текст", "Secondary text", ja: "補助テキスト", pt: "Texto secundário", zh: "次要文本").into(), color_text(6), Cmd::Color(6)),
                Row::Item(t!("Значки и символы", "Icons and glyphs", ja: "アイコンと記号", pt: "Ícones e símbolos", zh: "图标与符号").into(), color_text(7), Cmd::Color(7)),
                Row::Item(t!("Вернуть цвета темы", "Back to the theme's colors", ja: "テーマの色に戻す", pt: "Voltar às cores do tema", zh: "恢复主题颜色").into(), String::new(), Cmd::ResetColors),
                Row::Header(t!("Сохранённые виды", "Saved looks", ja: "保存した外観", pt: "Aparências salvas", zh: "已保存的外观").into()),
                Row::Cycle(t!("Мои виды", "My looks", ja: "マイ外観", pt: "Minhas aparências", zh: "我的外观").into(), look_text, Op::Look),
                Row::Item(t!("Запомнить то, что сейчас на экране", "Save what is on screen now", ja: "今の外観を保存", pt: "Salvar o que está na tela agora", zh: "保存当前外观").into(), String::new(), Cmd::SaveLook),
                Row::Item(t!("Скопировать код этого вида", "Copy this look's code", ja: "この外観のコードをコピー", pt: "Copiar o código desta aparência", zh: "复制当前外观的分享码").into(), String::new(), Cmd::CopyLook),
                Row::Item(t!("Вставить код вида…", "Paste a look's code…", ja: "外観のコードを貼り付け…", pt: "Colar o código de uma aparência…", zh: "从分享码导入外观…").into(), String::new(), Cmd::PasteLook),
                Row::Item(t!("Удалить сохранённые виды", "Delete the saved looks", ja: "保存した外観を削除", pt: "Excluir as aparências salvas", zh: "删除已保存的外观").into(), String::new(), Cmd::DelLook),
                Row::Header(t!("Окна", "Windows", ja: "ウィンドウ", pt: "Janelas", zh: "窗口").into()),
                Row::Switch(
                    t!("Прилипают к краям экрана и друг к другу", "Snap to screen edges and to each other", ja: "画面の端やほかのウィンドウに吸着", pt: "Grudam nas bordas da tela e umas nas outras", zh: "吸附到屏幕边缘和其他窗口").into(),
                    || Some(rustshell_common::style::stick()),
                    Op::Stick,
                ),
                Row::Info(t!("Разложить открытые окна плиткой", "Tile the open windows", ja: "開いているウィンドウを並べて表示", pt: "Organizar as janelas abertas lado a lado", zh: "平铺打开的窗口").into(), "Ctrl+Alt+T".into()),
                Row::Header(t!("Ещё", "Also", ja: "その他", pt: "Também", zh: "另外").into()),
                Row::Item(t!("Сбросить всё по умолчанию", "Reset everything to defaults", ja: "すべて初期設定に戻す", pt: "Restaurar tudo ao padrão", zh: "将所有设置恢复默认").into(), t!("тема, цвета, панель", "theme, colours, bar", ja: "テーマ、色、バー", pt: "tema, cores, barra", zh: "主题、颜色、任务栏").into(), Cmd::ResetAll),
            ],
        },
        // last, the way Windows keeps it: what this shell is, where it comes from, and the machine it runs on
        Page {
            title: t!("О системе", "About", ja: "バージョン情報", pt: "Sobre", zh: "关于").into(),
            rows: vec![
                head("RustShell"),
                Row::Info(t!("Версия", "Version", ja: "バージョン", pt: "Versão", zh: "版本").into(), shell_version()),
                // the release channel: what the last look found on GitHub, a look on demand, the install itself, and how
                // often the bar looks on its own (the file both programs read)
                Row::Cycle(t!("Последняя версия", "Latest version", ja: "最新バージョン", pt: "Versão mais recente", zh: "最新版本").into(), latest_text, Op::Nop),
                Row::Item(t!("Проверить обновления", "Check for updates", ja: "更新を確認", pt: "Verificar atualizações", zh: "检查更新").into(), String::new(), Cmd::CheckShell),
                Row::Now(t!("Обновить сейчас", "Update now", ja: "今すぐ更新", pt: "Atualizar agora", zh: "立即更新").into(), upd_text, Cmd::UpdateShell),
                // after an install the files are new and the running programs are not: this is the way to apply them
                // without signing out (the bar offers the same thing when it notices the new version)
                Row::Item(t!("Перезапустить RustShell", "Restart RustShell", ja: "RustShell を再起動", pt: "Reiniciar o RustShell", zh: "重启 RustShell").into(), String::new(), Cmd::RestartShell),
                Row::Cycle(t!("Проверять автоматически", "Check automatically", ja: "自動的に確認", pt: "Verificar automaticamente", zh: "自动检查").into(), every_text, Op::Every),
                // GitHub answers slowly or not at all from mainland China: the same release is on GitCode and behind two
                // proxies, so which one the shell talks to is the user's choice (and a mirror of their own is allowed)
                Row::Cycle(t!("Источник обновлений", "Update source", ja: "更新元", pt: "Origem das atualizações", zh: "更新源").into(), update_source_text, Op::Source),
                Row::Cycle(t!("Свой адрес источника", "Source address of my own", ja: "自分の更新元アドレス", pt: "Endereço próprio da origem", zh: "自定义更新源地址").into(), src_url_text, Op::SrcUrl),
                Row::Info(t!("Разработчик", "Developer", ja: "開発者", pt: "Desenvolvedor", zh: "开发者").into(), "lijinjie2022".into()),
                Row::Item(t!("Репозиторий на GitHub", "GitHub repository", ja: "GitHub リポジトリ", pt: "Repositório no GitHub", zh: "GitHub 仓库").into(), "github.com/lijinjie2022/rustshell".into(), Cmd::Link("https://github.com/lijinjie2022/rustshell")),
                Row::Item(t!("Вопросы и предложения", "Issues and requests", ja: "問題と要望", pt: "Problemas e pedidos", zh: "问题与建议").into(), "…/rustshell/issues".into(), Cmd::Link("https://github.com/lijinjie2022/rustshell/issues")),
                Row::Info(t!("Основа", "Based on", ja: "ベース", pt: "Baseado em", zh: "基于上游").into(), "Lemxy/WinRust".into()),
                Row::Info(t!("Лицензия", "License", ja: "ライセンス", pt: "Licença", zh: "许可证").into(), "MIT OR Apache-2.0".into()),
                head(t!("Моды", "Mods", ja: "MOD", pt: "Mods", zh: "模组")),
                Row::Switch(
                    t!("Загружать моды и с правами администратора", "Load mods even when elevated", ja: "管理者権限でも MOD を読み込む", pt: "Carregar mods mesmo elevado", zh: "管理员权限下也加载模组").into(),
                    || Some(rustshell_common::style::mods_allow_elevated()),
                    Op::ModsElev,
                ),
                head(t!("Устройство", "Device", ja: "デバイス", pt: "Dispositivo", zh: "设备")),
                Row::Info(t!("Имя компьютера", "Computer name", ja: "コンピューター名", pt: "Nome do computador", zh: "计算机名").into(), std::env::var("COMPUTERNAME").unwrap_or_default()),
                Row::Info(t!("Оперативная память", "Memory", ja: "メモリ", pt: "Memória", zh: "内存").into(), ram),
                head("Windows"),
                Row::Info(t!("Выпуск", "Edition", ja: "エディション", pt: "Edição", zh: "发行版").into(), os_name(&reg("ProductName"), build)),
                Row::Info(t!("Версия", "Version", ja: "バージョン", pt: "Versão", zh: "版本").into(), reg("DisplayVersion")),
                Row::Info(t!("Сборка", "Build", ja: "ビルド", pt: "Compilação", zh: "内部版本").into(), reg("CurrentBuild")),
            ],
        },
    ]
}

/// `a` -> `b` by `t` (0..1), per channel.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| ((a >> s & 255) as f32 * (1.0 - t) + (b >> s & 255) as f32 * t) as u32;
    ch(0) | ch(8) << 8 | ch(16) << 16
}

/// The colours of the shared RustShell style (the topbar gear menu picks it), derived once per paint: quiet surfaces a few
/// percent lighter than the background, hairline separators, one accent.
struct Theme {
    bg: u32,
    side: u32,
    card: u32,
    sep: u32,
    hover: u32,
    sel: u32,
    accent: u32,
    fg: u32,
    dim: u32,
    off: u32,
    square: bool,
}

fn theme() -> Theme {
    let p = rustshell_common::style::pal();
    let up = |t: f32| mix(p.bg, p.text, t);
    let card = rustshell_common::style::card();
    Theme { bg: p.bg, side: up(0.03), card, sep: up(0.1), hover: mix(card, p.text, 0.045), sel: up(0.1), accent: p.accent, fg: p.text, dim: p.dim, off: up(0.2), square: rustshell_common::style::style().square() }
}

use rustshell_common::style::rgb;

/// Icon and tile colour of each page, in the order of `pages()` (the coloured squares of macOS' System Settings).
const ICONS: [(&str, u32); 10] = [
    ("\u{E7F4}", rgb(10, 132, 255)),
    ("\u{E767}", rgb(255, 55, 95)),
    ("\u{E7E8}", rgb(48, 209, 88)),
    ("\u{E774}", rgb(50, 173, 230)),
    ("\u{E702}", rgb(0, 122, 255)),
    ("\u{E71D}", rgb(255, 159, 10)),
    ("\u{E895}", rgb(52, 199, 89)),
    ("\u{E771}", rgb(191, 90, 242)),
    ("\u{E7C4}", rgb(0, 165, 190)),
    ("\u{E946}", rgb(142, 142, 147)),
];

/// Fills `r`; `d` is the corner diameter (0 = square corners). Rounded shapes go through GDI+ for smooth edges;
/// a GDI+ graphics per call keeps the order with the GDI text in between and follows the DC's clip.
unsafe fn shape(dc: HDC, r: RECT, color: u32, d: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        if d <= 0 {
            let b = CreateSolidBrush(color);
            FillRect(dc, &r, b);
            DeleteObject(b as _);
            return;
        }
        let mut g = null_mut();
        if GdipCreateFromHDC(dc, &mut g) != Ok {
            return;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let d = (d as f32).min(w).min(h);
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut br = null_mut();
        GdipCreateSolidFill(0xFF00_0000 | (color & 255) << 16 | (color >> 8 & 255) << 8 | (color >> 16 & 255), &mut br);
        GdipFillPath(g, br as *mut GpBrush, path);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeletePath(path);
        GdipDeleteGraphics(g);
    }
}

unsafe fn text(dc: HDC, font: isize, s: &str, mut r: RECT, color: u32, flags: u32) {
    unsafe {
        SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, color);
        DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
}

/// Width of one line of `s` in `font` (device px).
unsafe fn text_width(dc: HDC, font: isize, s: &str) -> i32 {
    unsafe {
        SelectObject(dc, font as _);
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        r.right
    }
}

const SIDE: i32 = 248;
const ROW_H: i32 = 52;
const ROWS_TOP: i32 = 84;
const NAV_TOP: i32 = 14;
const NAV_H: i32 = 40;
const COL_MAX: i32 = 760;

/// Left and right edge of the content column (device px): at most `COL_MAX` wide, centred in the space beside the sidebar.
fn col(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let avail = cw - p(SIDE);
    let w = (avail - p(64)).min(p(COL_MAX)).max(p(200));
    let l = p(SIDE) + ((avail - w) / 2).max(p(16));
    (l, l + w)
}

/// Left and right end of the volume slider's bar for a client width `cw`.
fn track(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let (_, r) = col(cw, dpi);
    (r - p(18 + 220), r - p(18))
}

/// The volume (0..=1) a click or drag at `x` means.
fn slider_value(x: i32, l: i32, r: i32) -> f32 {
    (((x - l) as f32 / (r - l).max(1) as f32).clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// Desktop pixels <-> device pixels of the arrangement picture.
struct Map {
    s: f32,
    cx: f32,
    cy: f32,
    ox: f32,
    oy: f32,
}

impl Map {
    fn dev(&self, x: i32, y: i32) -> (i32, i32) {
        ((self.ox + (x as f32 - self.cx) * self.s) as i32, (self.oy + (y as f32 - self.cy) * self.s) as i32)
    }
    fn desk(&self, x: i32, y: i32) -> (i32, i32) {
        (((x as f32 - self.ox) / self.s + self.cx) as i32, ((y as f32 - self.oy) / self.s + self.cy) as i32)
    }
}

/// Fits the displays into `bx`, with room around them to drag a display to the other side.
fn arr_map(mons: &[display::Mon], bx: RECT) -> Map {
    let l = mons.iter().map(|m| m.x).min().unwrap_or(0);
    let t = mons.iter().map(|m| m.y).min().unwrap_or(0);
    let r = mons.iter().map(|m| m.x + m.w).max().unwrap_or(1);
    let b = mons.iter().map(|m| m.y + m.h).max().unwrap_or(1);
    let (w, h) = (((r - l) as f32 * 1.8).max(1.0), ((b - t) as f32 * 1.8).max(1.0));
    let s = ((bx.right - bx.left) as f32 / w).min((bx.bottom - bx.top) as f32 / h).max(0.0001);
    Map { s, cx: (l + r) as f32 / 2.0, cy: (t + b) as f32 / 2.0, ox: (bx.left + bx.right) as f32 / 2.0, oy: (bx.top + bx.bottom) as f32 / 2.0 }
}

/// The picture's rectangle on screen (device px), from the page's first arrangement slot.
fn arr_box(a: &App, cw: i32) -> Option<RECT> {
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let i = a.pages.get(a.page)?.rows.iter().position(|r| matches!(r, Row::Arrange(0)))?;
    let (cl, cr) = col(cw, a.dpi);
    let top = p(ROWS_TOP + ROW_H * i as i32 - a.scroll);
    Some(RECT { left: cl + p(16), top: top + p(10), right: cr - p(16), bottom: top + p(ROW_H * 4) - p(10) })
}

/// The most the rows of `rows` rows can be scrolled in a client area `ch` px high (logical px).
fn max_scroll(rows: usize, ch: i32) -> i32 {
    (ROWS_TOP + ROW_H * rows as i32 + 24 - ch).max(0)
}

/// The rows' scrollbar as (track, thumb) in device px, or None when the page fits and there is nothing to scroll: a thin
/// pill in the gutter right of the content column, as wide as the column's own margin, so a long page visibly says so.
fn sbar_geom(a: &App, cw: i32, ch: i32) -> Option<(RECT, RECT)> {
    let rows = a.pages.get(a.page)?.rows.len();
    let p = |v: i32| v * a.dpi / 96;
    let chl = ch * 96 / a.dpi.max(1);
    let max = max_scroll(rows, chl);
    if max <= 0 || chl < ROWS_TOP + ROW_H {
        return None;
    }
    let (_, cr) = col(cw, a.dpi);
    let x = (cr + p(10)).min(cw - p(12));
    let (top, bot) = (p(ROWS_TOP - 4), ch - p(84)); // from under the title to above the floating bar
    if bot - top < p(60) {
        return None;
    }
    let view = (chl - ROWS_TOP - 24) as f32;
    let th = (((bot - top) as f32 * view / (view + max as f32)) as i32).clamp(p(44), bot - top);
    let y = top + ((bot - top - th) as f32 * a.scroll as f32 / max as f32) as i32;
    Some((RECT { left: x, top, right: x + p(8), bottom: bot }, RECT { left: x, top: y, right: x + p(8), bottom: y + th }))
}

/// Paints the title bar and border in the style's colours (Windows 11; older Windows ignores the calls and keeps its own).
unsafe fn frame(hwnd: HWND) {
    let t = theme();
    let set = |attr: u32, v: u32| unsafe { windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4) };
    set(20, rustshell_common::style::palette_dark() as u32); // dark caption buttons whenever the palette is a dark one
    set(35, t.side); // caption colour: one surface with the sidebar
    set(36, t.fg); // caption text
    set(34, t.sep); // border
    set(33, if t.square { 1 } else { 2 }); // corners: square / round
}

/// One caption button at 96 dpi, the width Windows gives them.
const NC_BTN: i32 = 46;

/// The caption is drawn here, not by Windows. On Windows 10 the title bar will not take a colour of its own —
/// `DwmSetWindowAttribute` answers success and changes nothing, for Notepad too — and with composition on the system does not
/// even ask the window to paint its non-client area (`WM_NCPAINT` is never sent), so a dark window would keep a white strip
/// above it. The caption is therefore part of the client: `WM_NCCALCSIZE` hands the whole window to the client and the top
/// `nc_size().0` pixels of it are the caption, drawn first and the body painted under it. The height is exactly what the
/// system caption and the resize frame above it used to take, so the body keeps the place it always had. Returns that height
/// and the width of one caption button.
///
/// The height is read from the metrics, so it must be the same on every call and on every window of the same DPI. Once the
/// client has been handed the whole window the frame has to be worked out again (`SetWindowPos(… SWP_FRAMECHANGED)`), which is
/// what makes the window manager drop the caption strip it had already laid out — otherwise the client keeps its old size.
unsafe fn nc_size(_hwnd: HWND) -> (i32, i32) {
    unsafe {
        let h = GetSystemMetrics(SM_CYCAPTION).max(1) + GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
        let dpi = APP.with_borrow(|a| a.dpi.max(96));
        (h.min(64), NC_BTN * dpi / 96)
    }
}

/// The caption button at a client point, if any: 0 minimise, 1 maximise/restore, 2 close.
fn nc_button(x: i32, y: i32, cw: i32, cap: i32, bw: i32) -> Option<u8> {
    if y < 0 || y >= cap || x < cw - bw * 3 {
        return None;
    }
    Some(((x - (cw - bw * 3)) / bw).clamp(0, 2) as u8)
}

/// Paints the caption into `dc`: the plate the sidebar shares, a hairline under it, the program's own icon and window name,
/// and three buttons — the middle one shows "restore" while the window is maximised, as Windows does.
unsafe fn nc_paint(dc: HDC, hwnd: HWND, cw: i32, cap: i32) {
    unsafe {
        refresh_fonts(); // the first paint can come before anything else has asked for the fonts
        let t = theme();
        let dpi = APP.with_borrow(|a| a.dpi);
        let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
        let (body, icon_s) = APP.with_borrow(|a| (a.fonts[0], a.fonts[5]));
        let hover = APP.with_borrow(|a| a.nc_hover);
        let (_, bw) = nc_size(hwnd);
        let band = RECT { left: 0, top: 0, right: cw, bottom: cap };
        shape(dc, band, t.side, 0);
        shape(dc, RECT { left: 0, top: cap - 1, right: cw, bottom: cap }, t.sep, 0);
        let x0 = cw - bw * 3;
        let zoomed = IsZoomed(hwnd) != 0;
        let buttons = [(0u8, "\u{E921}"), (1, if zoomed { "\u{E923}" } else { "\u{E922}" }), (2, "\u{E8BB}")];
        for (i, glyph) in buttons {
            let r = RECT { left: x0 + bw * i as i32, top: 0, right: x0 + bw * (i as i32 + 1), bottom: cap - 1 };
            // the close button is red under the pointer in every look, the way Windows draws it
            let (bg, ink) = if i == 2 { (rgb(232, 17, 35), rgb(255, 255, 255)) } else { (t.hover, t.fg) };
            if hover == Some(i) {
                shape(dc, r, bg, 0);
                text(dc, icon_s, glyph, r, ink, DT_CENTER);
            } else {
                text(dc, icon_s, glyph, r, t.dim, DT_CENTER);
            }
        }
        // the program's icon (the class icon, 16 px at 96 dpi) and the window's name, left of the buttons
        let s = p(16);
        let mut ic = SendMessageW(hwnd, WM_GETICON, ICON_SMALL2 as usize, 0);
        if ic == 0 {
            ic = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0);
        }
        if ic == 0 {
            ic = GetClassLongPtrW(hwnd, GCLP_HICONSM) as isize;
        }
        let l = p(11);
        if ic != 0 {
            DrawIconEx(dc, l, (cap - 1 - s) / 2, ic as _, s, s, 0, null_mut::<std::ffi::c_void>(), DI_NORMAL);
        }
        let mut buf = [0u16; 160];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let name = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let tr = RECT { left: l + s + p(9), top: 0, right: x0 - p(6), bottom: cap - 1 };
        text(dc, body, &name, tr, t.fg, DT_LEFT);
    }
}

/// The height the window keeps for its own caption: the caption strip while the look is a dark macOS one, and 0 while it is any
/// other look, which keeps the system's caption (see `nc_size`). Everything that lays the body out measures from this.
fn cap_of(hwnd: HWND) -> i32 {
    if rustshell_common::style::dark_macos() {
        unsafe { nc_size(hwnd).0 }
    } else {
        0
    }
}

/// Repaints only the caption strip after a hover, a zoom or a colour change.
unsafe fn nc_repaint(hwnd: HWND) {
    unsafe {
        let (mut rc, cap): (RECT, i32) = (std::mem::zeroed(), cap_of(hwnd));
        if cap <= 0 {
            return; // the system owns the caption in this look
        }
        GetClientRect(hwnd, &mut rc);
        InvalidateRect(hwnd, &RECT { left: 0, top: 0, right: rc.right, bottom: cap }, 0);
    }
}

/// (Re)creates the fonts when the style's face (Segoe UI Variable / Consolas) differs from the one in use.
/// 0 body, 1 page title, 2 icons, 3 small text, 4 section headers, 5 small icons.
fn refresh_fonts() {
    let mono = rustshell_common::style::style().mono();
    APP.with_borrow_mut(|a| {
        if a.fonts[0] != 0 && a.mono == mono {
            return;
        }
        let font = |h: f32, w: i32, face: &str| unsafe { CreateFontW(-((h * a.dpi as f32 / 96.0).round() as i32), 0, 0, 0, w, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) as isize };
        let (face, icons) = (rustshell_common::style::ui_face(), rustshell_common::style::icon_face());
        let new = [font(14.5, 400, face), font(28.0, 600, face), font(16.0, 400, icons), font(12.0, 400, face), font(12.5, 600, face), font(13.0, 400, icons)];
        for f in a.fonts.into_iter().filter(|&f| f != 0) {
            unsafe { DeleteObject(f as _) };
        }
        (a.fonts, a.mono) = (new, mono);
    });
}

unsafe fn paint(hwnd: HWND) {
    unsafe {
        refresh_fonts();
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        // the caption strip is the top of the client (see nc_paint): the body gets the rest, in its own surface
        let cap = cap_of(hwnd);
        let cw = rc.right;
        let ch = (rc.bottom - cap).max(1);
        rc.bottom = ch;
        let (mem, bmp) = (CreateCompatibleDC(dc), CreateCompatibleBitmap(dc, cw, ch));
        let old = SelectObject(mem, bmp);
        let t = theme();
        APP.with_borrow(|a| {
            let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
            let rd = |v: i32| if t.square { 0 } else { p(v) };
            let inset = |r: RECT, n: i32| RECT { left: r.left + n, top: r.top + n, right: r.right - n, bottom: r.bottom - n };
            let [body, title, icon, small, section, icon_s] = a.fonts;
            // a switch at the right end of `inner`: None is drawn disabled
            let switch = |inner: RECT, r: RECT, on: Option<bool>| {
                let (w, h) = (p(42), p(24));
                let (l, tp) = (inner.right - w, r.top + (r.bottom - r.top - h) / 2);
                let lit = on == Some(true);
                let track = if lit { t.accent } else if on.is_none() { mix(t.card, t.off, 0.5) } else { t.off };
                shape(mem, RECT { left: l, top: tp, right: l + w, bottom: tp + h }, track, rd(h));
                let k = h - p(4);
                let kx = if lit { l + w - k - p(2) } else { l + p(2) };
                shape(mem, RECT { left: kx, top: tp + p(2), right: kx + k, bottom: tp + p(2) + k }, if on.is_none() { mix(t.fg, t.card, 0.5) } else { rgb(255, 255, 255) }, rd(k));
            };
            shape(mem, rc, t.bg, 0);
            // sidebar: one surface with the title bar, a hairline to the content
            rustshell_common::style::backdrop(mem, RECT { left: p(SIDE), ..rc }, a.dpi as f32 / 96.0);
            shape(mem, RECT { left: 0, top: 0, right: p(SIDE), bottom: ch }, t.side, 0);
            shape(mem, RECT { left: p(SIDE), top: 0, right: p(SIDE) + 1, bottom: ch }, t.sep, 0);
            for (i, pg) in a.pages.iter().enumerate() {
                let r = RECT { left: p(10), top: p(NAV_TOP + NAV_H * i as i32), right: p(SIDE - 10), bottom: p(NAV_TOP + NAV_H * (i as i32 + 1) - 2) };
                let sel = i == a.page;
                if sel {
                    shape(mem, r, t.sel, rd(8));
                }
                let (glyph, tile) = ICONS.get(i).copied().unwrap_or(("", t.dim));
                let s = p(26);
                let tr = RECT { left: r.left + p(8), top: (r.top + r.bottom - s) / 2, right: r.left + p(8) + s, bottom: (r.top + r.bottom + s) / 2 };
                if t.square {
                    text(mem, icon_s, glyph, tr, if sel { t.accent } else { t.dim }, DT_CENTER);
                } else {
                    shape(mem, tr, tile, p(14));
                    text(mem, icon_s, glyph, tr, rgb(255, 255, 255), DT_CENTER);
                }
                text(mem, body, &pg.title, RECT { left: tr.right + p(12), ..r }, if sel { t.fg } else { mix(t.dim, t.fg, 0.55) }, DT_LEFT);
            }
            let Some(pg) = a.pages.get(a.page) else { return };
            let (cl, cr) = col(cw, a.dpi);
            text(mem, title, &pg.title, RECT { left: cl + p(4), top: p(18), right: cr, bottom: p(70) }, t.fg, DT_LEFT);
            // rows scroll under the title: nothing is drawn above their top edge
            let saved = SaveDC(mem);
            IntersectClipRect(mem, p(SIDE) + 1, p(ROWS_TOP - 8), cw, ch);
            let scroll = a.scroll.min(max_scroll(pg.rows.len(), ch * 96 / a.dpi.max(1)));
            let n = pg.rows.len();
            let is_head = |i: usize| matches!(pg.rows.get(i), Some(Row::Header(_)));
            for (i, row) in pg.rows.iter().enumerate() {
                let y = p(ROWS_TOP + ROW_H * i as i32 - scroll);
                let r = RECT { left: cl, top: y, right: cr, bottom: y + p(ROW_H) };
                if r.bottom < 0 || r.top > ch {
                    continue;
                }
                if let Row::Header(s) = row {
                    text(mem, section, s, RECT { left: cl + p(16), top: r.bottom - p(30), right: cr, bottom: r.bottom - p(8) }, t.dim, DT_LEFT);
                    continue;
                }
                // grouped card: rounded at the top of a group and at its bottom, hairlines between its rows
                let (first, last) = (i == 0 || is_head(i - 1), i + 1 == n || is_head(i + 1));
                // each row paints only its own slot: a rounded half where the group starts or ends, a square half elsewhere
                let (rad, mid) = (rd(12), (r.top + r.bottom) / 2);
                shape(mem, RECT { bottom: mid + 1, ..r }, t.card, if first { rad * 2 } else { 0 });
                shape(mem, RECT { top: mid, ..r }, t.card, if last { rad * 2 } else { 0 });
                if first {
                    shape(mem, RECT { top: r.top + rad, bottom: mid + 1, ..r }, t.card, 0); // squares the bottom corners of the top half
                }
                if last {
                    shape(mem, RECT { top: mid, bottom: r.bottom - rad, ..r }, t.card, 0);
                }
                if !first {
                    shape(mem, RECT { left: r.left + p(16), top: r.top, right: r.right - p(16), bottom: r.top + 1 }, t.sep, 0);
                }
                if a.hover == Some(i) {
                    shape(mem, inset(r, p(4)), t.hover, rd(9) * 2);
                }
                let inner = RECT { left: r.left + p(16), right: r.right - p(16), ..r };
                match row {
                    Row::Header(_) => {}
                    Row::Toggle { label, key, name, on_when, default, .. } => {
                        text(mem, body, label, inner, t.fg, DT_LEFT);
                        switch(inner, r, Some(is_on(sys::dword(HKEY_CURRENT_USER, key, name), *on_when, *default)));
                    }
                    Row::Switch(label, value, _) => {
                        let v = value();
                        text(mem, body, label, inner, if v.is_some() { t.fg } else { t.dim }, DT_LEFT);
                        switch(inner, r, v);
                    }
                    Row::Info(label, value) => {
                        // the label keeps what it needs (up to half the row), the value gets the rest
                        let lw = text_width(mem, body, label).min((inner.right - inner.left) / 2);
                        text(mem, body, label, RECT { right: inner.left + lw, ..inner }, t.fg, DT_LEFT);
                        text(mem, body, value, RECT { left: inner.left + lw + p(16), ..inner }, t.dim, DT_RIGHT);
                    }
                    Row::Cycle(label, value, op) => {
                        text(mem, body, label, inner, if matches!(op, Op::Hidden) { t.accent } else { t.fg }, DT_LEFT);
                        let chev = !matches!(op, Op::Nop | Op::Hidden) && (listed(*op) || !matches!(op, Op::Topology));
                        let vr = RECT { right: inner.right - if chev { p(22) } else { 0 }, ..inner };
                        let open = a.pick.as_ref().is_some_and(|pk| pk.row == i);
                        text(mem, body, &value(), vr, if open { t.accent } else { t.dim }, DT_RIGHT);
                        if chev {
                            // a list opens (chevron down, up while open); other rows act on a click
                            let g = if !listed(*op) { "\u{E76C}" } else if open { "\u{E70E}" } else { "\u{E70D}" };
                            text(mem, icon_s, g, inner, if open { t.accent } else { t.dim }, DT_RIGHT);
                        }
                    }
                    Row::Adapter(ad, open) => {
                        let lit = ad.up && ad.internet != Some(false);
                        let glyph = if ad.wifi { "\u{E701}" } else { "\u{E839}" };
                        text(mem, icon, glyph, RECT { right: inner.left + p(22), ..inner }, if lit { t.accent } else { t.dim }, DT_CENTER);
                        let tl = inner.left + p(34);
                        let st = ad.status();
                        let sw = text_width(mem, small, &st);
                        let right = inner.right - p(22) - sw - p(18);
                        text(mem, body, &ad.name, RECT { left: tl, top: r.top + p(7), right, bottom: r.top + p(29) }, t.fg, DT_LEFT);
                        text(mem, small, &ad.summary(), RECT { left: tl, top: r.top + p(27), right, bottom: r.bottom - p(7) }, t.dim, DT_LEFT);
                        let sr = RECT { right: inner.right - p(22), ..inner };
                        text(mem, small, &st, sr, t.dim, DT_RIGHT);
                        let dot = p(7);
                        let (dx, cy) = (sr.right - sw - p(8) - dot, (r.top + r.bottom) / 2);
                        let dc = match (ad.up, ad.internet) {
                            (false, _) => t.off,
                            (_, Some(true)) => rustshell_common::style::GOOD,
                            (_, Some(false)) => rustshell_common::style::WARN,
                            _ => t.accent,
                        };
                        shape(mem, RECT { left: dx, top: cy - dot / 2, right: dx + dot, bottom: cy - dot / 2 + dot }, dc, rd(dot));
                        text(mem, icon_s, if *open { "\u{E70D}" } else { "\u{E76C}" }, inner, t.dim, DT_RIGHT);
                    }
                    Row::Wifi(nw, note) => {
                        let busy = a.connecting.as_ref().is_some_and(|c| c.0 == nw.ssid);
                        // signal: four rising bars, the lit ones in the text colour (accent when connected)
                        let (bw, gap, bh) = (p(3), p(2), p(14));
                        let (bx, by) = (inner.left + p(2), (r.top + r.bottom + bh) / 2);
                        for k in 0..4 {
                            let h = bh * (k + 1) / 4;
                            let lit = (k as u32) < bars(nw.quality);
                            let c = if !lit { t.off } else if nw.connected { t.accent } else { t.fg };
                            let x = bx + k * (bw + gap);
                            shape(mem, RECT { left: x, top: by - h, right: x + bw, bottom: by }, c, rd(2));
                        }
                        let tl = inner.left + p(34);
                        text(mem, body, &nw.ssid, RECT { left: tl, top: r.top + p(7), right: inner.right - p(52), bottom: r.top + p(29) }, t.fg, DT_LEFT);
                        let sub = if busy { t!("Подключение…", "Connecting…", ja: "接続中…", pt: "Conectando…", zh: "正在连接…").into() } else { note.clone() };
                        text(mem, small, &sub, RECT { left: tl, top: r.top + p(27), right: inner.right - p(52), bottom: r.bottom - p(7) }, if busy || nw.connected { t.accent } else { t.dim }, DT_LEFT);
                        if nw.connected {
                            text(mem, icon_s, "\u{E73E}", inner, t.accent, DT_RIGHT);
                        } else if nw.sec.is_none_or(|s| s.needs_key()) && nw.profile.is_none() {
                            text(mem, icon_s, "\u{E72E}", inner, t.dim, DT_RIGHT);
                        }
                    }
                    Row::Item(label, value, cmd) => {
                        let armed = a.armed.as_deref() == Some(label.as_str());
                        let lw = text_width(mem, body, label).min((inner.right - inner.left) * 3 / 5);
                        text(mem, body, label, RECT { right: inner.left + lw, ..inner }, if armed { rustshell_common::style::BAD } else { t.fg }, DT_LEFT);
                        let value = if armed { t!("Нажмите ещё раз", "Click again", ja: "もう一度クリック", pt: "Clique de novo", zh: "再次点击").to_string() } else { value.clone() };
                        let ink = if armed { rustshell_common::style::BAD } else if matches!(cmd, Cmd::Vpn(v) if v.on) || value == t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接") { t.accent } else { t.dim };
                        // a colour row shows its colour as a small square right of the number, outlined so that a colour
                        // close to the card (a background near its own grey) still has an edge
                        let mut vr = RECT { left: inner.left + lw + p(16), right: inner.right - p(22), ..inner };
                        if let Cmd::Color(k) = cmd {
                            if !armed {
                                let s = p(13);
                                let cy = (r.top + r.bottom) / 2;
                                let sr = RECT { left: vr.right - s, top: cy - s / 2, right: vr.right, bottom: cy - s / 2 + s };
                                let c = color_at(*k as usize);
                                shape(mem, sr, t.sep, rd(3) * 2); // hairline edge
                                shape(mem, inset(sr, 1), c, rd(3) * 2);
                                vr.right = sr.left - p(8);
                            }
                        }
                        text(mem, body, &value, vr, ink, DT_RIGHT);
                        text(mem, icon_s, "\u{E76C}", inner, t.dim, DT_RIGHT);
                    }
                    Row::Now(label, value, _) => {
                        let armed = a.armed.as_deref() == Some(label.as_str());
                        let lw = text_width(mem, body, label).min((inner.right - inner.left) * 3 / 5);
                        text(mem, body, label, RECT { right: inner.left + lw, ..inner }, if armed { rustshell_common::style::BAD } else { t.fg }, DT_LEFT);
                        let live = value();
                        let value = if armed { t!("Нажмите ещё раз", "Click again", ja: "もう一度クリック", pt: "Clique de novo", zh: "再次点击").to_string() } else { live };
                        let ink = if armed { rustshell_common::style::BAD } else { t.dim };
                        text(mem, body, &value, RECT { left: inner.left + lw + p(16), right: inner.right - p(22), ..inner }, ink, DT_RIGHT);
                        text(mem, icon_s, "\u{E76C}", inner, t.dim, DT_RIGHT);
                    }
                    Row::Arrange(k) => {
                        // the whole picture is drawn in every slot, clipped to it: scrolling shows the right part of it
                        let top = r.top - p(ROW_H * *k as i32);
                        let bx = RECT { left: r.left + p(16), top: top + p(10), right: r.right - p(16), bottom: top + p(ROW_H * 4) - p(10) };
                        let sv = SaveDC(mem);
                        IntersectClipRect(mem, r.left, r.top, r.right, r.bottom);
                        shape(mem, RECT { left: r.left, top, right: r.right, bottom: top + p(ROW_H * 4) }, t.card, 0);
                        let map = arr_map(&a.layout, bx);
                        let sel = display::selected_index();
                        for (j, m) in a.layout.iter().enumerate() {
                            let (x, y) = match &a.arr {
                                Some(d) if d.idx == j => d.cur,
                                _ => (m.x, m.y),
                            };
                            let (x0, y0) = map.dev(x, y);
                            let (x1, y1) = map.dev(x + m.w, y + m.h);
                            let mr = RECT { left: x0, top: y0, right: x1, bottom: y1 };
                            let dragging = a.arr.as_ref().is_some_and(|d| d.idx == j);
                            shape(mem, mr, if j == sel { t.accent } else { t.off }, rd(6));
                            shape(mem, inset(mr, p(2)), if j == sel { mix(t.accent, t.bg, if dragging { 0.0 } else { 0.25 }) } else { mix(t.card, t.fg, 0.1) }, rd(5));
                            text(mem, title, &(j + 1).to_string(), mr, if j == sel { rgb(255, 255, 255) } else { t.fg }, DT_CENTER);
                            if m.primary {
                                shape(mem, RECT { left: x0 + (x1 - x0) / 2 - p(14), top: y1 - p(10), right: x0 + (x1 - x0) / 2 + p(14), bottom: y1 - p(6) }, if j == sel { rgb(255, 255, 255) } else { t.dim }, rd(4));
                            }
                        }
                        RestoreDC(mem, sv);
                    }
                    Row::Slider(label, src) => {
                        text(mem, body, label, inner, t.fg, DT_LEFT);
                        let (l, rt) = track(cw, a.dpi);
                        let v = audio::volume(*src);
                        let (cy, h) = ((r.top + r.bottom) / 2, p(4));
                        shape(mem, RECT { left: l, top: cy - h / 2, right: rt, bottom: cy + h / 2 }, t.off, rd(h));
                        let x = l + ((rt - l) as f32 * v.unwrap_or(0.0)) as i32;
                        shape(mem, RECT { left: l, top: cy - h / 2, right: x, bottom: cy + h / 2 }, t.accent, rd(h));
                        if v.is_some() {
                            shape(mem, RECT { left: x - p(11), top: cy - p(11), right: x + p(11), bottom: cy + p(11) }, t.sep, rd(22));
                            shape(mem, RECT { left: x - p(10), top: cy - p(10), right: x + p(10), bottom: cy + p(10) }, rgb(255, 255, 255), rd(20));
                        }
                        let pct = v.map_or("—".into(), |v| format!("{}%", (v * 100.0).round() as u32));
                        text(mem, body, &pct, RECT { right: l - p(16), ..inner }, t.dim, DT_RIGHT);
                    }
                }
            }
            RestoreDC(mem, saved);
            // the page's scrollbar: a quiet track, a thumb that darkens while it is dragged
            if let Some((tr, th)) = sbar_geom(a, cw, ch) {
                shape(mem, tr, mix(t.fg, t.bg, 0.88), tr.right - tr.left);
                shape(mem, th, mix(t.fg, t.bg, if a.sbar.is_some() { 0.35 } else { 0.55 }), th.right - th.left);
            }
            // the floating bar at the bottom: a display change to confirm, a prompt, or a Wi-Fi message
            let (r, e) = bar(cw, ch, a.dpi);
            let rad = rd(14) * 2;
            if a.pending > 0 {
                shape(mem, r, t.accent, rad);
                let msg = tf!("Оставить этот режим? Enter: оставить, Esc или {} с: вернуть", "Keep this mode? Enter keeps it, Esc or {} s goes back", ja: "このモードを維持しますか? Enter で維持、Esc または {} 秒後に元に戻ります", pt: "Manter este modo? Enter mantém, Esc ou {} s volta ao anterior", zh: "保留此模式？按 Enter 保留，按 Esc 或 {} s 后还原", a.pending);
                text(mem, body, &msg, RECT { left: r.left + p(18), right: r.right - p(18), ..r }, rgb(255, 255, 255), DT_LEFT);
            } else if let Some(pr) = &a.prompt {
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, 1), t.card, rad);
                shape(mem, inset(e, -p(2)), t.accent, rd(8) * 2);
                shape(mem, e, t.bg, rd(6) * 2);
                let ask = match pr {
                    Prompt::HotName => t!("Имя сети точки доступа (до 32 байт)", "Hotspot network name (up to 32 bytes)", ja: "ホットスポットのネットワーク名 (32 バイトまで)", pt: "Nome da rede do hotspot (até 32 bytes)", zh: "热点网络名称（最多 32 字节）").into(),
                    Prompt::HotPass => t!("Новый пароль точки доступа (8–63 символа, латиница)", "New hotspot password (8–63 ASCII characters)", ja: "ホットスポットの新しいパスワード (ASCII 8 ～ 63 文字)", pt: "Nova senha do hotspot (8–63 caracteres ASCII)", zh: "新的热点密码（8–63 个 ASCII 字符）").into(),
                    Prompt::Ssid => t!("Имя скрытой сети", "Hidden network name", ja: "非表示のネットワーク名", pt: "Nome da rede oculta", zh: "隐藏网络名称").into(),
                    Prompt::Proxy(false) => t!("Прокси: адрес:порт (пусто: убрать)", "Proxy: host:port (empty: remove)", ja: "プロキシ: ホスト:ポート (空欄で削除)", pt: "Proxy: host:porta (vazio: remover)", zh: "代理：主机:端口（留空：移除）").into(),
                    Prompt::Proxy(true) => t!("Адрес скрипта PAC (пусто: убрать)", "PAC script address (empty: remove)", ja: "PAC スクリプトのアドレス (空欄で削除)", pt: "Endereço do script PAC (vazio: remover)", zh: "PAC 脚本地址（留空：移除）").into(),
                    Prompt::SrcUrl => t!("Адрес источника обновлений: …/releases или адрес прокси", "Update source address: .../releases or a proxy prefix", ja: "更新元のアドレス: …/releases またはプロキシの接頭辞", pt: "Endereço da origem: …/releases ou prefixo de proxy", zh: "更新源地址：…/releases 或代理前缀").into(),
                    Prompt::EapUser(n) => tf!("Имя пользователя для «{}» (домен\\имя)", "User name for \"{}\" (domain\\name)", ja: "「{}」のユーザー名 (ドメイン\\名前)", pt: "Nome de usuário para \"{}\" (domínio\\nome)", zh: "“{}”的用户名（域\\用户名）", n.ssid),
                    Prompt::EapPass(n, _) => tf!("Пароль «{}»", "Password for \"{}\"", ja: "「{}」のパスワード", pt: "Senha de \"{}\"", zh: "“{}”的密码", n.ssid),
                    Prompt::Key(n, true) => tf!("Пароль «{}» (пусто: открытая)", "Password for \"{}\" (empty: open)", ja: "「{}」のパスワード (空欄: オープン)", pt: "Senha de \"{}\" (vazio: aberta)", zh: "“{}”的密码（留空：开放网络）", n.ssid),
                    Prompt::Key(n, false) => tf!("Пароль «{}»", "Password for \"{}\"", ja: "「{}」のパスワード", pt: "Senha de \"{}\"", zh: "“{}”的密码", n.ssid),
                };
                let label = a.msg.clone().unwrap_or(ask);
                text(mem, body, &label, RECT { left: r.left + p(18), right: e.left - p(14), ..r }, if a.msg.is_some() { rustshell_common::style::BAD } else { t.fg }, DT_LEFT);
            } else if let Some(m) = &a.msg {
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, 1), t.card, rad);
                let dot = p(8);
                let cy = (r.top + r.bottom) / 2;
                shape(mem, RECT { left: r.left + p(18), top: cy - dot / 2, right: r.left + p(18) + dot, bottom: cy + dot / 2 }, if a.connecting.is_some() { t.accent } else { t.dim }, rd(dot));
                text(mem, body, m, RECT { left: r.left + p(36), right: r.right - p(18), ..r }, t.fg, DT_LEFT);
            }
            // the open drop-down list: unfolds away from its row, items fade in, the current value has a check mark
            if let (Some((pr, n, down)), Some(pk)) = (pick_geom(a, cw, ch), a.pick.as_ref()) {
                let k = (pk.t0.elapsed().as_secs_f32() / 0.18).min(1.0);
                let k = k * k * (3.0 - 2.0 * k);
                let hh = ((pr.bottom - pr.top) as f32 * (0.35 + 0.65 * k)) as i32;
                let r = if down { RECT { bottom: pr.top + hh, ..pr } } else { RECT { top: pr.bottom - hh, ..pr } };
                let rad = rd(12) * 2;
                let light = !rustshell_common::style::palette_dark();
                shape(mem, RECT { left: r.left - p(2), top: r.top + p(4), right: r.right + p(2), bottom: r.bottom + p(10) }, mix(t.bg, 0, if light { 0.08 } else { 0.35 }), rad + p(8));
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, 1), t.card, rad);
                let saved = SaveDC(mem);
                IntersectClipRect(mem, r.left, r.top + p(2), r.right, r.bottom - p(2));
                let off = if down { 0 } else { r.top - pr.top }; // unfolding upward: the items ride with the top edge
                for j in 0..n {
                    let idx = pk.top + j;
                    let ir = RECT { left: pr.left + p(6), top: pr.top + off + p(6 + PICK_ROW * j as i32), right: pr.right - p(6), bottom: pr.top + off + p(6 + PICK_ROW * (j as i32 + 1)) };
                    let ink = |c: u32| mix(t.card, c, k);
                    if pk.hover == Some(idx) {
                        shape(mem, ir, ink(t.hover), rd(8) * 2);
                    }
                    let sel = pk.cur == Some(idx);
                    text(mem, body, &pk.items[idx], RECT { left: ir.left + p(12), right: ir.right - p(36), ..ir }, ink(if sel { t.accent } else { t.fg }), DT_LEFT);
                    if sel {
                        text(mem, icon_s, "\u{E73E}", RECT { right: ir.right - p(12), ..ir }, ink(t.accent), DT_RIGHT);
                    }
                }
                // a thin scroll thumb when not everything fits
                let total = pk.items.len();
                if total > n {
                    let (th, tt) = (r.bottom - r.top - p(16), r.top + p(8));
                    let (a0, a1) = (tt + th * pk.top as i32 / total as i32, tt + th * (pk.top + n) as i32 / total as i32);
                    shape(mem, RECT { left: r.right - p(6), top: a0, right: r.right - p(3), bottom: a1 }, mix(t.card, t.dim, 0.6 * k), rd(3) * 2);
                }
                RestoreDC(mem, saved);
            }
        });
        let (mut rc2, cap2): (RECT, i32) = (std::mem::zeroed(), cap_of(hwnd));
        GetClientRect(hwnd, &mut rc2);
        if cap2 > 0 {
            nc_paint(dc, hwnd, rc2.right, cap2); // the caption strip, in the look's colours
        }
        BitBlt(dc, 0, cap2, cw, ch, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }
}

enum Act {
    Page(usize),
    Flip(&'static str, &'static str, u32),
    Do(Op),
    Pick(Op, usize), // open the list of values of the row at this index
    Volume(f32, audio::Src),
    Cmd(Cmd),
    Arr(i32, i32),
    Wifi(wifi::Net),
    Adapter(String),
}

/// The row under client y (device px), None above the rows or past the last one.
fn row_at_scrolled(a: &App, y: i32) -> Option<usize> {
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    if y < p(ROWS_TOP - 8) {
        return None;
    }
    let rows = &a.pages.get(a.page)?.rows;
    row_at(y + p(a.scroll), p(ROWS_TOP), p(ROW_H), rows.len())
}

fn click(x: i32, y: i32, cw: i32) -> Option<Act> {
    APP.with_borrow(|a| {
        let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
        if x < p(SIDE) {
            return row_at(y, p(NAV_TOP), p(NAV_H), a.pages.len()).map(Act::Page);
        }
        let rows = &a.pages.get(a.page)?.rows;
        match rows.get(row_at_scrolled(a, y)?)? {
            Row::Cycle(_, _, op) if listed(*op) => Some(Act::Pick(*op, row_at_scrolled(a, y)?)),
            Row::Cycle(_, _, op) => Some(Act::Do(*op)),
            Row::Slider(_, src) => {
                let (l, r) = track(cw, a.dpi);
                (x >= l - p(12) && x <= r + p(12)).then(|| Act::Volume(slider_value(x, l, r), *src))
            }
            Row::Item(_, _, cmd) | Row::Now(_, _, cmd) => Some(Act::Cmd(cmd.clone())),
            Row::Arrange(_) => Some(Act::Arr(x, y)),
            Row::Toggle { key, name, on_when, default, off, .. } => {
                let on = is_on(sys::dword(HKEY_CURRENT_USER, key, name), *on_when, *default);
                Some(Act::Flip(key, name, if on { *off } else { *on_when }))
            }
            Row::Wifi(n, _) => Some(Act::Wifi(n.clone())),
            Row::Adapter(ad, _) => Some(Act::Adapter(ad.name.clone())),
            Row::Switch(_, _, op) => Some(Act::Do(*op)),
            Row::Info(..) | Row::Header(_) => None,
        }
    })
}

/// Ends the confirmation of a display change: `keep` saves the mode, otherwise the saved one comes back.
unsafe fn finish_confirm(hwnd: HWND, keep: bool) {
    unsafe {
        KillTimer(hwnd, 1);
        APP.with_borrow_mut(|a| a.pending = 0);
        match (keep, display::current()) {
            (true, Some(m)) => {
                display::apply(m, true);
            }
            _ => display::revert(),
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The rows that act on a click (the others open a list, see `choose`).
unsafe fn display_or_mute(_hwnd: HWND, op: Op) {
    match op {
        Op::Mute => audio::set_mute(false, !audio::muted(false).unwrap_or(false)),
        Op::MicMute => audio::set_mute(true, !audio::muted(true).unwrap_or(false)),
        Op::Smooth => set_smooth_on(!smooth_on()),
        Op::Primary => drop(display::make_primary()),
        Op::Hdr => {
            if let Some(on) = display::hdr() {
                display::set_hdr(!on);
            }
        }
        Op::Bt => {
            if let Some(on) = bt::state().bt {
                bt::set_bluetooth(!on, ping);
            }
        }
        Op::Air => {
            if let Some(on) = bt::state().air {
                bt::set_airplane(!on, ping);
            }
        }
        Op::Hot => {
            if let Some(on) = hotspot::state().on {
                hotspot::set(!on, ping);
            }
        }
        Op::Autohide => {
            // the bar hides itself until the pointer reaches its edge
            rustshell_common::style::set_autohide(!rustshell_common::style::autohide());
            ping();
        }
        Op::MaxHide => {
            // with auto-hide on, a maximized window keeps the whole screen and the bar steps out of its way
            rustshell_common::style::set_max_hide(!rustshell_common::style::max_hide());
            ping();
        }
        Op::ModsElev => {
            // with UAC switched off every process is elevated: without this switch no mod would ever load
            rustshell_common::style::set_mods_allow_elevated(!rustshell_common::style::mods_allow_elevated());
            ping();
        }
        // the four of the RustShell bar that the gear menu used to hold: one writer, one file, the bar watches it
        Op::DockMag => {
            rustshell_common::style::set_dock_magnify(!rustshell_common::style::dock_magnify());
            ping();
        }
        Op::DockShadow => {
            rustshell_common::style::set_dock_icon_shadow(!rustshell_common::style::dock_icon_shadow());
            ping();
        }
        Op::DeskMag => {
            rustshell_common::style::set_desk_magnify(!rustshell_common::style::desk_magnify());
            ping();
        }
        Op::Stick => {
            rustshell_common::style::set_stick(!rustshell_common::style::stick());
            ping();
        }
        Op::PerMon => {
            let on = !rustshell_common::style::bar_per_monitor();
            rustshell_common::style::set_bar_per_monitor(on);
            if !on {
                note(t!(
                    "Панель остаётся только на основном мониторе.",
                    "The bar stays on the main monitor only.",
                    ja: "バーはメインモニターだけに残ります。",
                    pt: "A barra fica só no monitor principal.",
                    zh: "任务栏只保留在主显示器上。"
                ).to_string());
            }
            ping();
        }
        Op::AltTabMon => {
            rustshell_common::style::set_alttab_per_monitor(!rustshell_common::style::alttab_per_monitor());
            ping();
        }
        Op::Power => {
            rustshell_common::style::set_power_buttons(!rustshell_common::style::power_buttons());
            ping();
        }
        Op::Glass => {
            rustshell_common::style::set_glass(!rustshell_common::style::glass());
            ping();
        }
        Op::Aurora => {
            let on = rustshell_common::style::aurora() > 0;
            rustshell_common::style::set_aurora(if on { 0 } else { 100 });
            ping();
        }
        Op::FenceShadow => {
            rustshell_common::style::set_fence_shadow(!rustshell_common::style::fence_shadow());
            ping();
        }
        Op::HotName => unsafe { open_prompt(_hwnd, Prompt::HotName) },
        Op::HotPass => unsafe { open_prompt(_hwnd, Prompt::HotPass) },
        Op::Proxy => unsafe { open_prompt(_hwnd, Prompt::Proxy(false)) },
        Op::Pac => unsafe { open_prompt(_hwnd, Prompt::Proxy(true)) },
        Op::SrcUrl => unsafe { open_prompt(_hwnd, Prompt::SrcUrl) },
        _ => {}
    }
}

static MAIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
const WM_NOTE: u32 = 0x8000 + 3; // WM_APP + 3: lParam is a Box<String> for the bottom bar
const WM_REFRESH: u32 = 0x8000 + 4; // WM_APP + 4: a thread finished, read the page again
const WM_ROWS: u32 = 0x8000 + 5; // WM_APP + 5: lParam is a Box<(page, rows)> a reading thread finished with

/// Asks the window (from any thread) to read the page again.
fn ping() {
    unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_REFRESH, 0, 0) };
}

/// Shows `s` in the bottom bar and reads the page again (from any thread).
fn note(s: String) {
    let b = Box::into_raw(Box::new(s));
    if unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_NOTE, 0, b as isize) } == 0 {
        drop(unsafe { Box::from_raw(b) });
    }
}

/// Asks for the rows of the page on screen again (not while a list is open or something is being dragged). Reading them
/// happens on a thread: the network, audio, disk and registry calls behind them take long enough to freeze the window.
unsafe fn refresh_page(hwnd: HWND) {
    unsafe {
        let (page, busy, empty) = APP.with_borrow(|a| {
            (a.page, a.pick.is_some() || a.drag.is_some() || a.arr.is_some(), a.pages.get(a.page).is_some_and(|p| p.rows.is_empty()))
        });
        if busy || !live_page(page) {
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if empty {
            // nothing to draw until the thread answers: say so instead of showing an empty page
            let waiting = Row::Info(t!("Состояние", "Status", ja: "状態", pt: "Status", zh: "状态").into(), t!("Чтение…", "Reading…", ja: "読み込み中…", pt: "Lendo…", zh: "正在读取…").into());
            APP.with_borrow_mut(|a| {
                if let Some(p) = a.pages.get_mut(page) {
                    p.rows = vec![waiting];
                }
            });
        }
        request_rows(hwnd, page);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Puts the rows a reading thread sent back into their page (and redraws if that page is on screen).
unsafe fn rows_arrived(hwnd: HWND, page: usize, rows: Vec<Row>) {
    unsafe {
        APP.with_borrow_mut(|a| {
            if let Some(p) = a.pages.get_mut(page) {
                p.rows = rows;
            }
            if page == 0 {
                a.layout = display::layout();
            }
            let len = a.pages.get(page).map_or(0, |p| p.rows.len());
            a.hover = a.hover.filter(|&i| i < len);
        });
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Opens page `i` (the pages that change by themselves are read fresh).
unsafe fn goto(hwnd: HWND, i: usize) {
    unsafe {
        close_prompt(hwnd);
        APP.with_borrow_mut(|a| {
            (a.pick, a.armed) = (None, None);
            (a.page, a.scroll, a.hover) = (i, 0, None);
        });
        if i == APPS_PAGE {
            if let Ok(mut c) = APPS.lock() {
                *c = None; // read the programs again
            }
        }
        match i {
            NET_PAGE => {
                wifi::scan();
                net::refresh(ping);
                hotspot::refresh(ping);
            }
            BT_PAGE => bt::refresh(ping),
            2 => {
                if ext::TEMP_BYTES.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX {
                    ext::measure_temp(ping);
                }
            }
            _ => {}
        }
        refresh_page(hwnd);
    }
}

fn once_more(label: &str) -> bool {
    APP.with_borrow_mut(|a| {
        let again = a.armed.as_deref() == Some(label);
        a.armed = if again { None } else { Some(label.to_string()) };
        again
    })
}

/// What the last look for a release found, for the About page: the newest tag and whether it is newer than this machine.
fn latest_text() -> String {
    use rustshell_common::updatecheck as uc;
    match uc::cached() {
        None => t!("Ещё не проверялось", "Not checked yet", ja: "まだ確認していません", pt: "Ainda não verificado", zh: "尚未检查").to_string(),
        Some((None, _)) => t!("Не удалось проверить", "The check failed", ja: "確認できませんでした", pt: "A verificação falhou", zh: "检查失败").to_string(),
        Some((Some(v), _)) => {
            let cur = uc::installed().unwrap_or_else(shell_version);
            if uc::newer(&v, &cur) {
                tf!("{} — есть обновление", "{} — an update is available", ja: "{} — 更新があります", pt: "{} — há uma atualização", zh: "{} — 有更新", v)
            } else {
                tf!("{} — последняя", "{} — up to date", ja: "{} — 最新です", pt: "{} — atualizada", zh: "{} — 已是最新", v)
            }
        }
    }
}

fn every_names() -> [String; 7] {
    [
        t!("Выключено", "Off", ja: "オフ", pt: "Desligado", zh: "关闭").to_string(),
        t!("Каждый час", "Every hour", ja: "1 時間ごと", pt: "A cada hora", zh: "每 1 小时").to_string(),
        t!("Каждые 2 часа", "Every 2 hours", ja: "2 時間ごと", pt: "A cada 2 horas", zh: "每 2 小时").to_string(),
        t!("Каждые 6 часов", "Every 6 hours", ja: "6 時間ごと", pt: "A cada 6 horas", zh: "每 6 小时").to_string(),
        t!("Каждые 12 часов", "Every 12 hours", ja: "12 時間ごと", pt: "A cada 12 horas", zh: "每 12 小时").to_string(),
        t!("Каждый день", "Every day", ja: "毎日", pt: "Todos os dias", zh: "每天").to_string(),
        t!("Каждую неделю", "Every week", ja: "毎週", pt: "Toda semana", zh: "每周").to_string(),
    ]
}

fn every_text() -> String {
    every_names()[rustshell_common::updatecheck::interval().min(6)].clone()
}

/// The name of one update source, as the list on the About page shows it.
fn source_name(id: &str) -> String {
    let s = match id {
        "github" => t!("GitHub, напрямую", "GitHub, direct", ja: "GitHub (直接)", pt: "GitHub, direto", zh: "GitHub 直连"),
        "gitcode" => t!("Зеркало GitCode (быстрее в Китае)", "GitCode mirror (faster in China)", ja: "GitCode ミラー (中国で高速)", pt: "Espelho GitCode (mais rápido na China)", zh: "GitCode 镜像（国内较快）"),
        "custom" => t!("Свой адрес", "An address of my own", ja: "自分のアドレス", pt: "Endereço próprio", zh: "自定义地址"),
        // short enough for the popup: the row is as wide as the list, and a clipped "GitC…" reads as a bug
        _ => t!("Авто (GitHub → GitCode)", "Automatic (GitHub → GitCode)", ja: "自動 (GitHub → GitCode)", pt: "Automático (GitHub → GitCode)", zh: "自动（GitHub → GitCode）"),
    };
    s.to_string()
}

/// The chosen update source, as the row on the About page shows it.
fn update_source_text() -> String {
    source_name(&rustshell_common::updatesrc::chosen())
}

/// The address of a source of the user's own ("" when none was given).
fn src_url_text() -> String {
    let c = rustshell_common::updatesrc::custom();
    if c.trim().is_empty() { t!("Не задан", "Not set", ja: "未設定", pt: "Não definido", zh: "尚未设置").to_string() } else { c }
}

/// The update the About page started, while it runs. The launcher's `autoupdate` writes what it is doing into
/// `%ProgramData%\RustShell\update-progress.txt` (see `updatecheck`), and a thread here copies that into this, so the row
/// on the page and the bar at the bottom can say where the update is.
#[derive(Clone)]
struct Upd {
    /// `start`, `check`, `get`, `swap`, `done` or `fail`.
    stage: String,
    name: String,
    bytes: u64,
    total: u64,
    since: std::time::Instant,
}

static UPD: std::sync::Mutex<Option<Upd>> = std::sync::Mutex::new(None);

/// "1.2 MB" for a byte count.
fn mb(b: u64) -> String {
    if b < 1024 * 1024 { format!("{} KB", b.div_ceil(1024)) } else { format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)) }
}

/// What the About page's "Update now" row shows on its right while the update runs ("" when nothing runs).
fn upd_text() -> String {
    let Ok(u) = UPD.lock() else { return String::new() };
    let Some(u) = u.as_ref() else { return String::new() };
    match u.stage.as_str() {
        "get" if u.total > 0 => {
            let pct = (u.bytes.min(u.total) * 100 / u.total) as u32;
            tf!("Загрузка {} % ({})", "Downloading {} % ({})", ja: "ダウンロード {} % ({})", pt: "Baixando {} % ({})", zh: "正在下载 {} %（{}）", pct, u.name)
        }
        "get" => tf!("Загрузка {} ({})", "Downloading {} ({})", ja: "ダウンロード中 {} ({})", pt: "Baixando {} ({})", zh: "正在下载 {}（{}）", u.name, mb(u.bytes)),
        "swap" => t!("Установка…", "Installing…", ja: "インストール中…", pt: "Instalando…", zh: "正在安装…").to_string(),
        "done" => t!("Готово", "Done", ja: "完了", pt: "Concluído", zh: "完成").to_string(),
        "fail" if !u.name.is_empty() => format!("{}: {}", t!("Ошибка", "Failed", ja: "失敗", pt: "Falhou", zh: "失败"), u.name),
        "fail" => t!("Ошибка", "Failed", ja: "失敗", pt: "Falhou", zh: "失败").to_string(),
        _ => t!("Проверка…", "Checking…", ja: "確認中…", pt: "Verificando…", zh: "正在检查…").to_string(),
    }
}

/// One line for the bar at the bottom: the same stage, with the bytes of a download when they are known.
fn upd_note(u: &Upd) -> String {
    match u.stage.as_str() {
        "get" if u.total > 0 => tf!(
            "Загрузка {0}: {1} из {2} ({3} %)",
            "Downloading {0}: {1} of {2} ({3} %)",
            ja: "{0} をダウンロード中: {1} / {2} ({3} %)",
            pt: "Baixando {0}: {1} de {2} ({3} %)",
            zh: "正在下载 {0}：{1} / {2}（{3} %）",
            u.name, mb(u.bytes), mb(u.total), (u.bytes.min(u.total) * 100 / u.total.max(1)) as u32
        ),
        "get" => tf!("Загрузка {0}: {1}", "Downloading {0}: {1}", ja: "{0} をダウンロード中: {1}", pt: "Baixando {0}: {1}", zh: "正在下载 {0}：{1}", u.name, mb(u.bytes)),
        "swap" => t!("Установка новых файлов…", "Putting the new files in place…", ja: "新しいファイルを配置しています…", pt: "Colocando os novos arquivos no lugar…", zh: "正在替换新文件…").to_string(),
        "check" => t!("Чтение подписанного манифеста…", "Reading the signed manifest…", ja: "署名済みマニフェストを読み込み中…", pt: "Lendo o manifesto assinado…", zh: "正在读取已签名的清单…").to_string(),
        _ => t!("Запуск задачи обновления…", "Starting the update task…", ja: "更新タスクを開始しています…", pt: "Iniciando a tarefa de atualização…", zh: "正在启动更新任务…").to_string(),
    }
}

/// Runs the update in the background and follows it: the scheduled task downloads and installs as SYSTEM, this window
/// only reports what the launcher writes down. Ends by itself when the run says it is done, when `version.txt` names a
/// newer release, or after 20 minutes.
fn start_update() {
    if UPD.lock().is_ok_and(|u| u.is_some()) {
        return; // one at a time
    }
    if UPD.lock().map(|mut u| u.replace(Upd { stage: "start".into(), name: String::new(), bytes: 0, total: 0, since: std::time::Instant::now() })).is_err() {
        return;
    }
    let before = rustshell_common::updatecheck::installed();
    std::thread::spawn(move || {
        let uc = rustshell_common::updatecheck::progress;
        let set = |stage: &str, name: &str, bytes: u64, total: u64| {
            if let Ok(mut u) = UPD.lock() {
                if let Some(u) = u.as_mut() {
                    u.stage = stage.to_string();
                    u.name = name.to_string();
                    u.bytes = bytes;
                    u.total = total;
                }
            }
        };
        if let Err(e) = rustshell_common::updatecheck::apply() {
            set("fail", "", 0, 0);
            note(tf!("Не удалось запустить обновление: {e}", "Could not start the update: {e}", ja: "更新を開始できませんでした: {e}", pt: "Não foi possível iniciar a atualização: {e}", zh: "无法启动更新：{e}"));
            std::thread::sleep(std::time::Duration::from_secs(4));
            if let Ok(mut u) = UPD.lock() { *u = None; }
            ping();
            return;
        }
        let t0 = std::time::Instant::now();
        let mut last_note = String::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let p = uc();
            let over = match &p {
                Some(p) if p.stage == "done" || p.stage == "fail" => Some(p.stage.clone()),
                _ => None,
            };
            match &p {
                Some(p) => {
                    set(&p.stage, &p.name, p.bytes, p.total);
                    let u = UPD.lock().ok().and_then(|u| u.clone());
                    if let Some(u) = u {
                        let n = upd_note(&u);
                        if n != last_note {
                            last_note = n.clone();
                            note(n);
                        }
                    }
                }
                // an updater from before this progress file: only the change of version.txt can be watched
                None => {
                    if let Some(after) = rustshell_common::updatecheck::installed() {
                        if before.as_deref() != Some(after.as_str()) {
                            set("done", "", 0, 0);
                        }
                    }
                }
            }
            ping();
            let ended = over.is_some() || UPD.lock().is_ok_and(|u| u.as_ref().is_some_and(|u| u.stage == "done" || u.stage == "fail")) || t0.elapsed().as_secs() > 1200;
            if ended {
                let stage = UPD.lock().ok().and_then(|u| u.as_ref().map(|u| u.stage.clone())).unwrap_or_else(|| "fail".into());
                let now = rustshell_common::updatecheck::installed().unwrap_or_else(shell_version);
                note(match stage.as_str() {
                    "done" if before.as_deref() != Some(now.as_str()) => tf!(
                        "Обновлено до {now}: нажмите «Перезапустить RustShell», чтобы применить сразу, иначе файлы вступят в силу при следующем запуске.",
                        "Updated to {now}: press Restart RustShell to apply it now; otherwise the files take effect the next time the programs start.",
                        ja: "{now} に更新しました。「RustShell を再起動」で即時に、押さなければ次回起動時に有効になります。",
                        pt: "Atualizado para {now}: use Reiniciar o RustShell para aplicar agora; senão, os arquivos passam a valer no próximo início.",
                        zh: "已更新到 {now}：点「重启 RustShell」立即生效，否则各程序下次启动时生效。"
                    ),
                    "done" => tf!("Обновление {now} завершено: менять нечего.", "The update to {now} finished: nothing needed replacing.", ja: "更新 {now} が完了しました。置き換えるものはありませんでした。", pt: "A atualização para {now} terminou: nada precisou ser substituído.", zh: "更新到 {now} 已完成：没有需要替换的文件。"),
                    _ => {
                        // the updater puts the reason into the progress line's name field, so the user is not left with
                        // "failed, see the log" while the log is somewhere in ProgramData
                        let why = UPD.lock().ok().and_then(|u| u.as_ref().map(|u| u.name.clone())).unwrap_or_default();
                        if why.is_empty() {
                            t!(
                                "Обновление не удалось: см. журнал обновления.",
                                "The update failed: see the update log.",
                                ja: "更新に失敗しました。更新ログを参照してください。",
                                pt: "A atualização falhou: veja o log de atualização.",
                                zh: "更新失败：请查看更新日志。"
                            ).to_string()
                        } else {
                            tf!(
                                "Обновление не удалось: {why}",
                                "The update failed: {why}",
                                ja: "更新に失敗しました: {why}",
                                pt: "A atualização falhou: {why}",
                                zh: "更新失败：{why}"
                            )
                        }
                    }
                });
                rustshell_common::updatecheck::clear_progress();
                std::thread::sleep(std::time::Duration::from_secs(4));
                if let Ok(mut u) = UPD.lock() { *u = None; }
                ping();
                return;
            }
        }
    });
}

/// The installed RustShell's version: the file the updater rewrites on every install, else the uninstall entry the
/// installer wrote (which the updater never touches, so after an update it is stale).
fn shell_version() -> String {
    let dir = std::env::var("ProgramFiles").map(|p| std::path::PathBuf::from(p).join("RustShell")).unwrap_or_else(|_| std::path::PathBuf::from(r"C:\Program Files\RustShell"));
    if let Some(v) = std::fs::read_to_string(dir.join("version.txt")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        return v;
    }
    let v = sys::string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RustShell", "DisplayVersion").unwrap_or_default();
    if !v.trim().is_empty() {
        return v.trim().to_string();
    }
    "—".into()
}

/// Opens a web page in whatever the system uses for it (the Git link of the About page).
fn open_url(url: &str) {
    let (verb, target) = (wide("open"), wide(url));
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// The Windows colour dialog for one of the seven colours of the shared look, starting at the colour on screen.
unsafe fn pick_color(hwnd: HWND, i: usize) -> Option<u32> {
    use windows_sys::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
    let p = rustshell_common::style::pal();
    let now = [p.bg, p.line, p.hover, p.active, p.accent, p.text, p.dim, p.icon][i.min(7)];
    static CUST: Mutex<[u32; 16]> = Mutex::new([0xFFFFFF; 16]);
    let mut cust = CUST.lock().unwrap();
    unsafe {
        let mut cc: CHOOSECOLORW = std::mem::zeroed();
        cc.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
        cc.hwndOwner = hwnd;
        cc.rgbResult = now;
        cc.lpCustColors = cust.as_mut_ptr();
        cc.Flags = CC_RGBINIT | CC_FULLOPEN;
        (ChooseColorW(&mut cc) != 0).then_some(cc.rgbResult)
    }
}

/// Puts the rainbow underlay where the look that was just applied says it belongs: on for the macOS shape with a dark palette
/// (a look written before the rainbow existed still gets it), off for every other look, so picking 浅色 turns the tint off
/// rather than leaving a value nobody can see behind the switch.
fn settle_aurora() {
    use rustshell_common::style;
    if style::dark_macos() {
        if style::aurora() == 0 {
            style::set_aurora(100);
        }
    } else if style::aurora() > 0 {
        style::set_aurora(0);
    }
}

/// Puts the look on screen on the clipboard as one line of text, for a chat message or a post.
unsafe fn copy_look(say: impl Fn(String)) {
    use rustshell_common::style::Theme;
    let name = t!("Мой вид", "My look", ja: "マイ外観", pt: "Minha aparência", zh: "我的外观").to_string();
    string_to_clip(Theme::current(&name).share_code());
    say(t!("Код вида скопирован в буфер обмена", "The look's code is on the clipboard", ja: "外観のコードをコピーしました", pt: "O código da aparência está na área de transferência", zh: "已复制当前外观的分享码").into());
}

/// Reads a code from the clipboard, applies it and keeps it under its own name among the saved looks.
unsafe fn paste_look(say: impl Fn(String), hwnd: HWND) {
    use rustshell_common::style::{self, Theme};
    let text = string_from_clip().unwrap_or_default();
    let Some(th) = Theme::from_share_code(&text) else {
        say(t!("В буфере обмена нет кода вида (RUSTSHELL-LOOK-1:…)", "The clipboard holds no look code (RUSTSHELL-LOOK-1:…)", ja: "クリップボードに外観コードがありません (RUSTSHELL-LOOK-1:…)", pt: "A área de transferência não tem um código de aparência (RUSTSHELL-LOOK-1:…)", zh: "剪贴板里没有外观分享码（RUSTSHELL-LOOK-1:…）").into());
        return;
    };
    let mut list = style::themes();
    match list.iter().position(|t| t.name == th.name) {
        Some(i) => list[i] = th.clone(),
        None => list.push(th.clone()),
    }
    style::save_themes(&list);
    th.apply();
    settle_aurora();
    style::reload();
    refresh_fonts();
    sync_system(Some(th.style), th.colors.get(4).copied());
    unsafe { SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED) };
    say(tf!("Вид «{}» добавлен и включён", "The look \"{}\" is added and on", ja: "外観「{}」を追加して適用しました", pt: "A aparência \"{}\" foi adicionada e aplicada", zh: "已添加并启用外观“{}”", th.name));
}

const CF_UNICODETEXT_FORMAT: u32 = 13; // not in the windows-sys modules this crate enables

fn string_to_clip(s: String) {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !h.is_null() {
            let p = GlobalLock(h);
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p as *mut u8, bytes);
                GlobalUnlock(h);
                SetClipboardData(CF_UNICODETEXT_FORMAT, h);
            }
        }
        CloseClipboard();
    }
}

fn string_from_clip() -> Option<String> {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT_FORMAT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h);
            if !p.is_null() {
                // the block is UTF-16: read it as wide characters up to its terminator
                let mut n = 0usize;
                let w = p as *const u16;
                while *w.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(w, n)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

/// Keeps the look on screen under a name of its own (the same naming the gear menu's saved-looks page used).
fn save_look() {
    let mut list = rustshell_common::style::themes();
    let name = |n: usize| tf!("Шаблон {}", "Template {}", ja: "テンプレート {}", pt: "Modelo {}", zh: "模板 {}", n);
    let n = (1..).find(|&n| !list.iter().any(|t| t.name == name(n))).unwrap_or(1);
    list.push(rustshell_common::style::Theme::current(&name(n)));
    rustshell_common::style::save_themes(&list);
}

/// Windows' own theme follows the shell, so the two never disagree: a look that is plainly day or night also sets Windows'
/// apps and system day/night, and an accent goes into Explorer's accent and into DWM. Explorer holds the accent as ABGR in
/// the low 24 bits of the DWORD -- which is exactly the byte order of a COLORREF, so no swapping is needed. Auto is left
/// alone: that look asks Windows which way to go, and writing there would be answering its own question.
fn sync_system(look: Option<rustshell_common::style::Style>, accent: Option<u32>) {
    use rustshell_common::style::Style;
    if let Some(s) = look {
        if s != Style::Auto {
            let light = u32::from(s.light());
            sys::set_hkcu_dword(PERSONALIZE, "AppsUseLightTheme", light);
            sys::set_hkcu_dword(PERSONALIZE, "SystemUsesLightTheme", light);
        }
    }
    if let Some(c) = accent.filter(|&c| c != 0) {
        let abgr = 0xFF00_0000 | (c & 0x00FF_FFFF);
        sys::set_hkcu_dword(ACCENT_KEY, "AccentColorMenu", abgr);
        sys::set_hkcu_dword(ACCENT_KEY, "AccentColor", abgr);
        sys::set_hkcu_dword(ACCENT_KEY, "StartColorMenu", abgr);
        sys::set_hkcu_dword(DWM_KEY, "AccentColor", abgr);
    }
    sys::announce_theme();
}

/// The dark-theme switches paint RustShell as well: a dark Windows paints the shell dark, a light one paints it light.
/// Skins that come as a pair swap to their sibling; "follow Windows" is left to follow on its own, and a skin with no
/// sibling keeps its look -- there the switch moves Windows only.
fn sync_shell(dark: bool) {
    use rustshell_common::style::{set_style, style, Style};
    let cur = style();
    if cur == Style::Auto {
        return;
    }
    let want = match (cur, dark) {
        (Style::Macos | Style::MacosDark, true) => Style::MacosDark,
        (Style::Macos | Style::MacosDark, false) => Style::Macos,
        (Style::Kde | Style::KdeLight, true) => Style::Kde,
        (Style::Kde | Style::KdeLight, false) => Style::KdeLight,
        (other, _) => other,
    };
    if want != cur {
        set_style(want);
        rustshell_common::style::carry_palette(dark); // the colours belong to the side they were mixed for
        rustshell_common::style::follow_aurora();
        rustshell_common::style::reload(); // this window repaints at once; the bar and the desktop on their watch tick
    }
}

/// What a click on an `Item` row does.
unsafe fn run_cmd(hwnd: HWND, label: &str, cmd: Cmd) {
    unsafe {
        let say = |m: String| APP.with_borrow_mut(|a| a.msg = Some(m));
        match cmd {
            // destructive ones need a second click on the same row
            Cmd::Uninstall(c) => {
                if once_more(label) {
                    say(if ext::uninstall(&c) { tf!("Запущено удаление «{}»", "Uninstalling \"{}\"", ja: "「{}」をアンインストールしています", pt: "Desinstalando \"{}\"", zh: "正在卸载“{}”", label) } else { tf!("Не удалось запустить удаление «{}»", "Could not start uninstalling \"{}\"", ja: "「{}」のアンインストールを開始できませんでした", pt: "Não foi possível iniciar a desinstalação de \"{}\"", zh: "无法开始卸载“{}”", label) });
                }
            }
            Cmd::BtUnpair(id) => {
                if once_more(label) {
                    bt::unpair(id, ping);
                }
            }
            Cmd::DelLook => {
                if once_more(label) {
                    rustshell_common::style::save_themes(&[]);
                    say(t!("Сохранённые виды удалены", "Saved looks deleted", ja: "保存した外観を削除しました", pt: "Aparências salvas excluídas", zh: "已删除保存的外观").into());
                }
            }
            Cmd::ResetAll => {
                if once_more(label) {
                    rustshell_common::style::reset_all();
                    rustshell_common::style::reload();
                    refresh_fonts();
                    say(t!("Всё вернулось к настройкам по умолчанию", "Everything is back to its defaults", ja: "すべて初期設定に戻しました", pt: "Tudo voltou ao padrão", zh: "已恢复全部默认设置").into());
                }
            }
            c => {
                APP.with_borrow_mut(|a| a.armed = None);
                match c {
                    Cmd::Vpn(v) => {
                        let name = v.name.clone();
                        if v.on {
                            std::thread::spawn(move || {
                                ext::hang_up(&name);
                                note(tf!("VPN «{}» отключён", "VPN \"{}\" disconnected", ja: "VPN「{}」を切断しました", pt: "VPN \"{}\" desconectada", zh: "VPN“{}”已断开", name));
                            });
                        } else {
                            say(tf!("Подключение к «{}»…", "Connecting to \"{}\"…", ja: "「{}」に接続中…", pt: "Conectando a \"{}\"…", zh: "正在连接“{}”…", name));
                            std::thread::spawn(move || note(ext::dial(&name, v.pbk.as_deref()).map_or_else(|e| e, |_| tf!("VPN «{}» подключён", "VPN \"{}\" connected", ja: "VPN「{}」に接続しました", pt: "VPN \"{}\" conectada", zh: "VPN“{}”已连接", name))));
                        }
                    }
                    Cmd::CleanTemp => {
                        say(t!("Очистка…", "Cleaning…", ja: "クリーンアップ中…", pt: "Limpando…", zh: "正在清理…").into());
                        ext::clean_temp(note);
                    }
                    Cmd::Wallpaper => {
                        if sys::pick_wallpaper(hwnd).is_ok() {
                            say(t!("Обои изменены", "Wallpaper changed", ja: "壁紙を変更しました", pt: "Plano de fundo alterado").into());
                        }
                    }
                    Cmd::CTune => {
                        if ext::run("cttune.exe", &[]).is_err() {
                            say(t!("Не удалось открыть настройку ClearType (cttune.exe).", "Could not start the ClearType tuner (cttune.exe).", ja: "ClearType の調整 (cttune.exe) を開始できませんでした。", pt: "Não foi possível abrir o ajuste do ClearType (cttune.exe).", zh: "无法打开 ClearType 调节程序（cttune.exe）。").into());
                        }
                    }
                    Cmd::EmptyBin => {
                        if ext::empty_bin(hwnd) {
                            say(t!("Корзина очищена", "Recycle Bin emptied", ja: "ごみ箱を空にしました", pt: "Lixeira esvaziada", zh: "回收站已清空").into());
                        }
                    }
                    Cmd::BtPair(id) => {
                        say(t!("Сопряжение…", "Pairing…", ja: "ペアリング中…", pt: "Pareando…", zh: "正在配对…").into());
                        bt::pair(id, ping);
                    }
                    Cmd::BtScan => {
                        bt::scan(ping);
                        ping();
                    }
                    Cmd::Check => {
                        wu::check(ping);
                        ping();
                    }
                    Cmd::Install => {
                        wu::install(ping);
                        ping();
                    }
                    Cmd::CheckShell => {
                        say(t!("Проверка обновлений RustShell…", "Looking for a RustShell update…", ja: "RustShell の更新を確認中…", pt: "Procurando uma atualização da RustShell…", zh: "正在检查 RustShell 更新…").into());
                        std::thread::spawn(|| {
                            let out = match rustshell_common::updatecheck::check() {
                                Ok(v) => {
                                    let cur = rustshell_common::updatecheck::installed().unwrap_or_else(shell_version);
                                    if rustshell_common::updatecheck::newer(&v, &cur) {
                                        tf!("Доступен {} (сейчас {})", "{} is available (installed: {})", ja: "{} が利用できます (現在 {})", pt: "{} está disponível (instalada: {})", zh: "发现 {}（当前 {}）", v, cur)
                                    } else {
                                        tf!("{}: обновлений нет", "{}: up to date", ja: "{}: 最新です", pt: "{}: atualizada", zh: "{}：已是最新", v)
                                    }
                                }
                                Err(e) => {
                                    rustshell_common::updatecheck::record_failure();
                                    tf!("Не удалось проверить обновления: {e}", "The update check failed: {e}", ja: "更新の確認に失敗しました: {e}", pt: "A verificação de atualizações falhou: {e}", zh: "检查更新失败：{e}")
                                }
                            };
                            note(out);
                        });
                        ping();
                    }
                    Cmd::UpdateShell => {
                        say(t!("Запуск обновления…", "Starting the update…", ja: "更新を開始しています…", pt: "Iniciando a atualização…", zh: "正在启动更新…").into());
                        start_update(); // follows the scheduled task and shows its progress in the row and the bar
                        ping();
                    }
                    Cmd::RestartShell => {
                        // rs-shell owns the bar and the desktop: it ends and starts them. `restart_shell` first asks the
                        // shell (the file it polls) and, when no shell copy is running to read it — an install that wires
                        // only the bar, where this button used to do nothing — serves the request itself through a
                        // one-shot rs-shell. It can take a few seconds, so this window waits: the shell ends it long
                        // before that whenever it does serve the request itself.
                        std::thread::spawn(|| { let _ = rustshell_common::updatecheck::restart_shell(); });
                        SetTimer(hwnd, 5, 6000, None);
                        SetTimer(hwnd, 6, 9000, None);
                        say(t!("Перезапуск RustShell…", "Restarting RustShell…", ja: "RustShell を再起動しています…", pt: "Reiniciando o RustShell…", zh: "正在重启 RustShell…").into());
                        ping();
                    }
                    Cmd::Link(url) => open_url(url),
                    Cmd::Color(i) => {
                        if let Some(c) = pick_color(hwnd, i as usize) {
                            rustshell_common::style::set_custom_color(i as usize, Some(c));
                            if i == 4 {
                                // the accent is the one colour Windows also owns: keep both on the same value
                                sync_system(None, Some(c));
                            }
                        }
                    }
                    Cmd::ResetColors => rustshell_common::style::reset_custom(),
                    Cmd::SaveLook => save_look(),
                    Cmd::CopyLook => copy_look(say),
                    Cmd::PasteLook => paste_look(say, hwnd),
                    Cmd::Uninstall(_) | Cmd::BtUnpair(_) | Cmd::DelLook | Cmd::ResetAll => {}
                }
            }
        }
        refresh_page(hwnd);
    }
}

/// Scrolls the rows by `by` logical px, keeping them inside their range (also after a resize).
unsafe fn clamp_scroll(hwnd: HWND, by: i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let cap = cap_of(hwnd); // the rows live under the caption strip
        APP.with_borrow_mut(|a| {
            let n = a.pages.get(a.page).map_or(0, |p| p.rows.len());
            a.scroll = (a.scroll + by).clamp(0, max_scroll(n, (rc.bottom - cap) * 96 / a.dpi.max(1)));
        });
    }
}

/// The floating bar at the bottom of the content column and, inside it, the text field of a prompt (device px).
fn bar(cw: i32, ch: i32, dpi: i32) -> (RECT, RECT) {
    let p = |v: i32| v * dpi / 96;
    let (cl, cr) = col(cw, dpi);
    let w = (cr - cl).min(p(620));
    let l = cl + (cr - cl - w) / 2;
    let r = RECT { left: l, top: ch - p(78), right: l + w, bottom: ch - p(24) };
    let e = RECT { left: r.left + w * 11 / 20, top: r.top + p(12), right: r.right - p(12), bottom: r.bottom - p(12) };
    (r, e)
}

const WM_EDIT_KEY: u32 = 0x8000 + 2; // WM_APP + 2: Enter or Esc in the prompt's field (wParam = the key)
const EM_LIMITTEXT: u32 = 0xC5;
const EM_SETSEL: u32 = 0xB1;
const EM_SETMARGINS: u32 = 0xD3;
static EDIT_PROC: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The field's own procedure, which keeps Enter and Esc (a single-line edit only beeps at them) for the window.
unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_KEYDOWN if wp == VK_RETURN as usize || wp == VK_ESCAPE as usize => {
                PostMessageW(GetParent(h), WM_EDIT_KEY, wp, 0); // posted: the field is destroyed there
                0
            }
            WM_CHAR if wp == 13 || wp == 27 => 0,
            _ => CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_PROC.load(std::sync::atomic::Ordering::Relaxed)), h, msg, wp, lp),
        }
    }
}

unsafe fn close_prompt(hwnd: HWND) {
    unsafe {
        let ed = APP.with_borrow_mut(|a| {
            a.prompt = None;
            std::mem::take(&mut a.edit)
        });
        if ed != 0 {
            SetWindowTextW(ed as HWND, wide("").as_ptr());
            DestroyWindow(ed as HWND);
            SetFocus(hwnd);
        }
    }
}

/// Shows the prompt with an empty text field (hidden characters for a password).
unsafe fn open_prompt(hwnd: HWND, pr: Prompt) {
    unsafe {
        close_prompt(hwnd);
        let key = matches!(pr, Prompt::Key(..) | Prompt::EapPass(..) | Prompt::HotPass);
        let limit = match pr {
            Prompt::Ssid => 32,
            Prompt::Proxy(_) => 300,
            Prompt::SrcUrl => 300,
            Prompt::EapUser(_) => 64,
            Prompt::HotName => 32,
            Prompt::HotPass => 63,
            _ => 128,
        };
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (dpi, font) = APP.with_borrow(|a| (a.dpi, a.fonts[0]));
        let (_, e) = bar(rc.right, rc.bottom, dpi);
        let style = WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32 | if key { ES_PASSWORD as u32 } else { 0 };
        let ed = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), style, e.left, e.top, e.right - e.left, e.bottom - e.top, hwnd, null_mut(), GetModuleHandleW(null()), null());
        if ed.is_null() {
            return;
        }
        SendMessageW(ed, WM_SETFONT, font as usize, 0);
        SendMessageW(ed, EM_LIMITTEXT, limit, 0);
        SendMessageW(ed, EM_SETMARGINS, 3, (6 * dpi / 96 * 0x10001) as isize); // left and right
        EDIT_PROC.store(SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_proc as *const () as isize), std::sync::atomic::Ordering::Relaxed);
        SetFocus(ed);
        APP.with_borrow_mut(|a| (a.prompt, a.edit, a.msg) = (Some(pr), ed as isize, None));
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The field's text; the buffer it passed through is wiped (it may be a password).
unsafe fn edit_text(ed: isize) -> String {
    unsafe {
        let mut buf = vec![0u16; 320];
        let n = GetWindowTextW(ed as HWND, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let s = String::from_utf16_lossy(&buf[..n]);
        buf.fill(0);
        s
    }
}

/// A connection was started: the bottom bar says so until its result comes (or 30 s pass).
unsafe fn start_wait(hwnd: HWND, ssid: String, profile: String, new: bool) {
    unsafe {
        APP.with_borrow_mut(|a| {
            a.msg = Some(tf!("Подключение к «{}»…", "Connecting to \"{}\"…", ja: "「{}」に接続中…", pt: "Conectando a \"{}\"…", zh: "正在连接“{}”…", ssid));
            a.connecting = Some((ssid, profile, new));
        });
        SetTimer(hwnd, 3, 30_000, None);
    }
}

/// A new network: saves its profile and connects, or shows why not.
unsafe fn add_network(hwnd: HWND, n: &wifi::Net, sec: wifi::Sec, key: &str, hidden: bool) -> bool {
    unsafe {
        match wifi::add_and_connect(&n.ssid, &n.raw, sec, key, hidden, Some(&n.iface)) {
            Ok(p) => {
                close_prompt(hwnd);
                start_wait(hwnd, n.ssid.clone(), p, true);
                true
            }
            Err(e) => {
                APP.with_borrow_mut(|a| a.msg = Some(e));
                false
            }
        }
    }
}

/// Enter in the prompt: the hidden network's name leads to its password; a password saves the network and connects.
unsafe fn submit_prompt(hwnd: HWND) {
    unsafe {
        let ed = APP.with_borrow(|a| a.edit);
        let mut s = edit_text(ed);
        match APP.with_borrow_mut(|a| a.prompt.take()) {
            Some(Prompt::Ssid) if s.trim().is_empty() || s.len() > 32 => {
                APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::Ssid), Some(t!("Имя сети: от 1 до 32 байт", "Network name: 1 to 32 bytes", ja: "ネットワーク名: 1 ～ 32 バイト", pt: "Nome da rede: de 1 a 32 bytes", zh: "网络名称：1 到 32 字节").into())));
            }
            Some(Prompt::Ssid) => {
                let n = wifi::Net { raw: s.as_bytes().to_vec(), ssid: s.clone(), quality: 0, connected: false, profile: None, sec: Some(wifi::Sec::Wpa2 { tkip: false }), eap: None, iface: std::mem::zeroed() };
                open_prompt(hwnd, Prompt::Key(n, true));
            }
            Some(Prompt::Proxy(pac)) => {
                let v = s.trim().to_string();
                if if pac { ext::valid_pac(&v) } else { ext::valid_proxy(&v) } {
                    ext::set_proxy(pac, &v);
                    close_prompt(hwnd);
                    refresh_page(hwnd);
                } else {
                    APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::Proxy(pac)), Some(t!("Неверный адрес", "Not a valid address", ja: "無効なアドレスです", pt: "Endereço inválido", zh: "地址无效").into())));
                }
            }
            Some(Prompt::SrcUrl) => {
                let v = s.trim().to_string();
                if rustshell_common::updatesrc::valid(&v) {
                    rustshell_common::updatesrc::set_custom(&v);
                    rustshell_common::updatesrc::set_chosen("custom"); // typing an address is choosing it
                    close_prompt(hwnd);
                    refresh_page(hwnd);
                    note(t!("Источник обновлений: проверьте его кнопкой «Проверить обновления».", "The new source is in use: check it with \"Check for updates\".", ja: "新しい更新元を使います: 「更新を確認」で試してください。", pt: "A nova origem está em uso: teste com \"Verificar atualizações\".", zh: "已切换到新更新源：可用「检查更新」试一下。").to_string());
                } else {
                    APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::SrcUrl), Some(t!("Нужен адрес http(s), который оканчивается на /releases или на /", "Needs an http(s) address ending in /releases or /", ja: "http(s) のアドレスを入力してください (/releases または / で終わる)", pt: "Precisa de um endereço http(s) terminando em /releases ou /", zh: "需要 http(s) 地址，以 /releases 或 / 结尾").into())));
                }
            }
            Some(Prompt::HotName) if !hotspot::valid_ssid(&s) => {
                APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::HotName), Some(t!("Имя сети: от 1 до 32 байт", "Network name: 1 to 32 bytes", ja: "ネットワーク名: 1 ～ 32 バイト", pt: "Nome da rede: de 1 a 32 bytes", zh: "网络名称：1 到 32 字节").into())));
            }
            Some(Prompt::HotPass) if !hotspot::valid_pass(&s) => {
                APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::HotPass), Some(t!("Пароль: от 8 до 63 символов латиницей", "Password: 8 to 63 ASCII characters", ja: "パスワード: ASCII 8 ～ 63 文字", pt: "Senha: de 8 a 63 caracteres ASCII", zh: "密码：8 到 63 个 ASCII 字符").into())));
                SendMessageW(ed as HWND, EM_SETSEL, 0, -1);
            }
            Some(Prompt::HotName) => {
                close_prompt(hwnd);
                hotspot::configure(Some(s.trim().to_string()), None, ping);
            }
            Some(Prompt::HotPass) => {
                close_prompt(hwnd);
                hotspot::configure(None, Some(s.clone()), ping);
            }
            Some(Prompt::EapUser(n)) if s.trim().is_empty() => APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::EapUser(n)), Some(t!("Введите имя пользователя", "Enter the user name", ja: "ユーザー名を入力してください", pt: "Digite o nome de usuário", zh: "输入用户名").into()))),
            Some(Prompt::EapUser(n)) => open_prompt(hwnd, Prompt::EapPass(n, s.trim().to_string())),
            Some(Prompt::EapPass(n, user)) => match wifi::add_eap_and_connect(&n.ssid, &n.raw, n.eap.unwrap_or("WPA2"), &user, &s, false, Some(&n.iface)) {
                Ok(profile) => {
                    close_prompt(hwnd);
                    start_wait(hwnd, n.ssid.clone(), profile, true);
                }
                Err(e) => {
                    APP.with_borrow_mut(|a| (a.prompt, a.msg) = (Some(Prompt::EapPass(n, user)), Some(e)));
                    SendMessageW(ed as HWND, EM_SETSEL, 0, -1);
                }
            },
            Some(Prompt::Key(n, hidden)) => {
                let sec = if hidden && s.is_empty() { wifi::Sec::Open } else { n.sec.unwrap_or(wifi::Sec::Wpa2 { tkip: false }) };
                if !add_network(hwnd, &n, sec, &s, hidden) {
                    APP.with_borrow_mut(|a| a.prompt = Some(Prompt::Key(n, hidden)));
                    SendMessageW(ed as HWND, EM_SETSEL, 0, -1);
                }
            }
            None => {}
        }
        s.as_bytes_mut().fill(0);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// A click on a Wi-Fi network.
unsafe fn wifi_click(hwnd: HWND, n: wifi::Net) {
    unsafe {
        close_prompt(hwnd);
        match (&n.profile, n.sec) {
            _ if n.connected => APP.with_borrow_mut(|a| a.msg = Some(t!("Отключить или забыть: правая кнопка мыши", "Disconnect or forget: right click", ja: "切断または削除: 右クリック", pt: "Desconectar ou esquecer: botão direito", zh: "断开或忘记：右键").into())),
            (Some(p), _) => {
                if wifi::connect(p, &n.iface) {
                    start_wait(hwnd, n.ssid.clone(), p.clone(), false);
                }
            }
            (None, Some(s)) if !s.needs_key() => drop(add_network(hwnd, &n, s, "", false)),
            (None, Some(_)) => open_prompt(hwnd, Prompt::Key(n, false)),
            (None, None) if n.eap.is_some() => open_prompt(hwnd, Prompt::EapUser(n)),
            (None, None) => APP.with_borrow_mut(|a| a.msg = Some(t!("Эта сеть входит сертификатом: такие сети не поддерживаются", "This network signs in with a certificate: not supported", ja: "このネットワークは証明書でサインインします: 非対応です", pt: "Esta rede entra com um certificado: sem suporte", zh: "此网络使用证书登录：不支持").into())),
        }
        SetTimer(hwnd, 2, 1500, None); // look again soon: the list changes as the connection goes
    }
}

/// Right click on a saved network: disconnect / connect, forget.
unsafe fn wifi_menu(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let hit = APP.with_borrow(|a| {
            (x >= a.dpi * SIDE / 96).then(|| row_at_scrolled(a, y)).flatten().and_then(|i| match a.pages.get(a.page)?.rows.get(i)? {
                Row::Wifi(n, _) if n.profile.is_some() => Some(n.clone()),
                _ => None,
            })
        });
        let Some(n) = hit else { return };
        let Some(profile) = n.profile.clone() else { return };
        let (on, off, forget) = (wide(t!("Подключить", "Connect", ja: "接続", pt: "Conectar", zh: "连接")), wide(t!("Отключить", "Disconnect", ja: "切断", pt: "Desconectar", zh: "断开连接")), wide(t!("Забыть сеть", "Forget network", ja: "ネットワークを削除", pt: "Esquecer rede", zh: "忘记网络")));
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, 1, if n.connected { off.as_ptr() } else { on.as_ptr() });
        AppendMenuW(m, MF_STRING, 2, forget.as_ptr());
        let mut pt = POINT { x, y };
        ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null());
        DestroyMenu(m);
        match cmd {
            1 if n.connected => drop(wifi::disconnect()),
            1 => wifi_click(hwnd, n),
            2 => drop(wifi::forget(&profile)),
            _ => return,
        }
        SetTimer(hwnd, 2, 1500, None);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == rustshell_common::style::msg() {
            rustshell_common::style::reload(); // the style changed in the topbar menu: repaint in it
            rustshell_common::style::reload_colors(); // and measure the frame by the colours on disk, not the cached ones
            frame(hwnd);
            // whether this look draws its own caption can have changed with it: the frame has to be measured again, which is
            // what either gives the client the whole window or hands the caption back to the system
            SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            InvalidateRect(hwnd, null(), 0); // the caption is part of the client, so this repaints it too
            UpdateWindow(hwnd); // at once, with the client this look just measured: a painted-elsewhere frame would leave seams
            return 0;
        }
        // client points count from the top of the window, the body's from below the caption strip: shift the vertical half of
        // the packed point so every hit test below finds the row it always found (wheel messages carry screen points)
        let lp = if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK) {
            let (x, y) = (((lp as usize & 0xffff) as i16 as i32), ((((lp as usize) >> 16) & 0xffff) as i16 as i32));
            let cap = cap_of(hwnd);
            if cap == 0 {
                lp // the system's caption is above the body: its points already count from the top of the body
            } else {
                ((((y - cap) as u16) as usize) << 16 | ((x as u16) as usize)) as LPARAM
            }
        } else {
            lp
        };
        match msg {
            WM_PAINT => {
                paint(hwnd);
                0
            }
            // the whole window is client (see nc_paint): the caption strip is painted with the body, the borders and the
            // caption buttons answer as Windows' own do, so dragging, double-click-to-maximise, snapping stay the system's
            WM_NCCALCSIZE if wp != 0 && rustshell_common::style::dark_macos() => {
                if IsZoomed(hwnd) != 0 {
                    // maximised, the window rectangle hangs over the edges of the monitor by the resize frame: the client is
                    // the work area itself, so the caption sits under the top of the screen and nothing hides behind the taskbar
                    let p = lp as *mut NCCALCSIZE_PARAMS;
                    let m = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi: MONITORINFO = std::mem::zeroed();
                    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                    if !m.is_null() && GetMonitorInfoW(m, &mut mi) != 0 {
                        (*p).rgrc[0] = mi.rcWork;
                    }
                }
                0
            }
            WM_NCHITTEST if rustshell_common::style::dark_macos() => {
                let (mut rc, mut pt): (RECT, POINT) = (std::mem::zeroed(), POINT { x: (lp as usize & 0xffff) as i16 as i32, y: (((lp as usize) >> 16) & 0xffff) as i16 as i32 });
                GetClientRect(hwnd, &mut rc);
                ScreenToClient(hwnd, &mut pt);
                let (cap, bw) = nc_size(hwnd);
                let (w, h) = (rc.right, rc.bottom);
                if IsZoomed(hwnd) == 0 {
                    // the resize edges, as wide as the frame the system hides around the client
                    let f = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
                    let (l, r, t, b) = (pt.x < f, pt.x >= w - f, pt.y < f, pt.y >= h - f);
                    let edge = match (l, r, t, b) {
                        (true, _, true, _) => Some(HTTOPLEFT),
                        (_, true, true, _) => Some(HTTOPRIGHT),
                        (true, _, _, true) => Some(HTBOTTOMLEFT),
                        (_, true, _, true) => Some(HTBOTTOMRIGHT),
                        (true, ..) => Some(HTLEFT),
                        (_, true, ..) => Some(HTRIGHT),
                        (_, _, true, _) => Some(HTTOP),
                        (_, _, _, true) => Some(HTBOTTOM),
                        _ => None,
                    };
                    if let Some(e) = edge {
                        return e as LRESULT;
                    }
                }
                match nc_button(pt.x, pt.y, w, cap, bw) {
                    Some(0) => HTMINBUTTON as LRESULT,
                    Some(1) => HTMAXBUTTON as LRESULT,
                    Some(2) => HTCLOSE as LRESULT,
                    _ if pt.y < cap => HTCAPTION as LRESULT,
                    _ => HTCLIENT as LRESULT,
                }
            }
            // The caption strip belongs to the client (see nc_paint), and under a caption the window paints itself the
            // system's own tracking of a caption-button press does not turn into a command: a press on the close button
            // worked, a press on the other two did nothing at all. So the three buttons are answered here with what the
            // system would have sent, and the press asks for it at once — there is no press-then-slide-off cancellation,
            // which is what a band drawn this way reads as anyway. A double click asks twice, so maximise then restore,
            // exactly as Windows does on the middle button.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if rustshell_common::style::dark_macos() => {
                match wp as u32 {
                    HTMINBUTTON => drop(ShowWindow(hwnd, SW_MINIMIZE)),
                    HTMAXBUTTON => drop(ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE })),
                    HTCLOSE => drop(PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0)),
                    _ => return DefWindowProcW(hwnd, msg, wp, lp), // the caption body: dragging, snapping, the system's
                }
                0
            }
            // the caption is client area, so its hover arrives as NC movement (the hit test above says HTCAPTION there)
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE if rustshell_common::style::dark_macos() => {
                let under = if msg == WM_NCMOUSEMOVE {
                    let mut pt = POINT { x: (lp as usize & 0xffff) as i16 as i32, y: (((lp as usize) >> 16) & 0xffff) as i16 as i32 };
                    ScreenToClient(hwnd, &mut pt);
                    let (mut rc, (cap, bw)) = (std::mem::zeroed::<RECT>(), nc_size(hwnd));
                    GetClientRect(hwnd, &mut rc);
                    nc_button(pt.x, pt.y, rc.right, cap, bw)
                } else {
                    None
                };
                let changed = APP.with_borrow_mut(|a| std::mem::replace(&mut a.nc_hover, under) != under);
                if changed {
                    nc_repaint(hwnd);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE | WM_SETTINGCHANGE => {
                clamp_scroll(hwnd, 0);
                let (ed, dpi) = APP.with_borrow(|a| (a.edit, a.dpi));
                if ed != 0 {
                    let mut rc: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rc);
                    let (_, e) = bar(rc.right, rc.bottom - cap_of(hwnd), dpi);
                    MoveWindow(ed as HWND, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
                }
                InvalidateRect(hwnd, null(), 0); // a changed theme repaints in it, and the caption follows
                0
            }
            WM_CTLCOLOREDIT => {
                let t = theme();
                SetTextColor(wp as HDC, t.fg);
                SetBkColor(wp as HDC, t.bg);
                let b = CreateSolidBrush(t.bg);
                let old = APP.with_borrow_mut(|a| std::mem::replace(&mut a.brush, b as isize));
                if old != 0 {
                    DeleteObject(old as _);
                }
                b as LRESULT
            }
            WM_EDIT_KEY => {
                if wp == VK_RETURN as usize {
                    submit_prompt(hwnd);
                } else {
                    close_prompt(hwnd);
                    APP.with_borrow_mut(|a| a.msg = None);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            wifi::WM_WIFI => {
                if wp as i32 == wlan_notification_acm_connection_complete && lp != 0 {
                    let (reason, profile) = *Box::from_raw(lp as *mut (u32, String));
                    // only the connection this window started: Windows also reports its own automatic ones
                    if let Some((ssid, prof, new)) = APP.with_borrow_mut(|a| a.connecting.take_if(|c| c.1 == profile)) {
                        KillTimer(hwnd, 3);
                        let m = (reason != 0).then(|| {
                            if new {
                                wifi::forget(&prof); // a wrong password is not kept: the next click asks again
                            }
                            tf!("Не удалось подключиться к «{}»: {}", "Could not connect to \"{}\": {}", ja: "「{}」に接続できませんでした: {}", pt: "Não foi possível conectar a \"{}\": {}", zh: "无法连接到“{}”：{}", ssid, wifi::reason_text(reason))
                        });
                        APP.with_borrow_mut(|a| a.msg = m);
                    }
                }
                if APP.with_borrow(|a| a.page == NET_PAGE) {
                    refresh_page(hwnd);
                }
                0
            }
            WM_NOTE => {
                let m = *Box::from_raw(lp as *mut String);
                APP.with_borrow_mut(|a| a.msg = Some(m));
                refresh_page(hwnd);
                0
            }
            WM_REFRESH => {
                if let Some(m) = bt::take_note() {
                    APP.with_borrow_mut(|a| a.msg = Some(m));
                }
                refresh_page(hwnd);
                0
            }
            WM_ROWS => {
                let b = Box::from_raw(lp as *mut (usize, Vec<Row>));
                let (page, rows) = *b;
                rows_arrived(hwnd, page, rows);
                0
            }
            WM_TIMER if wp == 3 => {
                KillTimer(hwnd, 3);
                if let Some((ssid, ..)) = APP.with_borrow_mut(|a| a.connecting.take()) {
                    APP.with_borrow_mut(|a| a.msg = Some(tf!("«{}» не ответила за 30 с", "\"{}\" did not answer in 30 s", ja: "「{}」が 30 秒以内に応答しませんでした", pt: "\"{}\" não respondeu em 30 s", zh: "“{}”在 30 s 内未响应", ssid)));
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_TIMER if wp == 4 => {
                if APP.with_borrow(|a| a.pick.as_ref().is_none_or(|pk| pk.t0.elapsed().as_millis() > 220)) {
                    KillTimer(hwnd, 4);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_MOUSEWHEEL if APP.with_borrow(|a| a.pick.is_some()) => {
                // the wheel scrolls an open list instead of the page
                let up = (wp >> 16) as i16 > 0;
                APP.with_borrow_mut(|a| {
                    if let Some(pk) = a.pick.as_mut() {
                        let max = pk.items.len().saturating_sub(PICK_MAX);
                        pk.top = if up { pk.top.saturating_sub(1) } else { (pk.top + 1).min(max) };
                    }
                });
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_MOUSEWHEEL => {
                clamp_scroll(hwnd, -((wp >> 16) as i16 as i32) / 120 * ROW_H);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_TIMER if wp == 2 => {
                let (page, n) = APP.with_borrow_mut(|a| {
                    a.ticks += 1;
                    (a.page, a.ticks)
                });
                if page == NET_PAGE && n % 8 == 0 {
                    wifi::scan(); // about every 30 s; the result arrives as an event
                }
                if page == NET_PAGE && n % 2 == 0 {
                    net::refresh(ping); // about every 8 s, off the window procedure
                }
                if page == BT_PAGE {
                    bt::refresh(ping);
                }
                if page != APPS_PAGE {
                    refresh_page(hwnd); // the pages whose values change by themselves
                }
                SetTimer(hwnd, 2, 4000, None);
                0
            }
            WM_TIMER if wp == 5 => {
                // the "Restarting RustShell…" line has done its job: the bar and the desktop are back
                KillTimer(hwnd, 5);
                let done = t!("Перезапуск RustShell…", "Restarting RustShell…", ja: "RustShell を再起動しています…", pt: "Reiniciando o RustShell…", zh: "正在重启 RustShell…").to_string();
                APP.with_borrow_mut(|a| if a.msg.as_deref() == Some(done.as_str()) { a.msg = None });
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_TIMER if wp == 6 => {
                // RustShell was asked to restart: the line has been read, the window closes itself
                KillTimer(hwnd, 6);
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            }
            WM_TIMER => {
                // the countdown of an unconfirmed display change: at 0 it goes back by itself
                if APP.with_borrow_mut(|a| (a.pending > 0).then(|| a.pending -= 1).is_some_and(|_| a.pending == 0)) {
                    finish_confirm(hwnd, false);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSEMOVE => {
                if APP.with_borrow(|a| a.sbar).is_some() {
                    // the rows follow the thumb: the pointer keeps its offset, the track maps onto what can be scrolled
                    let (mut rc, dpi) = (std::mem::zeroed::<RECT>(), APP.with_borrow(|a| a.dpi));
                    GetClientRect(hwnd, &mut rc);
                    let y = (lp >> 16) as i16 as i32;
                    APP.with_borrow_mut(|a| {
                        let grab = a.sbar.unwrap_or(0);
                        let Some((tr, th)) = sbar_geom(a, rc.right, rc.bottom) else { return };
                        let rows = a.pages.get(a.page).map_or(0, |pg| pg.rows.len());
                        let max = max_scroll(rows, rc.bottom * 96 / dpi.max(1));
                        let span = (tr.bottom - tr.top - (th.bottom - th.top)).max(1);
                        a.scroll = ((y - grab - tr.top) as f32 * max as f32 / span as f32).round() as i32;
                        a.scroll = a.scroll.clamp(0, max);
                    });
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                if let Some(src) = APP.with_borrow(|a| a.drag) {
                    let (mut rc, dpi) = (std::mem::zeroed::<RECT>(), APP.with_borrow(|a| a.dpi));
                    GetClientRect(hwnd, &mut rc);
                    let (l, r) = track(rc.right, dpi);
                    audio::set_volume(src, slider_value((lp & 0xFFFF) as i16 as i32, l, r));
                    InvalidateRect(hwnd, null(), 0);
                }
                if APP.with_borrow(|a| a.arr.is_some()) {
                    let mut rc = std::mem::zeroed::<RECT>();
                    GetClientRect(hwnd, &mut rc);
                    let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                    APP.with_borrow_mut(|a| {
                        let Some(bx) = arr_box(a, rc.right) else { return };
                        let (px, py) = arr_map(&a.layout, bx).desk(x, y);
                        if let Some(d) = a.arr.as_mut() {
                            d.cur = (px - d.grab.0, py - d.grab.1);
                            let m = a.layout[d.idx];
                            d.moved |= (d.cur.0 - m.x).abs() + (d.cur.1 - m.y).abs() > 60;
                        }
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                let mut te = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut te);
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let over = APP.with_borrow_mut(|a| {
                    let it = pick_item(a, rc.right, rc.bottom, x, y);
                    let pk = a.pick.as_mut()?;
                    let old = pk.hover;
                    pk.hover = it.or(old);
                    Some(old != pk.hover)
                });
                if over.is_some() {
                    if over == Some(true) {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0; // rows under an open list do not light up
                }
                let changed = APP.with_borrow_mut(|a| {
                    let side = a.dpi * SIDE / 96;
                    let now = a.pages.get(a.page).and_then(|pg| (x >= side).then(|| row_at_scrolled(a, y)).flatten().filter(|&i| !matches!(pg.rows[i], Row::Info(..) | Row::Header(_) | Row::Arrange(_))));
                    std::mem::replace(&mut a.hover, now) != now
                });
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                if APP.with_borrow_mut(|a| a.hover.take().is_some()) {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                if APP.with_borrow_mut(|a| a.sbar.take()).is_some() {
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                let dropped = APP.with_borrow_mut(|a| {
                    a.drag = None;
                    a.arr.take().map(|d| (d, a.layout.clone()))
                });
                if let Some((d, mons)) = dropped {
                    let m = mons[d.idx];
                    if d.moved {
                        // flush against the nearest edge of another display; Windows refuses gaps and overlaps
                        let others: Vec<_> = mons.iter().enumerate().filter(|(j, _)| *j != d.idx).map(|(_, m)| *m).collect();
                        let (x, y) = display::snap(d.cur.0, d.cur.1, m.w, m.h, &others);
                        if (x, y) != (m.x, m.y) && !display::move_monitor(d.idx, x, y) {
                            APP.with_borrow_mut(|a| a.msg = Some(t!("Windows не приняла такое расположение", "Windows did not accept that arrangement", ja: "Windows がその配置を受け付けませんでした", pt: "O Windows não aceitou essa disposição", zh: "Windows 未接受该排列").into()));
                        }
                    } else {
                        display::select_monitor(d.idx); // a click picks the display the rows below act on
                    }
                    refresh_page(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                // an open list takes the click: an item is chosen, anywhere else only closes it
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                if let Some(picked) = APP.with_borrow_mut(|a| {
                    let it = pick_item(a, rc.right, rc.bottom, x, y);
                    a.pick.take().map(|pk| it.map(|i| (pk.op, i)))
                }) {
                    if let Some((op, i)) = picked {
                        choose(hwnd, op, i);
                    }
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                // the scrollbar: a click on the thumb grabs it, one on the track jumps there and grabs it too
                let grabbed = APP.with_borrow_mut(|a| {
                    let (tr, th) = sbar_geom(a, rc.right, rc.bottom)?;
                    if x < tr.left - (a.dpi * 4 / 96) || x > tr.right + (a.dpi * 4 / 96) || y < tr.top || y > tr.bottom {
                        return None;
                    }
                    let grab = if y >= th.top && y <= th.bottom {
                        y - th.top
                    } else {
                        let rows = a.pages.get(a.page).map_or(0, |pg| pg.rows.len());
                        let max = max_scroll(rows, rc.bottom * 96 / a.dpi.max(1));
                        let span = (tr.bottom - tr.top - (th.bottom - th.top)).max(1);
                        let mid = (th.bottom - th.top) / 2;
                        a.scroll = ((y - mid - tr.top) as f32 * max as f32 / span as f32).round() as i32;
                        a.scroll = a.scroll.clamp(0, max);
                        mid
                    };
                    a.sbar = Some(grab);
                    Some(())
                });
                if grabbed.is_some() {
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
                // a finished Wi-Fi message goes with the next click; a prompt or a running connection keeps its own
                APP.with_borrow_mut(|a| {
                    if a.prompt.is_none() && a.connecting.is_none() {
                        a.msg = None;
                    }
                });
                match click((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32, rc.right) {
                    Some(Act::Do(Op::Radio)) => {
                        wifi::set_radio(!radio_on().unwrap_or(false));
                        SetTimer(hwnd, 2, 1500, None);
                    }
                    Some(Act::Do(Op::Hidden)) => open_prompt(hwnd, Prompt::Ssid),
                    Some(Act::Do(op)) => display_or_mute(hwnd, op),
                    Some(Act::Pick(op, row)) => open_pick(hwnd, op, row),
                    Some(Act::Volume(v, src)) => {
                        audio::set_volume(src, v);
                        SetCapture(hwnd);
                        APP.with_borrow_mut(|a| a.drag = Some(src));
                    }
                    Some(Act::Cmd(cmd)) => {
                        let label = APP.with_borrow(|a| row_at_scrolled(a, (lp >> 16) as i16 as i32).and_then(|i| match a.pages.get(a.page)?.rows.get(i)? {
                            Row::Item(l, ..) | Row::Now(l, ..) => Some(l.clone()),
                            _ => None,
                        }));
                        run_cmd(hwnd, &label.unwrap_or_default(), cmd);
                    }
                    Some(Act::Arr(x, y)) => {
                        let started = APP.with_borrow_mut(|a| {
                            let bx = arr_box(a, rc.right)?;
                            let (px, py) = arr_map(&a.layout, bx).desk(x, y);
                            let i = a.layout.iter().position(|m| px >= m.x && px < m.x + m.w && py >= m.y && py < m.y + m.h)?;
                            let m = a.layout[i];
                            a.arr = Some(ArrDrag { idx: i, grab: (px - m.x, py - m.y), cur: (m.x, m.y), moved: false });
                            Some(())
                        });
                        if started.is_some() {
                            SetCapture(hwnd);
                        }
                    }
                    Some(Act::Page(i)) => goto(hwnd, i),
                    Some(Act::Flip(k, n, v)) => {
                        if sys::set_hkcu_dword(k, n, v) {
                            if k == PERSONALIZE {
                                // the app switch and the system switch move as one, and RustShell wears the same day or
                                // night: one switch, the whole machine in step -- the split that leaves an app dark on a
                                // light shell is exactly what this page exists to prevent
                                if n == "AppsUseLightTheme" || n == "SystemUsesLightTheme" {
                                    let sibling = if n == "AppsUseLightTheme" { "SystemUsesLightTheme" } else { "AppsUseLightTheme" };
                                    sys::set_hkcu_dword(k, sibling, v);
                                    sync_shell(v == 0);
                                    refresh_page(hwnd); // the sibling switch has to show its new side
                                }
                                sys::announce_theme();
                            } else if k == ext::INET {
                                ext::proxy_changed();
                            } else if k == SMOOTH_KEY {
                                sys::font_smoothing_changed();
                            }
                        }
                    }
                    Some(Act::Wifi(n)) => wifi_click(hwnd, n),
                    Some(Act::Adapter(name)) => {
                        if let Ok(mut e) = EXPANDED.lock() {
                            *e = if e.as_deref() == Some(name.as_str()) { None } else { Some(name) };
                        }
                        refresh_page(hwnd);
                    }
                    None => {}
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_RBUTTONUP => {
                wifi_menu(hwnd, (lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                0
            }
            WM_KEYDOWN => {
                match wp as u16 {
                    VK_ESCAPE | VK_UP | VK_DOWN | VK_RETURN if APP.with_borrow(|a| a.pick.is_some()) => {
                        // keys in an open list: arrows move, Enter chooses, Esc closes
                        let key = wp as u16;
                        let go = APP.with_borrow_mut(|a| {
                            let pk = a.pick.as_mut()?;
                            let n = pk.items.len();
                            match key {
                                VK_UP | VK_DOWN => {
                                    let h = pk.hover.map_or(0, |h| if key == VK_UP { h.saturating_sub(1) } else { (h + 1).min(n - 1) });
                                    pk.hover = Some(h);
                                    pk.top = pk.top.min(h).max((h + 1).saturating_sub(PICK_MAX));
                                    None
                                }
                                VK_RETURN => a.pick.take().and_then(|pk| pk.hover.map(|h| (pk.op, h))),
                                _ => {
                                    a.pick = None;
                                    None
                                }
                            }
                        });
                        if let Some((op, i)) = go {
                            choose(hwnd, op, i);
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                    VK_ESCAPE => {
                        if APP.with_borrow(|a| a.pending > 0) {
                            finish_confirm(hwnd, false);
                        } else if APP.with_borrow(|a| a.prompt.is_some()) {
                            close_prompt(hwnd);
                            InvalidateRect(hwnd, null(), 0);
                        } else {
                            DestroyWindow(hwnd);
                        }
                    }
                    VK_RETURN if APP.with_borrow(|a| a.pending > 0) => finish_confirm(hwnd, true),
                    k @ (VK_UP | VK_DOWN) => {
                        let to = APP.with_borrow(|a| if k == VK_UP { a.page.saturating_sub(1) } else { (a.page + 1).min(a.pages.len() - 1) });
                        goto(hwnd, to);
                        InvalidateRect(hwnd, null(), 0);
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
    if std::env::args().nth(1).as_deref() == Some("--nightlight") {
        return ext::night_helper(); // the colour filter's background process, see ext.rs
    }
    audio::init();
    unsafe {
        let (mut token, mut input): (usize, windows_sys::Win32::Graphics::GdiPlus::GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        windows_sys::Win32::Graphics::GdiPlus::GdiplusStartup(&mut token, &input, null_mut()); // for the smooth rounded shapes
        SetProcessDPIAware();
        let dpi = GetDpiForSystem() as i32;
        let start = std::env::args().nth(1).map_or(0, |a| page_for(&a));
        let (pg, lay) = (pages(), display::layout()); // read before the borrow: COM calls inside can run the window procedure
        APP.with_borrow_mut(|a| (a.pages, a.page, a.dpi, a.layout) = (pg, start, dpi, lay));
        refresh_fonts();
        let (inst, class) = (GetModuleHandleW(null()), wide("RustShellSettings"));
        let wc = WNDCLASSW { style: 0, lpfnWndProc: Some(proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: inst, hIcon: LoadIconW(inst, 1 as _), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置")).as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 940 * dpi / 96, 620 * dpi / 96, null_mut(), null_mut(), inst, null());
        frame(hwnd);
        // the client was measured by the system before WM_NCCALCSIZE had a say (see proc): ask for the frame to be worked
        // out again, which is what makes the window manager give up the caption strip the client now covers
        SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        MAIN.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        wifi::watch(hwnd);
        goto(hwnd, start); // reads the page fresh and starts what it needs (a Wi-Fi scan, the Bluetooth lists)
        SetTimer(hwnd, 2, 4000, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_state_follows_value_and_default() {
        assert!(is_on(Some(0), 0, 1)); // dark theme: value 0 is "on"
        assert!(!is_on(Some(1), 0, 1));
        assert!(!is_on(None, 0, 1)); // no value: light theme
        assert!(!is_on(None, 1, 0)); // accent on title bars is off by default
    }

    #[test]
    fn rows_are_hit_by_position() {
        assert_eq!(row_at(10, 76, 52, 3), None); // above the first row
        assert_eq!(row_at(76, 76, 52, 3), Some(0));
        assert_eq!(row_at(76 + 52 * 2 + 51, 76, 52, 3), Some(2));
        assert_eq!(row_at(76 + 52 * 3, 76, 52, 3), None); // below the last row
    }

    #[test]
    fn short_pages_do_not_scroll_and_long_ones_stop_at_the_end() {
        assert_eq!(max_scroll(3, 620), 0);
        assert_eq!(max_scroll(20, 620), ROWS_TOP + ROW_H * 20 + 24 - 620);
    }

    #[test]
    fn every_page_has_its_keys() {
        assert_eq!(pages().len(), PAGE_KEYS.len());
        assert_eq!(page_for("ms-settings:network-status"), 3);
    }

    #[test]
    fn the_arrangement_picture_maps_both_ways_and_keeps_displays_inside() {
        let mons = [display::Mon { x: 0, y: 0, w: 1920, h: 1080, primary: true }, display::Mon { x: 1920, y: 0, w: 1280, h: 1024, primary: false }];
        let bx = RECT { left: 100, top: 20, right: 500, bottom: 180 };
        let m = arr_map(&mons, bx);
        let (x0, y0) = m.dev(0, 0);
        let (x1, y1) = m.dev(3200, 1080);
        assert!(x0 >= bx.left && y0 >= bx.top && x1 <= bx.right && y1 <= bx.bottom);
        let (bx2, by2) = m.dev(1920, 500);
        assert!((m.desk(bx2, by2).0 - 1920).abs() <= 8 && (m.desk(bx2, by2).1 - 500).abs() <= 8); // round trip within a few pixels
    }

    #[test]
    fn slider_maps_position_to_whole_percent() {
        assert_eq!(slider_value(100, 100, 300), 0.0);
        assert_eq!(slider_value(200, 100, 300), 0.5);
        assert_eq!(slider_value(900, 100, 300), 1.0); // dragged past the end
        assert_eq!(slider_value(-5, 100, 300), 0.0);
    }

    #[test]
    fn names_and_pages() {
        assert_eq!(os_name("Windows 10 Pro", 26100), "Windows 11 Pro");
        assert_eq!(os_name("Windows 10 Pro", 19045), "Windows 10 Pro");
        assert_eq!(gb(16 << 30), "16.0 GB");
        assert_eq!((page_for("ms-settings:about"), page_for("more"), page_for("ms-settings:display"), page_for("")), (9, 0, 0, 0));
        assert_eq!((page_for("ms-settings:sound"), page_for("ms-settings:personalization-colors")), (1, 7));
        assert_eq!((page_for("bluetooth"), page_for("apps"), page_for("update"), page_for("network")), (BT_PAGE, APPS_PAGE, WU_PAGE, NET_PAGE));
        assert_eq!((page_for("ms-settings:powersleep"), page_for("ms-settings:storagesense")), (2, 2));
    }
}
