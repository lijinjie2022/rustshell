// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Update checks shared by the Settings window's About page and by the bar's periodic prompt.
//!
//! Two files in %ProgramData%\RustShell, both plain text so any of the programs can read and write them:
//! * `update-check.txt`: how often to look — `off`, `1h`, `2h`, `6h`, `12h`, `1d` (the default) or `1w`;
//! * `update-latest.txt`: what the last look found — `v0.12.0 <unix seconds>`, or `- <unix seconds>` for a failed look.
//!
//! A look reads the newest release's `manifest.txt` from the source the user chose (`updatesrc`) and takes the `version`
//! line from it (`api.github.com` used to be asked instead, which needs GitHub itself - a mirror that hosts releases and
//! nothing else could not be used). No signature check here: this only decides whether to tell the user, nothing is
//! installed. The install itself stays with the launcher's `autoupdate`, whose signed manifest is what may replace a file:
//! the manual button only runs the scheduled task that already does that as SYSTEM, so no UAC prompt is needed and nothing
//! is ever installed from an unchecked source.
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// The intervals the Settings window offers, in its order: the key written to the file and its length in seconds.
pub const INTERVALS: [(&str, u64); 7] = [("off", 0), ("1h", 3600), ("2h", 7200), ("6h", 21600), ("12h", 43200), ("1d", 86400), ("1w", 604800)];
pub const DEFAULT_INTERVAL: usize = 5; // 1d
const TASK: &str = "RustShell-update";
/// The file a release host keeps for the newest release; the addresses that serve it come from `updatesrc` (GitHub and
/// GitCode spell "newest" differently).
const MANIFEST: &str = "manifest.txt";


fn dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell"))
}

fn interval_file() -> Option<PathBuf> {
    dir().map(|d| d.join("update-check.txt"))
}

fn cache_file() -> Option<PathBuf> {
    dir().map(|d| d.join("update-latest.txt"))
}

/// The chosen interval, as an index into `INTERVALS` (`DEFAULT_INTERVAL` when nothing was chosen yet).
pub fn interval() -> usize {
    let key = interval_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).unwrap_or_default();
    INTERVALS.iter().position(|(k, _)| *k == key).unwrap_or(DEFAULT_INTERVAL)
}

pub fn set_interval(i: usize) {
    if let Some(f) = interval_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, INTERVALS[i.min(INTERVALS.len() - 1)].0);
    }
}

/// Seconds between looks; 0 turns the periodic look off.
pub fn interval_secs() -> u64 {
    INTERVALS[interval()].1
}

/// The release that is installed here: `C:\Program Files\RustShell\version.txt`, which the auto-updater writes.
pub fn installed() -> Option<String> {
    let pf = std::env::var_os("ProgramFiles")?;
    let s = std::fs::read_to_string(PathBuf::from(pf).join(r"RustShell\version.txt")).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// `v1.2.3` -> (1, 2, 3).
pub fn parts(v: &str) -> Option<(u32, u32, u32)> {
    let v = v.strip_prefix('v').unwrap_or(v);
    let mut it = v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

/// `a` is a later release than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    match (parts(a), parts(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The last look: `Some(version)` (or `None` inside it when the look failed) and when it was made.
pub fn cached() -> Option<(Option<String>, u64)> {
    let s = std::fs::read_to_string(cache_file()?).ok()?;
    let mut it = s.split_whitespace();
    let v = it.next()?;
    let t = it.next().and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    Some(((v != "-").then(|| v.to_string()), t))
}

/// Looks for a newer release (a few seconds over the network), records the answer and returns it.
pub fn check() -> Result<String, String> {
    let body = look()?;
    let tag = version_of(&body).ok_or("no version line in the manifest")?;
    let f = cache_file().ok_or("no %ProgramData%")?;
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&f, format!("{tag} {}", now()));
    Ok(tag)
}

/// `https://gitcode.com/…` -> `gitcode.com`: the bar that shows a failure is one line wide, so the host is what tells the
/// sources apart and the address would only push the reason out of sight.
fn host_of(url: &str) -> &str {
    url.split("//").nth(1).unwrap_or(url).split('/').next().unwrap_or(url)
}

/// The manifest of the newest release, from the first source that answers.
fn look() -> Result<String, String> {
    let mut errs = vec![];
    for url in crate::updatesrc::latest(MANIFEST) {
        match curl(&url) {
            Ok(body) => {
                if version_of(&body).is_some() {
                    return Ok(body);
                }
                // a release host with nothing released answers with its own web page instead of a 404
                errs.push(if body.trim_start().starts_with('<') {
                    format!("{}: no release file there (a web page came back)", host_of(&url))
                } else {
                    format!("{}: no version line in the manifest", host_of(&url))
                });
            }
            Err(e) => errs.push(e),
        }
    }
    Err(if errs.is_empty() { "no source to ask".into() } else { errs.join("; ") })
}

/// Remembers that a failed look happened, so the Settings window can say so instead of "never checked".
pub fn record_failure() {
    if let Some(f) = cache_file() {
        let _ = std::fs::write(&f, format!("- {}", now()));
    }
}

/// Runs the launcher's scheduled task: it updates as SYSTEM from the signed manifest, so no UAC prompt is needed.
pub fn apply() -> Result<(), String> {
    let r = Command::new("schtasks")
        .args(["/run", "/tn", TASK])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if r.success() { Ok(()) } else { Err(format!("schtasks /run /tn {TASK}: {r}")) }
}

// ---------- taking an installed release into use without a reboot ----------
//
// The updater replaces files, never processes: the bar and the desktop keep running the code they were started with
// until somebody starts them again. Rs-shell owns both (it is what starts and revives them), so a restart is asked for
// through a file rather than done by the program that wants it — a bar cannot end itself and then start itself.

fn restart_file() -> Option<PathBuf> {
    dir().map(|d| d.join("restart-shell.txt"))
}

/// Asks rs-shell to end and start the bar and the desktop, which is what puts the installed files to use.
pub fn request_restart() -> Result<(), String> {
    let f = restart_file().ok_or("no %ProgramData%")?;
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&f, now().to_string()).map_err(|e| format!("{}: {e}", f.display()))
}

/// True once for the shell that sees the request: the file goes away, so a later start does not restart again.
pub fn take_restart_request() -> bool {
    match restart_file() {
        Some(f) if f.exists() => {
            let _ = std::fs::remove_file(&f);
            true
        }
        _ => false,
    }
}

/// True while the request is still waiting on disk, i.e. no shell copy has served it. The shell looks every one to
/// three seconds, so "still there after a few seconds" means no shell copy is running in this session.
pub fn restart_pending() -> bool {
    restart_file().map(|f| f.exists()).unwrap_or(false)
}

/// The installed rs-shell.exe: its plugin's own folder first, then next to the caller, then the user copy a loader runs.
pub fn shell_exe() -> Option<PathBuf> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let mut c = vec![PathBuf::from(pf).join(r"rust-explorer\rs-shell.exe")];
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)) {
        c.push(d.join("rs-shell.exe"));
    }
    if let Some(b) = std::env::var_os("LOCALAPPDATA") {
        c.push(PathBuf::from(b).join(r"plugin-launcher\bin\rs-shell.exe"));
    }
    c.into_iter().find(|p| p.is_file())
}

/// Asks for a restart and makes sure somebody serves it. The running shell takes the file within a couple of seconds;
/// when nothing does — an install that wires only the bar, so no rs-shell is running this session, which is where
/// "Restart RustShell" used to do nothing at all — a copy is started for this one job with `--restart-shell`. That is the
/// path a user takes by hand (start rs-shell.exe and the update appears), done for them.
pub fn restart_shell() -> Result<(), String> {
    request_restart()?;
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !restart_pending() {
            return Ok(());
        }
    }
    let exe = shell_exe().ok_or_else(|| "rs-shell.exe not found".to_string())?;
    Command::new(&exe)
        .arg("--restart-shell")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", exe.display()))
}

// ---------- what the updater is doing, for the Settings window to show while it runs ----------
//
// The launcher's `autoupdate` writes `update-progress.txt` after every step: `stage name bytes total seconds`. The stage
// is `check` (reading the manifest), `get` (one file downloading: bytes of total, 0 when the size is unknown), `swap`
// (putting the downloaded files in place) or `done` / `fail`. Settings reads it twice a second; a file older than a few
// minutes belongs to a run that died and is ignored.

/// One line of `update-progress.txt`.
pub struct Progress {
    pub stage: String,
    pub name: String,
    pub bytes: u64,
    pub total: u64,
    pub at: u64,
}

fn progress_file() -> Option<PathBuf> {
    dir().map(|d| d.join("update-progress.txt"))
}

/// What the updater reported last, when it was recent enough to belong to a run that is still going.
pub fn progress() -> Option<Progress> {
    let s = std::fs::read_to_string(progress_file()?).ok()?;
    let mut it = s.split_whitespace();
    let stage = it.next()?.to_string();
    let name = it.next()?.replace('~', " ");
    let bytes = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let total = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let at = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    (now().saturating_sub(at) < 300).then_some(Progress { stage, name, bytes, total, at })
}

/// Writes one progress line (the launcher's side). A file name with spaces goes in with `~` for them.
pub fn set_progress(stage: &str, name: &str, bytes: u64, total: u64) {
    if let Some(f) = progress_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, format!("{stage} {} {bytes} {total} {}", name.replace(' ', "~"), now()));
    }
}

/// Takes the progress file away (the end of a run that reported `done` or `fail`).
pub fn clear_progress() {
    if let Some(f) = progress_file() {
        let _ = std::fs::remove_file(f);
    }
}

/// The `version v1.2.3` line of a release manifest, which is the first line after the `rustshell-manifest 1` header.
fn version_of(body: &str) -> Option<String> {
    let line = body.lines().find_map(|l| l.trim().strip_prefix("version "))?;
    let v = line.trim();
    parts(v)?;
    Some(v.to_string())
}

/// One source's manifest: this only decides whether to tell the user about a release, so any mirror will do. The install
/// itself never trusts an unsigned answer (see the module comment).
fn curl(url: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let exe = PathBuf::from(std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\curl.exe");
    let out = Command::new(&exe)
        .args(["-fsSL", "--connect-timeout", "10", "--retry", "1", "--max-time", "25", url])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash behind the bar
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    if out.status.success() {
        return String::from_utf8(out.stdout).map_err(|e| e.to_string());
    }
    let h = host_of(url);
    Err(match out.status.code() {
        Some(22) => format!("{h}: no such file in the release (404)"),
        Some(28) => format!("{h}: took too long"),
        Some(6) => format!("{h}: address does not resolve"),
        Some(7) => format!("{h}: cannot connect"),
        Some(c) => format!("{h}: curl {c}"),
        None => format!("{h}: stopped"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(newer("v0.12.0", "v0.11.3"));
        assert!(newer("v0.11.10", "v0.11.9"));
        assert!(!newer("v0.11.3", "v0.11.3"));
        assert!(!newer("v0.9.9", "v0.11.3"));
        assert!(!newer("nonsense", "v0.11.3"));
        assert_eq!(parts("v1.2.3"), Some((1, 2, 3)));
    }

    #[test]
    fn the_version_line_is_read() {
        let m = "rustshell-manifest 1\nversion v0.12.12\n03a0cf3e RustShell.exe\n";
        assert_eq!(version_of(m).as_deref(), Some("v0.12.12"));
        assert!(version_of("rustshell-manifest 1\n").is_none());
        assert!(version_of("version nonsense\n").is_none());
    }
}
