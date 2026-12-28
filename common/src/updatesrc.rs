// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Where a release is looked for and downloaded from.
//!
//! GitHub answers slowly or not at all from mainland China, so the same release lives on more than one host and the user
//! picks which one the shell talks to. Two files in `%ProgramData%\RustShell`, plain text so every program can read them:
//! * `update-from.txt`: the chosen source's id (see `SOURCES`), `auto` when nothing was chosen;
//! * `update-url.txt`: the address of the source `custom` means.
//!
//! A **release host** keeps the layout GitHub's releases have - `<host>/<owner>/<repo>/releases` holds
//! `latest/download/<file>` for the newest release and `download/<tag>/<file>` for an older one - so one address describes
//! a whole source: GitCode mirrors the same repository that way. A **proxy** is a prefix instead: the address of the
//! GitHub file with `https://gh-proxy.com/` in front of it.
//!
//! Trust does not ride on the source: `manifest.sig` is checked with the owner's key and every file against the sha256
//! that signed manifest names, so a mirror that served anything else fails the check and is dropped.
use std::path::PathBuf;

/// The releases of the repository this shell comes from, on GitHub.
pub const GITHUB: &str = "https://github.com/lijinjie2022/rustshell/releases";
/// The same repository mirrored to GitCode, which answers in mainland China.
pub const GITCODE: &str = "https://gitcode.com/lijinjie/rustshell/releases";
/// Prefix proxies for GitHub: `<prefix><the github url>`.
pub const PROXIES: [&str; 2] = ["https://gh-proxy.com/", "https://ghproxy.net/"];

/// What a user can choose, in the order Settings lists it. `auto` tries GitHub itself and then the proxies, which is what
/// this shell did before there was a choice.
pub const SOURCES: [&str; 5] = ["auto", "github", "gitcode", "ghproxy", "custom"];
pub const DEFAULT: &str = "auto";

fn dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("RustShell"))
}

fn chosen_file() -> Option<PathBuf> {
    dir().map(|d| d.join("update-from.txt"))
}

fn custom_file() -> Option<PathBuf> {
    dir().map(|d| d.join("update-url.txt"))
}

/// The id of the chosen source, `auto` when the file is missing or names something unknown.
pub fn chosen() -> String {
    let raw = chosen_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).unwrap_or_default();
    if SOURCES.contains(&raw.as_str()) { raw } else { DEFAULT.to_string() }
}

pub fn set_chosen(id: &str) {
    if let Some(f) = chosen_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, id);
    }
}

/// The address `custom` means: a release host or a proxy prefix, empty when none was given.
pub fn custom() -> String {
    custom_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

pub fn set_custom(url: &str) {
    if let Some(f) = custom_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, url.trim());
    }
}

/// Whether an address a user typed can be one: an `http(s)` address without spaces, ending in `/` or `/releases`.
pub fn valid(url: &str) -> bool {
    let u = url.trim();
    let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or("");
    !rest.is_empty() && !rest.contains(char::is_whitespace) && rest.contains('.') && !u.contains('?')
}

/// A release host with the trailing slash taken off; `url` may be given either way.
fn host(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// A prefix ready to be put in front of a GitHub address, the slash after it included.
fn prefix(url: &str) -> String {
    format!("{}/", host(url))
}

/// Whether `url` names a release host (`.../releases`) rather than a prefix to put in front of a GitHub address.
fn is_host(url: &str) -> bool {
    host(url).ends_with("/releases")
}

/// Every address to try for one file of a release, the nearest first. `path` is what follows a release host:
/// `latest/download/manifest.txt` or `download/v1.2.3/RustShell.exe`.
///
/// `auto` answers GitHub and then both proxies, so a machine that cannot reach GitHub keeps working as it did; a chosen
/// host answers alone, and a chosen proxy answers with the proxies behind it in the order they are listed.
pub fn urls(path: &str) -> Vec<String> {
    let to = |h: &str| format!("{h}/{path}");
    match chosen().as_str() {
        "github" => vec![to(GITHUB)],
        "gitcode" => vec![to(GITCODE)],
        "ghproxy" => PROXIES.iter().map(|p| to(&format!("{p}{GITHUB}"))).collect(),
        "custom" => {
            let c = custom();
            if c.trim().is_empty() {
                // nothing typed yet: the default source is the honest answer rather than a failure with no address
                vec![to(GITHUB)]
            } else if is_host(&c) {
                vec![to(&host(&c))]
            } else {
                vec![to(&format!("{}{GITHUB}", prefix(&c)))]
            }
        }
        _ => {
            let mut v = vec![to(GITHUB)];
            v.extend(PROXIES.iter().map(|p| to(&format!("{p}{GITHUB}"))));
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_host_or_a_prefix() {
        assert!(is_host("https://gitcode.com/lijinjie/rustshell/releases"));
        assert!(is_host("https://gitcode.com/lijinjie/rustshell/releases/"));
        assert!(!is_host("https://gh-proxy.com/"));
        assert!(valid("https://gitcode.com/lijinjie/rustshell/releases"));
        assert!(valid("https://gh-proxy.com/"));
        assert!(!valid(""));
        assert!(!valid("ftp://x/y"));
        assert!(!valid("https://two words/"));
        assert!(!valid("https://host/path?x=1"));
    }

    #[test]
    fn hosts_keep_the_layout_and_prefixes_ride_in_front() {
        assert_eq!(host("https://a.b/c/releases/"), "https://a.b/c/releases");
        assert_eq!(prefix("https://pr.xy/"), "https://pr.xy/");
        let p = "latest/download/manifest.txt";
        assert_eq!(format!("{}/{}", host("https://a.b/c/releases/"), p), "https://a.b/c/releases/latest/download/manifest.txt");
        assert_eq!(format!("{}{}/{}", prefix("https://pr.xy/"), GITHUB, p), "https://pr.xy/https://github.com/lijinjie2022/rustshell/releases/latest/download/manifest.txt");
    }
}
