// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! The periodic look for a newer release, and the prompt that offers to install it.
//!
//! The interval is the one picked in Settings › About (`%ProgramData%\RustShell\update-check.txt`), so both windows
//! follow one setting; `off` stops the look. Nothing is installed from here: "Update now" runs the launcher's scheduled
//! task, which replaces files as SYSTEM from the release's signed manifest — the same path the daily task takes.
//!
//! A version is offered once: %LOCALAPPDATA%\RustShell\update-prompted.txt remembers the last one shown, so the bar does
//! not put the same prompt up every interval. Dismissing it ("Later") keeps the Settings row showing that it is there.
use crate::*;
use rustshell_common::updatecheck;

/// The bar's window procedure shows the prompt: `lp` is a boxed `(newest, installed)`.
pub(crate) const READY: u32 = WM_APP + 42;
/// The files were updated behind this bar's back: `lp` is the boxed version now on disk.
pub(crate) const RESTART: u32 = WM_APP + 43;

/// The same release, whatever the spelling: the tag says `v0.12.02` while the build calls itself `0.12.2`, and a plain
/// string compare would take that for "the files on disk are newer than this bar" every single start.
fn same_release(a: &str, b: &str) -> bool {
    match (updatecheck::parts(a), updatecheck::parts(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}
fn prompted_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"RustShell\update-prompted.txt"))
}

fn prompted() -> String {
    prompted_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn set_prompted(v: &str) {
    if let Some(f) = prompted_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, v);
    }
}

/// The release on disk when this bar started: the updater rewrites `version.txt` when it installs one, so a different
/// value later means "the files are newer than the code in front of you". Read before the watch thread starts, while the
/// bar is still being built — not on the thread's first pass 20 s later, when an update could already have landed.
fn started_with() -> String {
    updatecheck::installed().unwrap_or_default()
}

fn restart_prompted_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"RustShell\update-restart.txt"))
}

fn restart_prompted() -> String {
    restart_prompted_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn set_restart_prompted(v: &str) {
    if let Some(f) = restart_prompted_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, v);
    }
}

/// Starts the look. `hwnd` gets `READY` when there is something to offer.
pub(crate) fn watch(hwnd: HWND) {
    let h = hwnd as isize; // HWND is not Send: the thread posts to the number
    let started = started_with();
    std::thread::spawn(move || {
        let mut next = 0u64; // when the next look may go online
        loop {
            thread::sleep(std::time::Duration::from_secs(20));
            // no network: the daily task installs as SYSTEM, and all this notices is that `version.txt` moved. It runs
            // even when the periodic look is off — installing happened either way, and only a restart puts it to use.
            let disk = updatecheck::installed().unwrap_or_default();
            if !disk.is_empty() && !started.is_empty() && !same_release(&disk, &started) && !same_release(&restart_prompted(), &disk) {
                let b = Box::into_raw(Box::new(disk));
                if unsafe { PostMessageW(h as HWND, RESTART, 0, b as isize) } == 0 {
                    drop(unsafe { Box::from_raw(b) });
                }
            }
            let secs = updatecheck::interval_secs();
            if secs == 0 {
                continue;
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            if next == 0 {
                // the first look comes a couple of minutes after sign-in (the network is up by then), then every interval
                next = now + 100.min(secs);
            }
            if now < next {
                continue;
            }
            next = now + secs;
            match updatecheck::check() {
                Ok(v) => {
                    let cur = updatecheck::installed().unwrap_or_default();
                    if cur.is_empty() || !updatecheck::newer(&v, &cur) || prompted() == v {
                        continue;
                    }
                    let b = Box::into_raw(Box::new((v, cur)));
                    if unsafe { PostMessageW(h as HWND, READY, 0, b as isize) } == 0 {
                        drop(unsafe { Box::from_raw(b) });
                    }
                }
                Err(_) => updatecheck::record_failure(),
            }
        }
    });
}

/// The prompt after an installed update: the files are in place, the bar and the desktop still run the old code. "Restart"
/// asks rs-shell (which owns both) through `updatecheck::request_restart`; the bar cannot do it to itself.
pub(crate) unsafe fn prompt_restart(installed: String) {
    set_restart_prompted(&installed);
    let head = Some((null_mut(), "\u{E72C}", format!("RustShell {installed}"), t!("обновление установлено · нужен перезапуск", "the update is installed · a restart applies it", ja: "更新をインストールしました · 再起動で有効になります", pt: "a atualização está instalada · reinicie para aplicar", zh: "更新已安装 · 重启后生效").to_string()));
    let items = vec![
        fly::MItem::new(t!("Перезапустить RustShell", "Restart RustShell", ja: "RustShell を再起動", pt: "Reiniciar o RustShell", zh: "立即重启 RustShell")),
        fly::MItem::new(t!("Позже", "Later", ja: "あとで", pt: "Depois", zh: "稍后")).sep(),
    ];
    fly::menu(unsafe { GetSystemMetrics(SM_CXSCREEN) } / 2, head, items, move |i| {
        if i == 0 {
            std::thread::spawn(|| {
                // said at once, because the shell may end this bar a second from now; `restart_shell` then waits for a
                // shell copy to serve the request and, when none is running, serves it through a one-shot copy
                fly::note(&t!("Перезапуск RustShell…", "Restarting RustShell…", ja: "RustShell を再起動しています…", pt: "Reiniciando o RustShell…", zh: "正在重启 RustShell…"));
                if let Err(e) = updatecheck::restart_shell() {
                    fly::note(&tf!("Не удалось перезапустить: {e}", "Could not restart: {e}", ja: "再起動できませんでした: {e}", pt: "Não foi possível reiniciar: {e}", zh: "无法重启：{e}"));
                }
            });
        }
    });
}

/// The prompt: the bar's own menu style — a header with the new version and, under it, the two answers.
pub(crate) unsafe fn prompt(newest: String, installed: String) {
    set_prompted(&newest);
    let head = Some((null_mut(), "\u{E896}", format!("RustShell {newest}"), tf!("доступно обновление · сейчас {installed}", "an update is available · installed: {installed}", ja: "更新があります · 現在 {installed}", pt: "há uma atualização · instalada: {installed}", zh: "有新版本可用 · 当前 {installed}")));
    let items = vec![
        fly::MItem::new(t!("Обновить сейчас", "Update now", ja: "今すぐ更新", pt: "Atualizar agora", zh: "立即更新")),
        fly::MItem::new(t!("Позже", "Later", ja: "あとで", pt: "Depois", zh: "稍后")).sep(),
    ];
    fly::menu(unsafe { GetSystemMetrics(SM_CXSCREEN) } / 2, head, items, move |i| {
        if i == 0 {
            std::thread::spawn(|| {
                let msg = match updatecheck::apply() {
                    Ok(()) => t!("Обновление идёт в фоне", "The update runs in the background", ja: "バックグラウンドで更新中です", pt: "A atualização roda em segundo plano", zh: "正在后台更新").to_string(),
                    Err(e) => tf!("Не удалось запустить обновление: {e}", "Could not start the update: {e}", ja: "更新を開始できませんでした: {e}", pt: "Não foi possível iniciar a atualização: {e}", zh: "无法启动更新：{e}"),
                };
                fly::note(&msg);
            });
        }
    });
}
