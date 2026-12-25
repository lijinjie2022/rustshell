//! Mods: small text files in %APPDATA%\RustShell\mods\*.txt that add hotkeys, search-card commands and programs to start
//! at logon. The mod store (in the search card, type `mods`) lists `mods/index.txt` of the GitHub repository and installs
//! a mod by downloading its file into that folder; anyone can add a mod with a pull request.
//!
//! ```text
//! # Quick terminal
//! hotkey Win+Shift+T = wt.exe
//! command Restart Wi-Fi = netsh interface set interface "Wi-Fi" disable
//! startup Clipboard tool = ditto.exe
//! ```
//!
//! rs-launcher reads them (with the user's own rights, never elevated) each time the card opens.
use std::path::PathBuf;

#[derive(Debug, PartialEq, Clone)]
pub enum Mod {
    /// RegisterHotKey modifiers (MOD_ALT 1, MOD_CONTROL 2, MOD_SHIFT 4, MOD_WIN 8), virtual key, command line.
    Hotkey { mods: u32, vk: u32, cmd: String },
    Command { name: String, cmd: String },
    /// Started once when the search card starts (at logon), and right after the mod is installed.
    Startup { name: String, cmd: String },
}

pub fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"RustShell\mods"))
}

/// Every mod line of every file, files in name order. Bad lines are skipped.
pub fn load() -> Vec<Mod> {
    let Some(d) = dir() else { return vec![] };
    let mut files: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))).collect();
    files.sort();
    files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).flat_map(|t| parse(&t)).collect()
}

pub fn parse(text: &str) -> Vec<Mod> {
    text.lines().filter_map(line).collect()
}

fn line(l: &str) -> Option<Mod> {
    let l = l.trim().trim_start_matches('\u{FEFF}');
    let (kind, rest) = l.split_once(char::is_whitespace)?;
    let (what, cmd) = rest.split_once('=')?;
    let (what, cmd) = (what.trim(), cmd.trim());
    if cmd.is_empty() || what.is_empty() {
        return None;
    }
    match kind.to_ascii_lowercase().as_str() {
        "hotkey" => combo(what).map(|(mods, vk)| Mod::Hotkey { mods, vk, cmd: cmd.into() }),
        "command" => Some(Mod::Command { name: what.into(), cmd: cmd.into() }),
        "startup" => Some(Mod::Startup { name: what.into(), cmd: cmd.into() }),
        _ => None,
    }
}

/// "Win+Shift+T" → (MOD_WIN | MOD_SHIFT, 'T'). At least one modifier: a bare key would be taken from every app.
pub fn combo(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut vk) = (0, None);
    for p in s.split('+').map(str::trim) {
        match p.to_ascii_lowercase().as_str() {
            "win" => mods |= 8,
            "ctrl" | "control" => mods |= 2,
            "alt" => mods |= 1,
            "shift" => mods |= 4,
            k if vk.is_none() => vk = Some(key(k)?),
            _ => return None,
        }
    }
    (mods != 0).then_some(())?;
    Some((mods, vk?))
}

fn key(k: &str) -> Option<u32> {
    let b = k.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    Some(match k {
        "space" => 0x20,
        "enter" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "home" => 0x24,
        "end" => 0x23,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        _ => return None,
    })
}

// ---------- the store ----------

/// Where the store reads the catalog and the mod files: the repository's `mods/` folder on main.
pub const STORE: &str = "https://raw.githubusercontent.com/lijinjie2022/rustshell/main/mods/";
pub const HOWTO: &str = "https://github.com/lijinjie2022/rustshell/blob/main/mods/README.md";

/// One line of `mods/index.txt`: `file.txt | Name | What it does | Author` (author optional).
#[derive(Debug, PartialEq, Clone, Default)]
pub struct Entry {
    pub file: String,
    pub name: String,
    pub desc: String,
    pub author: String,
}

pub fn parse_index(text: &str) -> Vec<Entry> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let mut p = l.splitn(4, '|').map(str::trim);
            let (file, name, desc, author) = (p.next()?, p.next()?, p.next().unwrap_or(""), p.next().unwrap_or(""));
            (safe_file(file) && !name.is_empty()).then(|| Entry { file: file.into(), name: name.into(), desc: desc.into(), author: author.into() })
        })
        .collect()
}

/// A plain `name.txt` (command mod) or `name.rhai` (script mod): the file name from the catalog becomes a path, so no
/// folders, no `..`.
pub fn safe_file(f: &str) -> bool {
    f.strip_suffix(".txt").or_else(|| f.strip_suffix(".rhai")).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

/// A text file over HTTPS with the curl.exe that ships with Windows 10 1803+ (no window, 8 s at most: a slow network
/// must not hold the store for longer than a user waits).
pub fn fetch(url: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let curl = PathBuf::from(std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\curl.exe");
    let o = std::process::Command::new(curl)
        .args(["-fsSL", "--connect-timeout", "4", "--max-time", "8", "--proto", "=https", url])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Several files of the store at once: one curl after another is one round trip of waiting after another, and the store
/// needs three files before it can draw anything.
pub fn fetch_all(names: &[&str]) -> Vec<Option<String>> {
    let urls: Vec<String> = names.iter().map(|n| format!("{STORE}{n}")).collect();
    std::thread::scope(|s| {
        let h: Vec<_> = urls.iter().map(|u| s.spawn(|| fetch(u))).collect();
        h.into_iter().map(|x| x.join().unwrap_or(None)).collect()
    })
}

/// A copy of the store's folder shipped beside the exe (`<exe dir>\mods`): the store falls back to it when GitHub cannot
/// be reached, so an offline or freshly installed copy still has a catalog and can install.
pub fn local_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|d| d.join("mods"))
}

/// One file shipped beside the exe.
pub fn local(name: &str) -> Option<String> {
    std::fs::read_to_string(local_dir()?.join(name)).ok()
}

/// One file of the store: the repository's copy when it downloads, else the one shipped beside the exe.
pub fn read(name: &str) -> Option<String> {
    fetch(&format!("{STORE}{name}")).or_else(|| local(name))
}

/// The catalog: the repository's list plus every mod shipped beside the exe that the list does not carry yet — a build can
/// ship a mod before the repository has it, and an offline install still gets a store.
pub fn merge_catalog(remote: Option<&str>) -> Option<Vec<Entry>> {
    let shipped = local("index.txt");
    let mut v = remote.or(shipped.as_deref()).map(parse_index)?;
    for e in parse_index(shipped.as_deref().unwrap_or_default()) {
        if !v.iter().any(|x| x.file.eq_ignore_ascii_case(&e.file)) {
            v.push(e);
        }
    }
    Some(v)
}

pub fn catalog() -> Option<Vec<Entry>> {
    merge_catalog(read("index.txt").as_deref())
}

/// The catalog with no network at all: what the window can draw the moment it opens.
pub fn catalog_shipped() -> Option<Vec<Entry>> {
    let v = merge_catalog(None)?;
    (!v.is_empty()).then_some(v)
}

pub fn installed(file: &str) -> bool {
    safe_file(file) && dir().is_some_and(|d| d.join(file).is_file())
}

/// Saves a downloaded mod. A command mod is refused when it has no line a mod can use (a 404 page, a typo); a script mod
/// is checked by the caller (it compiles it) before this.
pub fn install(file: &str, text: &str) -> Result<Vec<Mod>, String> {
    let mods = parse(text);
    if !safe_file(file) || (mods.is_empty() && !file.ends_with(".rhai")) {
        return Err(format!("{file}: not a mod"));
    }
    let d = dir().ok_or("no APPDATA")?;
    std::fs::create_dir_all(&d).and_then(|_| std::fs::write(d.join(file), text)).map_err(|e| e.to_string())?;
    Ok(mods)
}

pub fn remove(file: &str) -> Result<(), String> {
    let d = dir().filter(|_| safe_file(file)).ok_or("bad name")?;
    std::fs::remove_file(d.join(file)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines() {
        let m = parse("# comment\nhotkey Win+Shift+T = wt.exe\ncommand Restart Wi-Fi = netsh a = b\nhotkey T = x\nbogus line\ncommand = x\nstartup Tool = t.exe\n");
        assert_eq!(
            m,
            vec![
                Mod::Hotkey { mods: 12, vk: b'T' as u32, cmd: "wt.exe".into() },
                Mod::Command { name: "Restart Wi-Fi".into(), cmd: "netsh a = b".into() },
                Mod::Startup { name: "Tool".into(), cmd: "t.exe".into() },
            ]
        );
    }

    #[test]
    fn index_lines() {
        let e = parse_index("# file | name | what\nterminal.txt | Terminal | Win+Shift+T | Lemxy\n../x.txt | Bad | x\nnet.txt|Net\nnoname.txt |\n");
        let ent = |f: &str, n: &str, d: &str, a: &str| Entry { file: f.into(), name: n.into(), desc: d.into(), author: a.into() };
        assert_eq!(e, vec![ent("terminal.txt", "Terminal", "Win+Shift+T", "Lemxy"), ent("net.txt", "Net", "", "")]);
        assert!(!safe_file("a/b.txt") && !safe_file(".txt") && !safe_file("a.exe"));
        assert!(safe_file("date-stamp.rhai") && !safe_file(".rhai"));
    }

    /// The repository's catalog: every mod file is listed, every listed file exists and is a real mod (checked on every PR).
    #[test]
    fn repo_catalog_matches_files() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mods");
        let idx = parse_index(&std::fs::read_to_string(d.join("index.txt")).unwrap());
        let mut files: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| (n.ends_with(".txt") || n.ends_with(".rhai")) && n != "index.txt" && n != "verified.txt").collect();
        files.sort();
        let mut listed: Vec<String> = idx.iter().map(|e| e.file.clone()).collect();
        listed.sort();
        assert_eq!(files, listed, "mods/index.txt must list exactly the mod files");
        for f in files.iter().filter(|f| f.ends_with(".txt")) {
            assert!(!parse(&std::fs::read_to_string(d.join(&f)).unwrap()).is_empty(), "{f} has no hotkey / command / startup line");
        }
    }

    #[test]
    fn combos() {
        assert_eq!(combo("Ctrl+Alt+F5"), Some((3, 0x74)));
        assert_eq!(combo("win+space"), Some((8, 0x20)));
        assert_eq!(combo("Win+A+B"), None);
        assert_eq!(combo("Q"), None);
    }
}
