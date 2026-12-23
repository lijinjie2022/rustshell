// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Update checks shared by the Settings window's About page and by the bar's periodic prompt.
//!
//! Two files in %ProgramData%\RustShell, both plain text so any of the programs can read and write them:
//! * `update-check.txt`: how often to look — `off`, `1h`, `2h`, `6h`, `12h`, `1d` (the default) or `1w`;
//! * `update-latest.txt`: what the last look found — `v0.12.0 <unix seconds>`, or `- <unix seconds>` for a failed look.
//!
//! A look asks GitHub for the newest release's tag (`api.github.com`, no signature check: this only decides whether to
//! tell the user, nothing is installed). The install itself stays with the launcher's `autoupdate`, whose signed
//! manifest is what may replace a file: the manual button only runs the scheduled task that already does that as SYSTEM,
//! so no UAC prompt is needed and nothing is ever installed from an unchecked source.
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// The intervals the Settings window offers, in its order: the key written to the file and its length in seconds.
pub const INTERVALS: [(&str, u64); 7] = [("off", 0), ("1h", 3600), ("2h", 7200), ("6h", 21600), ("12h", 43200), ("1d", 86400), ("1w", 604800)];
pub const DEFAULT_INTERVAL: usize = 5; // 1d
const API: &str = "https://api.github.com/repos/lijinjie2022/rustshell/releases/latest";
/// `api.github.com` does not always answer from mainland China; the same proxy the launcher uses for its assets
/// (`src/update/mod.rs`) mirrors the API too.
const MIRROR: &str = "https://gh-proxy.com/";
const TASK: &str = "RustShell-update";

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
    let tag = curl(API).and_then(|body| tag_of(&body))?;
    let f = cache_file().ok_or("no %ProgramData%")?;
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&f, format!("{tag} {}", now()));
    Ok(tag)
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

/// `"tag_name": "v0.12.0"` out of GitHub's answer, without a JSON parser.
fn tag_of(body: &str) -> Result<String, String> {
    let at = body.find("\"tag_name\"").ok_or("no tag_name in the answer")?;
    let rest = &body[at + 10..];
    let open = rest.find('"').ok_or("no tag_name value")?;
    let rest = &rest[open + 1..];
    let close = rest.find('"').ok_or("no tag_name value")?;
    let v = rest[..close].trim();
    parts(v).ok_or_else(|| format!("unexpected tag {v}"))?;
    Ok(v.to_string())
}

/// The API answer, from GitHub or from a mirror of it: this only decides whether to tell the user about a release, so
/// either source will do. The install itself never trusts an unsiged answer (see the module comment).
fn curl(url: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let exe = PathBuf::from(std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\curl.exe");
    let direct = url.to_string();
    let mirrored = format!("{MIRROR}{url}");
    let mut err = String::new();
    for u in [&direct, &mirrored] {
        let out = Command::new(&exe)
            .args(["-fsSL", "--connect-timeout", "10", "--retry", "1", "--max-time", "25", "-H", "Accept: application/vnd.github+json", u])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash behind the bar
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        if out.status.success() {
            return String::from_utf8(out.stdout).map_err(|e| e.to_string());
        }
        err = format!("{}: {}", exe.display(), out.status);
    }
    Err(err)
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
    fn tag_is_read() {
        assert_eq!(tag_of(r#"{"url":"x","tag_name":"v0.12.0","name":"RustShell"}"#).unwrap(), "v0.12.0");
        assert!(tag_of("{}").is_err());
    }
}
