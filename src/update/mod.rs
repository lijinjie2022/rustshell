// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! Automatic updates without a UAC prompt: a scheduled task runs `RustShell.exe autoupdate` as SYSTEM at boot and once a day.
//! It reads the latest release's signed manifest (manifest.rs), downloads only the exes whose hash differs from the
//! installed copy, checks each against the manifest and swaps it in. Nothing new is installed and no setting is changed:
//! only files that are already in Program Files get replaced.
//!
//! A running exe cannot be overwritten but can be renamed: the old one becomes `<name>.exe.old` (deleted on the next run)
//! and the new one is used from the program's next start (sign-in, reboot, or when rs-shell restarts it).
use crate::*;
mod manifest;
mod swap;
use manifest::{sha256_hex, verify, ver};
use swap::swap_all;

/// The owner's ed25519 public key (`rustshell-sign keygen`). The private half never enters the repository.
const KEY: &str = include_str!("../../update-key.pub");
pub(crate) const BASE: &str = "https://github.com/lijinjie2022/rustshell/releases";
const TASK: &str = "RustShell-update";
/// The "Installed apps" entry: RustShell can be removed from Windows Settings even when the downloaded exe is gone (#178).
const ARP: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RustShell";

fn home() -> PathBuf {
    program_files().join("RustShell")
}

fn self_exe() -> PathBuf {
    home().join("RustShell.exe")
}

/// Where a released file lives once installed (debloat.exe in two places). Names are the ones in payload.txt.
fn targets(name: &str) -> Vec<PathBuf> {
    let pf = program_files();
    match name {
        "RustShell.exe" => vec![self_exe()],
        "rs.exe" | "rs-launcher.exe" | "rs-mod-show.exe" => vec![prog_dir().join(name)],
        "Task manager.exe" => vec![tm_dir().join("rtaskmgr-win32.exe")],
        "rs-du.exe" => vec![tm_dir().join(name)],
        "debloat.exe" => vec![tm_dir().join(name), db_dir().join(name)],
        "topbar.exe" | "reshell.exe" => vec![bar_dir().join(name)],
        "rust-explorer.exe" | "rs-shell.exe" => vec![rx_dir().join(name)],
        "wiztree.exe" | "photoview.exe" | "rust-settings.exe" | "purge.exe" => vec![pf.join(name.trim_end_matches(".exe")).join(name)],
        _ => vec![],
    }
}

/// curl.exe ships with Windows 10 1803+ and Windows 11 (schannel TLS, the system's certificates).
///
/// The file grows while curl writes it, and Settings shows a bar from that growth: `update-progress.txt` gets the bytes
/// written so far and the size the asset announced (a HEAD request; 0 when it does not say). The stage marks around the
/// run say what is happening, so the About page can name the step as well as the percentage.
fn fetch(url: &str, dst: &Path) -> Result<(), String> {
    use std::{thread, time::Duration};
    let curl = PathBuf::from(env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\curl.exe");
    let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // the two manifest files are small and part of "looking": no progress line for them
    let report = !(name.ends_with(".txt") || name.ends_with(".sig"));
    let mut urls: Vec<String> = vec![url.to_string()];
    urls.extend(MIRRORS.iter().map(|m| format!("{m}{url}")));
    // start where the last file came from: the next one does not sit out the same timeout again
    let start = source().min(urls.len() - 1);
    // the size for the bar: GitHub may not answer HEAD when its download would not arrive either
    let mut total = size_of_asset(&curl, url);
    if total == 0 {
        total = size_of_asset(&curl, &urls[start]);
    }
    let mut errs: Vec<String> = vec![];
    for i in (0..urls.len()).map(|i| (start + i) % urls.len()) {
        let _ = fs::remove_file(dst);
        let mut cmd = std::process::Command::new(&curl);
        // 180 s is a ceiling on one source, not on the run: a source that stalls keeps the task from ever finishing
        cmd.args(["-fsSL", "--connect-timeout", "12", "--speed-limit", "30000", "--speed-time", "20", "--retry", "1", "--max-time", "180", "-o", &dst.to_string_lossy(), &urls[i]]);
        cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if let Some(p) = proxy() {
            cmd.args(["--proxy", &p]);
        }
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", curl.display()))?;
        let mut last = u64::MAX;
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    if st.success() {
                        remember(i);
                        if report {
                            i18n::updatecheck::set_progress("get", &name, total, total);
                        }
                        return Ok(());
                    }
                    errs.push(format!("{}: {}", host_of(&urls[i]), why(st.code())));
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    errs.push(e.to_string());
                    break;
                }
            }
            let got = fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
            if report && got != last {
                last = got;
                i18n::updatecheck::set_progress("get", &name, got, total);
            }
            thread::sleep(Duration::from_millis(120));
        }
    }
    let _ = fs::remove_file(dst); // a half file must not be mistaken for the asset by a later step
    Err(errs.join("; "))
}

/// Where a release file can be had when GitHub itself does not deliver: `<mirror><the same url>`. In mainland China a
/// direct download of an 11 MB asset stalls after a few hundred kilobytes and then times out, which is what made
/// updates fail here. Trust does not ride on the source: `manifest.sig` is checked with the owner's key and every file
/// with the sha256 that signed manifest names, so a mirror that served anything else fails the check and is dropped.
const MIRRORS: [&str; 2] = ["https://gh-proxy.com/", "https://ghproxy.net/"];

/// The source that delivered last (0 = GitHub itself, then `MIRRORS`). Kept in `update-source.txt` so the daily run
/// starts where the previous one ended instead of sitting out the same connect timeout against a source that does not
/// answer here.
static SOURCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

fn source_file() -> PathBuf {
    program_data().join("RustShell").join("update-source.txt")
}

fn source() -> usize {
    use std::sync::atomic::Ordering;
    let i = SOURCE.load(Ordering::Relaxed);
    if i <= MIRRORS.len() {
        return i;
    }
    let saved = fs::read_to_string(source_file()).ok().and_then(|s| s.trim().parse::<usize>().ok()).filter(|i| *i <= MIRRORS.len()).unwrap_or(0);
    SOURCE.store(saved, Ordering::Relaxed);
    saved
}

fn remember(i: usize) {
    use std::sync::atomic::Ordering;
    if SOURCE.swap(i, Ordering::Relaxed) != i {
        let _ = fs::write(source_file(), i.to_string());
    }
}

/// `%ProgramData%\RustShell\update-proxy.txt`, one line like `http://127.0.0.1:7897`. The task runs as SYSTEM, which has
/// no proxy from anyone's settings, so a machine that only reaches GitHub through one writes it down here.
fn proxy() -> Option<String> {
    let s = fs::read_to_string(program_data().join("RustShell").join("update-proxy.txt")).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty() && !s.starts_with('#')).then_some(s)
}

/// `https://github.com/...` -> `github.com`: enough to tell the sources apart in a message.
fn host_of(url: &str) -> &str {
    url.split("//").nth(1).unwrap_or(url).split('/').next().unwrap_or(url)
}

/// curl's exit code as the reason a user can act on.
fn why(code: Option<i32>) -> String {
    let c = code.unwrap_or(-1);
    let s = match c {
        6 => tf!("хост не найден", "host not found", ja: "ホストが見つかりません", pt: "host não encontrado", zh: "域名解析失败"),
        7 | 35 | 56 => tf!("соединение сброшено", "connection reset", ja: "接続がリセットされました", pt: "conexão redefinida", zh: "连接被重置"),
        22 => tf!("нет такого файла в релизе", "no such file in the release", ja: "リリースにそのファイルがありません", pt: "arquivo não existe na versão", zh: "发行版里没有这个文件"),
        28 => tf!("тайм-аут", "timeout", ja: "タイムアウト", pt: "tempo esgotado", zh: "超时"),
        52 | 55 | 92 => tf!("сервер оборвал ответ", "server cut the reply", ja: "サーバーが応答を中断しました", pt: "o servidor cortou a resposta", zh: "服务器中断了响应"),
        _ => tf!("curl {c}", "curl {c}", ja: "curl {c}", pt: "curl {c}", zh: "curl {c}"),
    };
    s.to_string()
}

/// One line, at most 120 characters, for `update-progress.txt`.
fn short(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 120 { one } else { one.chars().take(117).collect::<String>() + "..." }
}

/// The `content-length` GitHub answers for `url` (the last one: a redirect has its own), or 0.
fn size_of_asset(curl: &Path, url: &str) -> u64 {
    let out = std::process::Command::new(curl)
        .args(["-fsSIL", "--connect-timeout", "8", "--max-time", "20", url])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(out) = out else { return 0 };
    String::from_utf8_lossy(&out.stdout).lines()
        .filter_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")).map(|(_, v)| v.trim().to_string()))
        .filter_map(|v| v.parse::<u64>().ok())
        .last()
        .unwrap_or(0)
}

/// Leftovers of earlier swaps whose program has exited since.
fn sweep() {
    let names = PAYLOAD.iter().map(|(n, _)| *n).chain(["RustShell.exe"]);
    let dirs: Vec<PathBuf> = names.flat_map(targets).filter_map(|t| t.parent().map(Path::to_path_buf)).collect();
    for d in dirs {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.contains(".exe.old") || n.ends_with(".exe.new") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// `autoupdate`: one check. Each file is on its own: a failed download leaves the others updated and itself as it was.
pub(crate) fn autoupdate() -> Result<String, String> {
    sweep();
    let work = home().join("update"); // under Program Files: a normal user cannot swap a file between check and copy
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    i18n::updatecheck::set_progress("check", "-", 0, 0); // what the Settings window shows while this runs
    let r = check(&work);
    let own = from_self(&work);
    let _ = fs::remove_dir_all(&work);
    match (&r, &own) {
        (Ok(_), Ok(_)) => i18n::updatecheck::set_progress("done", "-", 0, 0),
        // the reason rides in the name field, so the About page can show it instead of a bare "failed"
        (Err(e), _) | (_, Err(e)) => i18n::updatecheck::set_progress("fail", &short(e), 0, 0),
    }
    for r in [&r, &own] {
        match r {
            Ok(m) if m.is_empty() => {}
            Ok(m) => log(&format!("autoupdate: {m}")),
            Err(e) => log(&tf!("autoupdate: ОШИБКА {e}", "autoupdate: ERROR {e}", ja: "自動更新: エラー {e}", pt: "autoupdate: ERRO {e}", zh: "autoupdate: 错误 {e}")),
        }
    }
    // a new RustShell.exe was swapped in: it brings its plugins now (from_self), not at the next daily run
    if r.as_ref().is_ok_and(|m| m.contains("RustShell.exe")) {
        let _ = std::process::Command::new(self_exe()).arg("autoupdate").spawn();
    }
    r.and(own)
}

/// A release may ship RustShell.exe alone (the plugins ride inside it). Once the auto-updater has put such a release in
/// (version.txt is this copy's own version), this copy replaces installed plugins that differ from the ones it carries,
/// once per version (plugins.txt). A plugin updated by hand afterwards (`update`, a dev build) is left alone.
fn from_self(work: &Path) -> Result<String, String> {
    let own = format!("v{}", env!("CARGO_PKG_VERSION"));
    let read = |f: &str| fs::read_to_string(home().join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
    let me = env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    // a release may be tagged v0.12.00 while the build calls itself 0.12.0: compare the numbers, not the spelling, or the
    // plugin refresh below would never run for that release
    let is = |shown: String| ver(&shown).is_some() && ver(&shown) == ver(&own);
    if !is(read("version.txt")) || is(read("plugins.txt")) || me != self_exe().canonicalize().ok() {
        return Ok(String::new());
    }
    let (mut done, mut errs) = (vec![], vec![]);
    for (name, bytes) in PAYLOAD.iter() {
        let sha = sha256_hex(bytes);
        let stale: Vec<PathBuf> = targets(name).into_iter().filter(|t| fs::read(t).is_ok_and(|b| sha256_hex(&b) != sha)).collect();
        if stale.is_empty() {
            continue;
        }
        let tmp = work.join(name);
        match fs::write(&tmp, bytes).map_err(|e| format!("{name}: {e}")).and_then(|_| swap_all(&tmp, &stale)) {
            Ok(()) => done.push(*name),
            Err(e) => errs.push(e),
        }
    }
    let msg = if done.is_empty() { String::new() } else { tf!("{own}: обновлено {}", "{own}: updated {}", ja: "{own}: {} を更新しました", pt: "{own}: atualizado {}", zh: "{own}：已更新 {}", done.join(", ")) };
    if errs.is_empty() {
        let _ = fs::write(home().join("plugins.txt"), &own); // failed files are retried on the next run
        Ok(msg)
    } else { Err(format!("{msg}; {}", errs.join("; "))) }
}

/// A newer signed release than this one, found by the installer window (None until found, or when up to date).
pub(crate) static NEWER: Mutex<Option<String>> = Mutex::new(None);

/// This build's version, or the installed one when the auto-updater has put a newer one in (`v0.5.0`).
pub(crate) fn current() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let own = format!("v{}", env!("CARGO_PKG_VERSION"));
        match fs::read_to_string(home().join("version.txt")).map(|s| s.trim().to_string()) {
            Ok(inst) if ver(&inst) > ver(&own) => inst,
            _ => own,
        }
    })
}

/// Asks GitHub for the latest signed manifest (only to compare versions, nothing is installed); remembers a newer one in `NEWER`.
pub(crate) fn look_for_update() -> Option<String> {
    let work = env::temp_dir().join(format!("rustshell-vercheck-{}", std::process::id()));
    fs::create_dir_all(&work).ok()?;
    let r = (|| {
        let (mt, ms) = (work.join("manifest.txt"), work.join("manifest.sig"));
        fetch(&format!("{BASE}/latest/download/manifest.txt"), &mt).ok()?;
        fetch(&format!("{BASE}/latest/download/manifest.sig"), &ms).ok()?;
        let m = verify(&fs::read(&mt).ok()?, &fs::read_to_string(&ms).ok()?, KEY).ok()?;
        (ver(&m.version)? > ver(current())?).then_some(m.version)
    })();
    let _ = fs::remove_dir_all(&work);
    *NEWER.lock().unwrap() = r.clone();
    r
}

fn check(work: &Path) -> Result<String, String> {
    let (mt, ms) = (work.join("manifest.txt"), work.join("manifest.sig"));
    fetch(&format!("{BASE}/latest/download/manifest.txt"), &mt)?;
    fetch(&format!("{BASE}/latest/download/manifest.sig"), &ms)?;
    let text = fs::read(&mt).map_err(|e| e.to_string())?;
    let sig = fs::read_to_string(&ms).map_err(|e| e.to_string())?;
    let m = verify(&text, &sig, KEY)?;
    // Only a newer release replaces anything: an older signed manifest is a rollback attack, an equal one would
    // overwrite a local build of the same version.
    let new_v = ver(&m.version).ok_or("manifest version is not like v1.2.3")?;
    let vfile = home().join("version.txt");
    if let Some(cur) = fs::read_to_string(&vfile).ok().and_then(|s| ver(s.trim())) {
        if new_v < cur {
            return Err(tf!("{}: релиз старше установленного, отказ", "{}: older than the installed release, refused", ja: "{}: インストール済みのリリースより古いため拒否しました", pt: "{}: mais antiga que a versão instalada, recusada", zh: "{}：比已安装的版本旧，已拒绝", m.version));
        }
        if new_v == cur {
            return Ok(tf!("{}: всё актуально", "{}: up to date", ja: "{}: 最新です", pt: "{}: atualizado", zh: "{}：已是最新", m.version));
        }
    }
    let (mut done, mut errs) = (vec![], vec![]);
    for (sha, name) in &m.files {
        let stale: Vec<PathBuf> = targets(name).into_iter().filter(|t| fs::read(t).is_ok_and(|b| sha256_hex(&b) != *sha)).collect();
        if stale.is_empty() {
            continue; // not installed, or already this version
        }
        let tmp = work.join(name);
        // GitHub turns spaces in asset names into dots
        let got = fetch(&format!("{BASE}/download/{}/{}", m.version, name.replace(' ', ".")), &tmp).and_then(|_| {
            let b = fs::read(&tmp).map_err(|e| e.to_string())?;
            if sha256_hex(&b) == *sha { Ok(()) } else { Err(tf!("{name}: хеш не совпадает с манифестом", "{name}: hash does not match the manifest", ja: "{name}: ハッシュがマニフェストと一致しません", pt: "{name}: o hash não corresponde ao manifesto", zh: "{name}：哈希与清单不匹配")) }
        });
        match got.and_then(|_| {
            i18n::updatecheck::set_progress("swap", name, 0, 0);
            swap_all(&tmp, &stale)
        }) {
            Ok(()) => done.push(name.as_str()),
            Err(e) => errs.push(e),
        }
    }
    let msg = if done.is_empty() {
        if errs.is_empty() {
            tf!("{}: всё актуально", "{}: up to date", ja: "{}: 最新です", pt: "{}: atualizado", zh: "{}：已是最新", m.version)
        } else {
            // nothing was installed: saying "up to date" here is what made failed downloads look like a finished check
            tf!("{}: не удалось скачать обновление", "{}: the update could not be downloaded", ja: "{}: 更新をダウンロードできませんでした", pt: "{}: não foi possível baixar a atualização", zh: "{}：更新文件下载失败", m.version)
        }
    } else { tf!("{}: обновлено {}", "{}: updated {}", ja: "{}: {} を更新しました", pt: "{}: atualizado {}", zh: "{}：已更新 {}", m.version, done.join(", ")) };
    if errs.is_empty() {
        let _ = fs::write(&vfile, &m.version); // failed files are retried: the version is recorded only when all went through
        Ok(msg)
    } else { Err(format!("{msg}; {}", errs.join("; "))) }
}

/// After install / uninstall: the task and the installer copy exist exactly while at least one plugin is installed.
pub(crate) fn updater_sync() {
    if PLUGINS.iter().any(|p| (p.installed)()) {
        soft(t!("автообновление не включено", "automatic updates were not enabled", ja: "自動更新は有効になりませんでした", pt: "as atualizações automáticas não foram ativadas", zh: "未启用自动更新"), enable());
    } else {
        let _ = run("schtasks", &["/delete", "/tn", TASK, "/f"]);
        let _ = run("reg", &["delete", ARP, "/f"]);
        let _ = fs::remove_dir_all(home()); // fails harmlessly if this very copy is running
    }
}

fn enable() -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    fs::create_dir_all(home()).map_err(|e| e.to_string())?;
    let same = me.canonicalize().ok().zip(self_exe().canonicalize().ok()).is_some_and(|(a, b)| a == b);
    if !same {
        put(&me, &self_exe())?;
    }
    let exe = self_exe().display().to_string();
    let uninstall = format!("\"{exe}\" rollback --yes");
    let vals = [("DisplayName", "REG_SZ", "RustShell"), ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")), ("Publisher", "REG_SZ", "lijinjie2022"), ("DisplayIcon", "REG_SZ", &exe), ("UninstallString", "REG_SZ", &uninstall), ("NoModify", "REG_DWORD", "1"), ("NoRepair", "REG_DWORD", "1")];
    for (name, kind, data) in vals {
        soft(t!("нет записи в «Установленных приложениях»", "no entry in Installed apps", ja: "インストール済みアプリに登録されませんでした", pt: "sem entrada em Aplicativos instalados", zh: "未添加到“已安装的应用”"), run("reg", &["add", ARP, "/v", name, "/t", kind, "/d", data, "/f"]));
    }
    // SYSTEM: writes Program Files without asking. At boot (after 5 min: the network is up) and daily at a random time.
    let task = format!(
        "$a=New-ScheduledTaskAction -Execute '{}' -Argument autoupdate; \
         $t=@((New-ScheduledTaskTrigger -AtStartup), (New-ScheduledTaskTrigger -Daily -At 12:00 -RandomDelay (New-TimeSpan -Hours 4))); $t[0].Delay='PT5M'; \
         Register-ScheduledTask -TaskName {TASK} -Force -Action $a -Trigger $t -Principal (New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest) \
         -Settings (New-ScheduledTaskSettingsSet -StartWhenAvailable -RunOnlyIfNetworkAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Minutes 30)) | Out-Null",
        self_exe().display()
    );
    run("powershell", &["-NoProfile", "-Command", &task])
}
