// rs-shell              run as the user's shell: wallpaper, Run keys + Startup folders, topbar (restarted when it dies),
//                       explorer.exe as the fallback shell if topbar keeps dying
// rs-shell --enable     make it THIS user's shell (HKCU Winlogon\Shell; other users and the system are untouched)
// rs-shell --disable    back to the normal shell (deletes that one value)
// rs-shell --dry-run    print what it would start, change nothing
// rs-shell --ensure     write the logon wiring again when it is missing: HKCU\Software\rs-shell\ReplaceExplorer = 1 and the
//                       rs-overlay task (this exe, --overlay). Does nothing while rust-explorer.exe is not next to it.
// rs-shell --overlay    run NEXT TO explorer.exe (it stays the shell): topbar + desktop + keep the bar alive. Started at logon by the "rs-overlay" scheduled task (HKCU Run as the fallback).
// Put it next to topbar.exe. Recovery from a black screen: Ctrl+Alt+Del -> Task Manager -> run explorer.exe,
// then `rs-shell --disable`; or sign in as another admin and run `reg delete` on the key printed by --enable.
// Also: starts `rust-explorer.exe --desktop` (desktop icons), Win+D = show desktop / bring the windows back (rustshell-common),
// Win+E = file manager (rust-explorer.exe if next to us). Put rust-explorer.exe next to rs-shell.exe.
// shortcuts: Win+D only minimizes ordinary top-level windows (no per-monitor / virtual-desktop logic),
// Run/Startup entries are started through `cmd /c start` (no RunOnce, no startup-delay rules, no disabled-list in
// StartupApproved), topbar's "open" still shells out to explorer.exe for /select; upgrade when those matter.
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command, ptr, thread, time::{Duration, Instant}};
use windows_sys::{core::BOOL, Win32::{Foundation::{HWND, LPARAM, RECT}, UI::{Input::KeyboardAndMouse::{MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, VK_HOME}, WindowsAndMessaging::*}}};
use rustshell_common::reg;

const WINLOGON: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const TASK: &str = "rs-overlay";
const NO_WINDOW: u32 = 0x0800_0000;

/// A Command with null std handles. After FreeConsole() the shell has no valid ones, and spawn() inheriting
/// them fails with "The handle is invalid" (this broke every start the first time).
fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    c
}

fn reg(args: &[&str]) -> Option<String> {
    let o = Command::new("reg").args(args).creation_flags(NO_WINDOW).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

type Values = [(String, u32, Vec<u8>)];

/// (value name, command) pairs of a Run key's values (`reg::values`); empty commands are left out.
fn parse_run_named(vals: &Values) -> Vec<(String, String)> {
    vals.iter().filter_map(|(n, ty, b)| Some((n.clone(), reg::text(*ty, b)?.trim().to_string())).filter(|(_, v)| !v.is_empty())).collect()
}

/// Names (lowercase) the user turned off in Task Manager's Startup tab: under StartupApproved each entry is a
/// REG_BINARY whose first byte is even when enabled (02, 06) and odd when disabled (03, 07). Explorer skips those.
fn parse_disabled(vals: &Values) -> std::collections::HashSet<String> {
    vals.iter().filter(|(_, ty, b)| *ty == 3 && b.first().is_some_and(|f| f & 1 == 1)).map(|(n, _, _)| n.to_lowercase()).collect()
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// The exe a Run command line points at, %VARS% expanded; None when it is not an .exe we can tell apart (scripts, URIs).
fn exe_path(cmd: &str) -> Option<String> {
    let mut c = cmd.trim().to_string();
    while let Some(a) = c.find('%') {
        let b = c[a + 1..].find('%')?;
        let val = std::env::var(&c[a + 1..a + 1 + b]).ok()?;
        c = format!("{}{}{}", &c[..a], val, &c[a + b + 2..]);
    }
    let path = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?.to_string(),
        None => c[..c.to_lowercase().find(".exe")? + 4].to_string(),
    };
    path.to_lowercase().ends_with(".exe").then_some(path)
}

/// A Run/Startup line as `cmd /c start ""` needs it: the exe quoted on its own, the arguments as they came.
///
/// Windows itself copes with an unquoted path that has spaces ("C:\Program Files\X\X.exe" starts fine from a Run key),
/// but `start` does not: it cuts at the first space and brings up "Windows cannot find 'C:\Program'". These keys are the
/// user's, not ours, and plenty of installers still write them unquoted (OneDrive, DingTalk, 360 on this machine did), so
/// the line is quoted here rather than asking every one of them to be fixed.
fn start_command(line: &str) -> String {
    let t = line.trim();
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(q) = rest.find('"') {
            let (exe, args) = (&rest[..q], rest[q + 1..].trim());
            return if args.is_empty() { format!("\"{exe}\"") } else { format!("\"{exe}\" {args}") };
        }
        return t.to_string();
    }
    match exe_path(t) {
        // the remainder already begins with the space before the first argument
        Some(p) if t.len() > p.len() => format!("\"{p}\"{}", &t[p.len()..]),
        Some(p) => format!("\"{p}\""),
        None => t.to_string(),
    }
}

/// Everything the shell should start at logon (commands for `cmd /c start ""`).
fn autostart() -> Vec<String> {
    let mut v = vec![];
    let off = |key: String| parse_disabled(&reg::values(&key));
    // each Run key with the StartupApproved list Task Manager keeps for it; 32-bit programs register under WOW6432Node
    let runs = [
        (r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run", format!(r"HKLM\{APPROVED}\Run")),
        (r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", format!(r"HKLM\{APPROVED}\Run32")),
        (r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", format!(r"HKCU\{APPROVED}\Run")),
    ];
    for (key, approved) in runs {
        let disabled = off(approved);
        v.extend(parse_run_named(&reg::values(key)).into_iter().filter(|(n, _)| !disabled.contains(&n.to_lowercase())).map(|(_, c)| c));
    }
    let dirs = [
        (std::env::var("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")), format!(r"HKCU\{APPROVED}\StartupFolder")),
        (std::env::var("ProgramData").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp")), format!(r"HKLM\{APPROVED}\StartupFolder")),
    ];
    for (d, approved) in dirs {
        let Ok(d) = d else { continue };
        let disabled = off(approved); // Startup folder items are listed by file name
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "desktop.ini" || disabled.contains(&name) { continue; }
            v.push(format!("\"{}\"", e.path().display()));
        }
    }
    // the same program in the 64- and 32-bit keys starts once
    let mut seen = std::collections::HashSet::new();
    v.retain(|c| seen.insert(c.to_lowercase()));
    v.retain(|c| !c.to_lowercase().contains("rs-shell")); // never start ourselves twice
    // topbar's own helper (reshell) is started from our folder below, not from the Run entry that points into Program Files
    v.retain(|c| !c.to_lowercase().contains(r"\topbar\"));
    // a Run entry whose exe is gone is skipped silently by explorer; `cmd /c start` would pop an error dialog (Rave did)
    v.retain(|c| exe_path(c).is_none_or(|p| std::path::Path::new(&p).exists()));
    v
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn dir() -> PathBuf { std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).unwrap_or_default() }

/// An exe next to us, else the one the topbar plugin installed (the rust-explorer plugin keeps only its own files in its folder).
fn find_exe(name: &str) -> PathBuf {
    let own = dir().join(name);
    if own.exists() { return own; }
    PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join("topbar").join(name)
}

fn bar_up() -> bool { unsafe { !FindWindowW(wide("topbar").as_ptr(), std::ptr::null()).is_null() } }

/// The rust-explorer desktop (class "Progman" so Wallpaper Engine finds it, title "rs-desktop").
fn desk_up() -> bool { unsafe { !FindWindowW(wide("Progman").as_ptr(), wide("rs-desktop").as_ptr()).is_null() } }

/// Ends the bar or the desktop. The bar gets `WM_CLOSE` first (that is how it quits, and it may have something to save);
/// the desktop does not, because its own `WM_CLOSE` handler opens the power menu instead of closing (rust-explorer's
/// `desk()` case), so it is ended straight away. Either way the process is gone when this returns.
fn end_window(class: &str, title: Option<&str>, graceful: bool) {
    let t = title.map(wide);
    let h = unsafe { FindWindowW(wide(class).as_ptr(), t.as_ref().map_or(ptr::null(), |w| w.as_ptr())) };
    if h.is_null() {
        return;
    }
    if graceful {
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            if unsafe { IsWindow(h) } == 0 {
                return;
            }
        }
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    if pid != 0 {
        log(&format!("restart: ending {class} pid {pid}"));
        rustshell_common::proc::kill(pid);
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            if unsafe { IsWindow(h) } == 0 {
                return;
            }
        }
    }
}

/// The mods' host (`rs-launcher.exe`, one per session): it owns every mod window, and the dock pins, `--show` and
/// `rs-mod-show.exe` all talk to it. Nothing watches it — its own logon task starts it — so a restart ends it here and
/// starts it again, or the mods (the calculator with them) stay on the build they were started from.
fn launcher_exe() -> PathBuf {
    PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join(r"rs-search\rs-launcher.exe")
}

fn end_launcher() {
    for pid in rustshell_common::proc::pids("rs-launcher.exe") {
        log(&format!("restart: ending rs-launcher pid {pid}"));
        rustshell_common::proc::kill(pid);
    }
    // TerminateProcess is asynchronous, and a second copy would start next to the dying one
    for _ in 0..20 {
        if rustshell_common::proc::pids("rs-launcher.exe").is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Started the way its logon task starts it: this process is never elevated (the `rs-overlay` task registers RunLevel
/// Limited), so a plain spawn hands the mods the user's own rights — the same ones the task would.
fn start_launcher() {
    let exe = launcher_exe();
    if !exe.exists() {
        return; // the search component is not installed: nothing to restart
    }
    log(&format!("restart: rs-launcher spawn -> {:?}", quiet(&exe).spawn().map(|_| ())));
}

/// Puts the bar, the desktop and the mods' host onto the files the updater installed: all three were replaced, none was
/// restarted. The bar asks for this after it notices a new release on disk, and Settings › About has a row for it;
/// `restart-shell.txt` is how the request arrives here (see `updatecheck`), because a window cannot end itself and then
/// start itself.
fn restart_shell() {
    log("restart: bar, desktop and mods onto the installed files");
    end_window("topbar", None, true);
    end_window("Progman", Some("rs-desktop"), false);
    end_launcher(); // the mod windows go with it; they are reopened from the dock
    // A new window takes a moment to appear, and rs-shell's own watchdog counts a missing desktop too: waiting here, on
    // the only thread that would restart either of them, is what keeps the restart from turning into a second copy.
    for _ in 0..50 {
        if bar_up() && desk_up() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if !bar_up() {
        log(&format!("restart: topbar spawn -> {:?}", quiet(find_exe("topbar.exe")).spawn().map(|_| ())));
    }
    let desktop = dir().join("rust-explorer.exe");
    if desktop.exists() && !desk_up() {
        log(&format!("restart: desktop spawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ())));
    }
    start_launcher();
    for _ in 0..50 {
        if bar_up() && desk_up() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    log(&format!("restart: still missing (bar {}, desktop {})", bar_up(), desk_up()));
}

/// True when a request was taken and carried out. Callers that can be left with nothing else to do (a copy that gave the
/// session back to Explorer) still have to ask, or Settings' "Restart RustShell" would write a file nobody reads.
fn poll_restart() -> bool {
    if rustshell_common::updatecheck::take_restart_request() {
        restart_shell();
        true
    } else {
        false
    }
}

/// `--restart-shell`: serve one pending restart request and exit. Started by the bar (or Settings) when no shell copy is
/// running to serve `restart-shell.txt` itself — on an install that wires only the bar, "Restart RustShell" used to leave
/// the request lying there and the user had to start rs-shell.exe by hand. Waits a little for the request to land, in
/// case it is started just before the writer got there.
fn serve_restart() {
    log("restart-shell: started");
    for _ in 0..20 {
        if rustshell_common::updatecheck::take_restart_request() {
            log("restart-shell: serving a pending request");
            restart_shell();
            return;
        }
        thread::sleep(Duration::from_millis(300));
    }
    log("restart-shell: no request to serve");
}

/// Explorer is not the shell, so the dialogs it normally places (Windows' "How do you want to open this file?" chooser,
/// Properties, ...) can be created at (0,0) or off the monitor and get clipped (#191). Pull a shown top-level window back
/// inside its monitor when it sticks out. Small windows only, so a maximized or full-screen one is never touched.
unsafe fn keep_inside(h: HWND) {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL};
    unsafe {
        if h.is_null() || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || IsZoomed(h) != 0 { return; }
        if GetAncestor(h, GA_ROOT) != h { return; } // top-level only: a child's rectangle is relative to its parent
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top { return; }
        // not on any monitor at all = parked there on purpose; a tool or no-activate window (bars, popups sliding in) is no dialog
        if MonitorFromWindow(h, MONITOR_DEFAULTTONULL).is_null() { return; }
        if GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 { return; }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 { return; }
        let a = mi.rcWork;
        if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { return; } // bigger than the screen: not a stray dialog
        let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
        let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
        if (x, y) != (r.left, r.top) {
            SetWindowPos(h, ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Keeps stray dialogs on screen for sessions without Explorer. A WinEvent hook, not a poll: nothing runs until a window
/// shows, and only that window is looked at. Installed on its own thread, which pumps the messages the hook needs.
fn watch_stray_windows() {
    use windows_sys::Win32::UI::Accessibility::SetWinEventHook;
    unsafe extern "system" fn on_show(_hook: *mut std::ffi::c_void, _event: u32, h: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
        if id_object == OBJID_WINDOW && id_child == CHILDID_SELF as i32 { unsafe { keep_inside(h) }; }
    }
    thread::spawn(|| unsafe {
        SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, ptr::null_mut(), Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 { TranslateMessage(&m); DispatchMessageW(&m); }
    });
}

/// A minimized window left on screen (or minimized before the hide setting was applied) shows as a caption stub on
/// the desktop: park it where Windows itself parks hidden minimized windows.
unsafe extern "system" fn park(h: HWND, _: LPARAM) -> BOOL {
    unsafe {
        if IsWindowVisible(h) != 0 && IsIconic(h) != 0 {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            if r.left > -30000 { SetWindowPos(h, ptr::null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
        }
        1
    }
}

/// HKCU\Control Panel\Desktop\WallPaper through the registry API: `reg query` prints in the OEM code page, which garbled
/// non-ASCII paths (a Cyrillic user name), and REG_EXPAND_SZ came back unexpanded.
/// Shell mode only: without explorer's transcoder the system desktop paints only BMP. Next to Explorer (`--overlay`) the
/// system wallpaper is never touched: Explorer shows the original itself.
fn set_wallpaper() {
    let Some(path) = rustshell_common::wallpaper::bmp(false) else { return };
    unsafe { SystemParametersInfoW(0x14, 0, wide(&path.to_string_lossy()).as_ptr() as _, 0) }; // SPI_SETDESKWALLPAPER
}

/// Appends a line to %LOCALAPPDATA%\rs-shell\log.txt: a shell has no console, so this is the only way to see what it did.
fn log(msg: &str) {
    use std::io::Write;
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join("rs-shell");
    let _ = std::fs::create_dir_all(&dir);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("log.txt")) { let _ = writeln!(f, "[{t}] {msg}"); }
}

fn run_shell() {
    unsafe { windows_sys::Win32::System::Console::FreeConsole() };
    log("start");
    start_app_runtime();
    watch_stray_windows(); // Explorer is gone here: keep its dialogs (the "open this file" chooser) on screen (#191)
    // without explorer a minimized window is drawn as a little caption stub on the desktop (apps started with
    // --minimized left grey rectangles over the icons): hide them, the bar lists the windows anyway
    let mut mm = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, iWidth: 0, iHorzGap: 0, iVertGap: 0, iArrange: ARW_HIDE as i32 };
    unsafe { SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as _, 0) };
    // the desktop is blank without explorer: repaint the user's wallpaper (again below, once the session has settled)
    thread::spawn(set_wallpaper); // the first conversion takes a second or two; do not hold up autostart
    let list = autostart();
    log(&format!("autostart: {} entries", list.len()));
    for c in list {
        let r = quiet("cmd").raw_arg(format!("/c start \"\" {}", start_command(&c))).creation_flags(NO_WINDOW).spawn();
        log(&format!("start {c} -> {:?}", r.map(|_| ())));
    }
    thread::sleep(Duration::from_secs(4)); // topbar may already have been started by its own Run entry
    set_wallpaper();
    // no bar yet (its logon task is gone in user mode): start it and its hotkey helper from our folder, with our normal rights
    if !bar_up() { log(&format!("topbar spawn -> {:?}", quiet(find_exe("topbar.exe")).spawn().map(|_| ()))); }
    let hotkeys = find_exe("reshell.exe"); // lives in topbar's folder, not ours
    if hotkeys.exists() { log(&format!("reshell spawn -> {:?}", quiet(&hotkeys).spawn().map(|_| ()))); }
    let desktop = dir().join("rust-explorer.exe");
    // the rust-explorer desktop: class "Progman" (so Wallpaper Engine finds it), title "rs-desktop" (explorer's is "Program Manager")
    let desktop_up = || unsafe { !FindWindowW(wide("Progman").as_ptr(), wide("rs-desktop").as_ptr()).is_null() };
    log(&format!("desktop exe {} exists={} up={}", desktop.display(), desktop.exists(), desktop_up()));
    if desktop.exists() && !desktop_up() { log(&format!("desktop spawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ()))); }
    // the supervisor runs on its own thread; this one owns the hotkeys (RegisterHotKey needs the thread's message loop)
    thread::spawn(supervise);
    hotkey_loop();
}

/// Win+D (show desktop), Win+M / Win+Shift+M (minimize all / restore), Win+Home (minimize the others) and Win+E (file
/// manager) for sessions where Explorer is not the shell. Never returns.
fn hotkey_loop() {
    unsafe {
        RegisterHotKey(ptr::null_mut(), 1, MOD_WIN | MOD_NOREPEAT, 'D' as u32);
        RegisterHotKey(ptr::null_mut(), 2, MOD_WIN | MOD_NOREPEAT, 'E' as u32);
        RegisterHotKey(ptr::null_mut(), 3, MOD_WIN | MOD_NOREPEAT, 'M' as u32);
        RegisterHotKey(ptr::null_mut(), 4, MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, 'M' as u32);
        RegisterHotKey(ptr::null_mut(), 5, MOD_WIN | MOD_NOREPEAT, VK_HOME as u32);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
            match (m.message == WM_HOTKEY).then_some(m.wParam) {
                Some(1) => rustshell_common::desktop::toggle(),
                Some(2) => { let fm = dir().join("rust-explorer.exe"); let _ = quiet(if fm.exists() { fm } else { "explorer.exe".into() }).spawn(); }
                Some(3) => rustshell_common::desktop::minimize_all(),
                Some(4) => rustshell_common::desktop::restore_all(),
                Some(5) => rustshell_common::desktop::minimize_others(),
                _ => {}
            }
        }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `%LOCALAPPDATA%\rs-shell\gave-up.txt`: when we last handed the session back to Explorer because the bar would not stay
/// up. A copy started again in the next few minutes reads it and stays out of the bar's way instead of starting another
/// round of the same fight — Windows and the rs-overlay task both start us again, and "give up" that is undone by the
/// next start is not giving up at all.
const GIVE_UP_SECS: u64 = 300;

fn gave_up_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"rs-shell\gave-up.txt"))
}

fn gave_up_recently() -> bool {
    gave_up_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .is_some_and(|t| now_secs().saturating_sub(t) < GIVE_UP_SECS)
}

fn mark_gave_up() {
    if let Some(f) = gave_up_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, now_secs().to_string());
    }
}

fn clear_gave_up() {
    if let Some(f) = gave_up_file() {
        let _ = std::fs::remove_file(f);
    }
}

/// `rs-shell --ensure`: write the logon wiring again when it is missing.
///
/// A reinstall or an "update all" replaces the exes, but `HKCU\...\ReplaceExplorer` and the `rs-overlay` task are
/// written only by the rust-explorer install. On a machine where the task had been removed (that is how a restart loop
/// gets broken by hand), the next logon therefore came up with the stock Windows desktop until rs-shell was started by
/// hand — and `--overlay` hands the desktop over only while that value is 1. Idempotent: it writes what is missing and
/// nothing else, and does nothing at all while rust-explorer is not installed (then Explorer's desktop is the right one).
fn ensure() {
    let sh = dir().join("rs-shell.exe");
    if !dir().join("rust-explorer.exe").exists() {
        log("ensure: rust-explorer is not installed, the desktop stays explorer's");
        return;
    }
    const SWITCH: &str = r"HKCU\Software\rs-shell";
    if reg::get_dword(SWITCH, "ReplaceExplorer") != Some(1) {
        log(&format!("ensure: ReplaceExplorer = 1 -> {}", reg::set_dword(SWITCH, "ReplaceExplorer", 1)));
    }
    // The task is ours only while it starts this exe with --overlay: one left over from an older layout (or a hand-made
    // "start it at logon" entry) would start something else or nothing.
    let ours = Command::new("schtasks")
        .args(["/query", "/tn", TASK, "/xml"])
        .creation_flags(NO_WINDOW)
        .output()
        .is_ok_and(|o| {
            let x = String::from_utf8_lossy(&o.stdout).to_lowercase();
            o.status.success() && x.contains(&sh.display().to_string().to_lowercase()) && x.contains("--overlay")
        });
    if !ours {
        // The definition the rust-explorer install writes: this user, at logon, never elevated.
        let task = format!(
            "$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name; \
             Register-ScheduledTask -TaskName {TASK} -Force -Action (New-ScheduledTaskAction -Execute '{}' -Argument '--overlay') \
             -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) \
             -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Limited) \
             -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)) | Out-Null",
            sh.display()
        );
        let ok = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &task])
            .creation_flags(NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success());
        log(&format!("ensure: rs-overlay task written -> {ok}"));
        const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if ok {
            let _ = quiet("reg").args(["delete", RUN, "/v", TASK, "/f"]).status();
        } else {
            // the fallback the install uses when the task cannot be registered: it starts later, but it starts
            let _ = quiet("reg").args(["add", RUN, "/v", TASK, "/t", "REG_SZ", "/d", &format!("\"{}\" --overlay", sh.display()), "/f"]).status();
        }
    }
    // a build that kept dying left a cool-down behind: the wiring repaired now must not be muted by it
    clear_gave_up();
    log("ensure: logon wiring checked");
}

/// Keeps topbar alive; if it will not stay up, hands the session to explorer.exe and ends the shell.
fn supervise() {
    if gave_up_recently() {
        // the bar was given up a moment ago: anything that starts us again waits the cool-down out, then tries once more
        log(&format!("supervise: gave up less than {GIVE_UP_SECS} s ago, waiting it out"));
        while gave_up_recently() {
            thread::sleep(Duration::from_secs(5));
        }
        clear_gave_up();
        log("supervise: cool-down over, watching the bar again");
    }
    let (mut starts, mut since, mut misses, mut stable) = (0, Instant::now(), 0, 0);
    loop {
        poll_restart();
        unsafe { EnumWindows(Some(park), 0) };
        if bar_up() { misses = 0; } else { misses += 1; }
        stable = if bar_up() { stable + 1 } else { 0 };
        if stable == 30 {
            clear_gave_up(); // a bar that stays up is the proof the earlier give-up is over
        }
        if misses >= 6 { // ~6 s: the loop ticks every second now
            if since.elapsed() > Duration::from_secs(120) { (starts, since) = (0, Instant::now()); }
            starts += 1;
            if starts > 3 || quiet(find_exe("topbar.exe")).spawn().is_err() {
                // topbar will not stay up: hand the session to explorer so the user is never left with nothing
                mark_gave_up();
                let _ = quiet(find_exe("topbar.exe")).arg("--restore").creation_flags(NO_WINDOW).status();
                let _ = quiet("explorer.exe").spawn();
                std::process::exit(0);
            }
            misses = 0;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// `rs-shell --overlay`: runs next to explorer.exe, which stays the real shell (Win+D / Win+E / wallpaper / Run keys are
/// its job). Starts topbar and the rust-explorer desktop on top of it and keeps the bar alive. Started from the user's
/// Run key, so it can live in a folder the user owns (Windows stopped starting our own shell at logon).
/// The rust-explorer plugin's "replace Explorer" switch (HKCU\Software\rs-shell\ReplaceExplorer = 1).
fn replace_on() -> bool {
    rustshell_common::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1)
}

/// Ends the Explorer that runs as the shell (started without arguments). Folder windows (started with a path) and the COM
/// host (`/factory ... -Embedding`) are other explorer.exe processes and keep running.
fn kill_shell_explorer() {
    rustshell_common::proc::kill_shell_explorers();
    log("explorer shell stopped");
}

/// True once Explorer has begun this session's Run keys and Startup folder (older builds only: 26300 writes no markers).
/// Kept for `--dry-run`, which reports it.
fn startup_run() -> bool {
    let mut sid = 0;
    unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut sid) };
    let k = format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}");
    // read in place: this runs every 3 s during logon (it started two reg.exe processes each time)
    ["RunStuffHasBeenRun", "StartupHasBeenRun"].iter().all(|n| rustshell_common::reg::exists(&format!(r"{k}\{n}"), None))
}

/// What Explorer's autostart should leave running: the exe names (lowercase) of the entries we can recognise, and how many
/// we cannot (Startup folder shortcuts, scripts, URIs).
fn expected_autostart(list: &[String]) -> (Vec<String>, usize) {
    let exes: Vec<String> = list
        .iter()
        .filter_map(|c| {
            // Squirrel apps (Discord, Slack...) autostart as `Update.exe --processStart "App.exe"`: Update.exe quits at once,
            // the app is what keeps running
            let lc = c.to_lowercase();
            if let Some(i) = lc.find("--processstart") {
                let app = c[i + "--processstart".len()..].trim_start().trim_start_matches('"');
                return app.split(['"', ' ']).next().filter(|a| a.to_lowercase().ends_with(".exe")).map(str::to_lowercase);
            }
            exe_path(c).and_then(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_lowercase()))
        })
        .collect();
    let untracked = list.len() - exes.len();
    (exes, untracked)
}

/// The expected exes that are not running yet.
fn missing_autostart<'a>(expected: &'a [String], running: &[(u32, String)]) -> Vec<&'a str> {
    expected.iter().filter(|e| !running.iter().any(|(_, n)| n.eq_ignore_ascii_case(e))).map(String::as_str).collect()
}

/// Explorer may go as soon as our bar and desktop are up: its autostart pass is not what the session waits for any more (#207:
/// waiting for it left the system's desktop on screen for 90 s at every logon, because newer builds write no markers). The
/// programs it would have started are started by `start_autostart` instead, so nothing depends on Explorer finishing.

/// Store apps (Calculator) need the immersive shell services Explorer hosted: without them activation fails with "Class not
/// registered" or a hidden window (#242). ShellAppRuntime provides them without an Explorer shell. Once, after Explorer is gone.
fn start_app_runtime() {
    if unsafe { !GetShellWindow().is_null() } { return; }
    let Some(root) = std::env::var_os("SystemRoot") else { return };
    let runtime = PathBuf::from(root).join(r"System32\ShellAppRuntime.exe");
    if !runtime.exists() || rustshell_common::proc::list().iter().any(|(_, n)| n.eq_ignore_ascii_case("ShellAppRuntime.exe")) { return; }
    log(&format!("ShellAppRuntime spawn -> {:?}", quiet(runtime).spawn().map(|p| p.id())));
}

/// Gives the user Explorer back (with a normal, not elevated, token: the shell must never run elevated).
fn start_shell_explorer() {
    let r = rustshell_common::proc::start_shell_explorer();
    log(&format!("explorer shell started -> {:?}", r.map(|_| ())));
}

fn overlay() {
    unsafe { windows_sys::Win32::System::Console::FreeConsole() };
    let replace = replace_on();
    log(&format!("overlay start (replace explorer: {replace})"));
    if replace { watch_stray_windows(); } // Explorer is ended below: keep its dialogs on screen (#191)
    let wp = thread::spawn(|| rustshell_common::wallpaper::bmp(false)); // the BMP the desktop window paints; the system wallpaper stays Explorer's
    if !bar_up() { log(&format!("topbar spawn -> {:?}", quiet(find_exe("topbar.exe")).spawn().map(|_| ()))); }
    // Win+I / Win+E / Win+D live in reshell: its Run entry may be missing (another account's HKCU), and without it Explorer's own Win+I
    // fails once the shell is gone. A second copy exits at once (one hook per session).
    let hk = find_exe("reshell.exe");
    if hk.exists() { log(&format!("reshell spawn -> {:?}", quiet(&hk).spawn().map(|_| ()))); }
    let _ = wp.join(); // the BMP conversion (only on a fresh install or a new wallpaper) finishes before the desktop paints it
    let desktop = dir().join("rust-explorer.exe");
    let up = || unsafe { !FindWindowW(wide("Progman").as_ptr(), wide("rs-desktop").as_ptr()).is_null() };
    if desktop.exists() && !up() { log(&format!("desktop spawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ()))); }
    if replace {
        // Explorer is being replaced: this thread watches, the main one owns Win+D / Win+E
        thread::spawn(move || overlay_watch(replace, desktop, up));
        hotkey_loop();
    } else {
        overlay_watch(replace, desktop, up);
    }
}

/// How long the overlay keeps looking for the system's shell to replace: at logon Explorer is started by the session manager
/// within a second or two of the logon task, so a minute is generous. After that the copy was restarted mid-session.
const ADOPT_WAIT: Duration = Duration::from_secs(60);

/// Starts the user's Run keys and Startup folder ourselves, skipping the programs that are already running (Explorer may have
/// started one or two before it went). Once Explorer is replaced this is our job anyway, and doing it here is what lets the
/// system's shell go at once instead of leaving the user looking at Explorer's desktop for a minute and a half.
fn start_autostart() {
    let list = autostart();
    let (expected, _) = expected_autostart(&list);
    let missing: Vec<String> = missing_autostart(&expected, &rustshell_common::proc::list()).into_iter().map(str::to_string).collect();
    log(&format!("autostart: {} entries, {} not running yet", list.len(), missing.len()));
    for c in &list {
        let exe = exe_path(c).and_then(|p| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_lowercase()));
        if exe.is_some_and(|e| !missing.contains(&e)) {
            continue; // Explorer got there first: a second copy would be a duplicate
        }
        let r = quiet("cmd").raw_arg(format!("/c start \"\" {}", start_command(&c))).creation_flags(NO_WINDOW).spawn();
        log(&format!("start {c} -> {:?}", r.map(|_| ())));
    }
}

/// Keeps topbar and the desktop alive. With `replace` it also ends the shell Explorer as soon as both are up, and gives it back
/// (so the user is never left without a shell) if the bar will not stay up.
fn overlay_watch(replace: bool, desktop: PathBuf, up: impl Fn() -> bool) {
    let (mut starts, mut misses, mut dmiss, mut stable, mut killed, mut runtime) = (0, 0, 0, 0, false, false);
    // A bar that would not stay up left a cool-down behind: leave it alone. The loop still runs, though: this is the only
    // thread that serves `restart-shell.txt`, and Settings' "Restart RustShell" is how the user gets out of that state.
    let mut given_up = gave_up_recently();
    if given_up {
        log(&format!("overlay: gave up less than {GIVE_UP_SECS} s ago, leaving the bar alone"));
    }
    let mut began = Instant::now();
    loop {
        if poll_restart() {
            // the bar, the desktop and the mods are on the installed files now. A copy that had given up takes the
            // session over again, the way a logon does: cooldown cleared, adoption restarted.
            if given_up {
                clear_gave_up();
                given_up = false;
                killed = false;
                began = Instant::now();
                log("overlay: a restart was asked for, watching the bar again");
            }
            (starts, misses, dmiss, stable) = (0, 0, 0, 0);
            continue;
        }
        if given_up {
            thread::sleep(Duration::from_secs(3));
            continue;
        }
        // a second between looks until the system's shell is gone (#207: Explorer's desktop showed for 90 s at every logon),
        // then the old, calm pace
        let quick = !killed && began.elapsed() < ADOPT_WAIT;
        thread::sleep(Duration::from_secs(if quick { 1 } else { 3 }));
        if replace && !killed {
            // both our surfaces must be on screen before the system's one goes away
            stable = if bar_up() && up() { stable + 1 } else { 0 };
            let shells = rustshell_common::proc::shell_explorers();
            if stable >= 3 && !shells.is_empty() {
                log(&format!("replacing explorer after {} s", began.elapsed().as_secs()));
                kill_shell_explorer();
                rustshell_common::proc::kill_folder_windows(); // the previous session's folder windows came back with it
                start_autostart(); // Explorer never got to them: they are ours now
                killed = true;
            } else if began.elapsed() >= ADOPT_WAIT {
                // no system shell turned up: this copy was restarted mid-session, or an earlier one already ended Explorer.
                // Its Run keys and Startup folder are not ours to start again — the programs the user closed stay closed.
                log("no system shell to replace: autostart left alone");
                killed = true;
            }
        }
        // once Explorer's shell window is really gone (TerminateProcess is asynchronous), also when an earlier rs-shell ended it
        if replace && !runtime && unsafe { GetShellWindow().is_null() } {
            start_app_runtime();
            runtime = true;
        }
        // after we ended Explorer, a shell Explorer is back only because Settings needs it (common/src/settings.rs ends our
        // desktop for that and brings it back when Settings closes): a desktop raised under it leaves Store apps cloaked
        // asked only when the desktop is missing: a process snapshot plus a PEB read per explorer.exe every 3 s was for nothing
        // the marker first: Settings sets it before it ends our desktop, so the gap until Explorer shows up is covered too
        // Only the marker counts. A shell Explorer turning up on its own (Windows restarts the shell when ours dies) is not a
        // lend: treating it as one left the desktop black and icon-less after a restart, since the respawn was skipped for good.
        let lent = || rustshell_common::settings::explorer_lent();
        dmiss = if desktop.exists() && !up() && !lent() { dmiss + 1 } else { 0 };
        if dmiss >= 2 { log(&format!("desktop respawn -> {:?}", quiet(&desktop).arg("--desktop").spawn().map(|_| ()))); dmiss = 0; }
        if bar_up() { misses = 0; continue; }
        misses += 1;
        if misses < 2 { continue; }
        starts += 1;
        if starts > 3 || quiet(find_exe("topbar.exe")).spawn().is_err() {
            // the bar will not stay up: give the system's taskbar (and, if we ended it, Explorer) back and stop supervising.
            // Not a `return`: the loop stays, so a restart request can still reach `restart_shell` and re-arm the shell.
            let _ = quiet(find_exe("topbar.exe")).arg("--restore").creation_flags(NO_WINDOW).status();
            if replace { start_shell_explorer(); }
            mark_gave_up();
            log("overlay: topbar keeps dying, system shell restored");
            given_up = true;
            (starts, misses, dmiss) = (0, 0, 0);
            continue;
        }
        misses = 0;
    }
}

/// Windows will not start a shell from a folder the user can write to (a boot from %LOCALAPPDATA% fell back to explorer),
/// so the copy in Program Files is only a loader: it runs the real rs-shell from %LOCALAPPDATA%\plugin-launcher\bin, which
/// can be updated without admin. true = the user-folder shell took over (the loader must not run the shell logic as well).
/// A missing copy or one that dies within 3 s (it started nothing yet) leaves false: the loader then does the job itself.
fn bootstrap() -> bool {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return false };
    let real = PathBuf::from(base).join(r"plugin-launcher\bin\rs-shell.exe");
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).ok();
    let age = |p: &PathBuf| p.metadata().and_then(|m| m.modified()).ok();
    // an older user copy is a leftover (nothing writes there any more): the installed shell runs itself
    if !real.exists() || real.canonicalize().ok() == me || age(&real) < std::env::current_exe().ok().as_ref().and_then(age) {
        return false;
    }
    let t = Instant::now();
    match quiet(&real).spawn() {
        Ok(mut child) => {
            log(&format!("loader: started {}", real.display()));
            let _ = child.wait();
            t.elapsed() > Duration::from_secs(3)
        }
        Err(e) => {
            log(&format!("loader: cannot start {}: {e}", real.display()));
            false
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let code = match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => { if !bootstrap() { run_shell(); } 0 }
        ["--overlay"] => { overlay(); 0 }
        ["--dry-run"] => {
            println!("wallpaper: {:?}", reg::get_text(r"HKCU\Control Panel\Desktop", "WallPaper"));
            autostart().iter().for_each(|c| println!("autostart: {c}"));
            println!("topbar: {} ({})", find_exe("topbar.exe").display(), if find_exe("topbar.exe").exists() { "found" } else { "MISSING" });
            println!("explorer ran this session's autostart: {}", startup_run());
            0
        }
        ["--ensure"] => { ensure(); 0 }
        ["--restart-shell"] => { serve_restart(); 0 }
        ["--enable"] => {
            let exe = std::env::current_exe().unwrap_or_default();
            if !find_exe("topbar.exe").exists() {
                eprintln!("refusing: topbar.exe is not next to {} (no bar = no way to launch anything)", exe.display());
                1
            } else if reg(&["add", WINLOGON, "/v", "Shell", "/t", "REG_SZ", "/d", &format!("\"{}\"", exe.display()), "/f"]).is_some() {
                println!("done: you get rs-shell instead of explorer at the next sign-in.\nundo: rs-shell --disable   (or: reg delete \"{WINLOGON}\" /v Shell /f)");
                0
            } else { eprintln!("reg add failed"); 1 }
        }
        ["--disable"] => {
            // deleting a value that is not there is fine too
            let _ = reg(&["delete", WINLOGON, "/v", "Shell", "/f"]);
            println!("done: normal shell at the next sign-in");
            0
        }
        _ => { eprintln!("usage: rs-shell [--ensure | --enable | --disable | --dry-run | --restart-shell]"); 2 }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::exe_path;
    #[test]
    fn watches_the_autostart_exes() {
        let list = [r#""C:\a b\Steam.exe" -silent"#.to_string(), r"C:\d\y.exe /background".to_string(), r#""C:\Users\u\Startup\x.lnk""#.to_string()];
        let (exes, untracked) = super::expected_autostart(&list);
        assert_eq!((exes.clone(), untracked), (vec!["steam.exe".to_string(), "y.exe".to_string()], 1));
        let running = [(1, "STEAM.EXE".to_string()), (2, "explorer.exe".to_string())];
        assert_eq!(super::missing_autostart(&exes, &running), ["y.exe"]);
        assert!(super::missing_autostart(&exes, &[(1, "steam.exe".into()), (3, "y.exe".into())]).is_empty());
        // Squirrel: the app it starts, not Update.exe
        let sq = [r#"C:\Users\u\AppData\Local\Discord\Update.exe --processStart Discord.exe"#.to_string(), r#""C:\S\Update.exe" --processStart "slack.exe" --process-start-args "--startup""#.to_string()];
        assert_eq!(super::expected_autostart(&sq).0, ["discord.exe", "slack.exe"]);
    }
    #[test]
    fn finds_the_exe_in_run_commands() {
        assert_eq!(exe_path(r#""C:\a b\x.exe" --hidden"#).as_deref(), Some(r"C:\a b\x.exe"));
        assert_eq!(exe_path(r"C:\d\y.exe /background").as_deref(), Some(r"C:\d\y.exe"));
        assert_eq!(exe_path("script.bat"), None);
        assert!(exe_path(r"%windir%\system32\z.exe").unwrap().to_lowercase().ends_with(r"system32\z.exe"));
    }
    #[test]
    fn quotes_an_unquoted_run_line() {
        // `start` cuts at the first space: "C:\Program Files\..." becomes "C:\Program" and Windows says it cannot find it
        assert_eq!(super::start_command(r"C:\Program Files\X\X.exe"), r#""C:\Program Files\X\X.exe""#);
        assert_eq!(super::start_command(r"C:\Program Files\X\X.exe /silent"), r#""C:\Program Files\X\X.exe" /silent"#);
        assert_eq!(super::start_command(r#"  D:\Tencent\DingDing\DingtalkLauncher.exe /autorun  "#), r#""D:\Tencent\DingDing\DingtalkLauncher.exe" /autorun"#);
        // already quoted: left as it came
        assert_eq!(super::start_command(r#""C:\a b\y.exe" --x"#), r#""C:\a b\y.exe" --x"#);
        // not an exe we can tell apart: untouched, as before
        assert_eq!(super::start_command("script.vbs /run"), "script.vbs /run");
    }
    #[test]
    fn reads_run_values() {
        let sz = |n: &str, ty: u32, s: &str| (n.to_string(), ty, s.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
        let vals = [sz("Foo", 1, "foo.exe --x"), sz("Bar", 2, "%APPDATA%\\bar.exe"), sz("Empty", 1, " "), ("Bin".into(), 3, vec![1, 2])];
        let named = super::parse_run_named(&vals);
        assert_eq!(named.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["foo.exe --x", "%APPDATA%\\bar.exe"]);
        assert_eq!(super::parse_run_named(&[sz("Steam Client", 1, "\"C:\\s\\steam.exe\" -silent")]), [("Steam Client".to_string(), "\"C:\\s\\steam.exe\" -silent".to_string())]);
    }
    #[test]
    fn reads_task_managers_disabled_entries() {
        let b = |n: &str, d: &[u8]| (n.to_string(), 3u32, d.to_vec());
        let out = [b("Discord", &[3, 0, 0, 0, 0x6A]), b("OneDrive", &[2, 0, 0, 0]), b("Spotify Web", &[7, 0, 0, 0, 0xFF]), b("Odd", &[6]), b("Junk", &[]), ("Sz".into(), 1, vec![3, 0])];
        let off = super::parse_disabled(&out);
        assert!(off.contains("discord") && off.contains("spotify web"));
        assert!(!off.contains("onedrive") && !off.contains("odd") && !off.contains("junk"));
    }
}

