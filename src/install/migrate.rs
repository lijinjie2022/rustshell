//! One-time move of a WinRust-named install to RustShell (v0.10): the installed folder, the update task, the
//! "Installed apps" entry, the registry branches and the three data folders take the new name, then the old ones go.
//! Everything here is idempotent: on a machine that never had the old name each step finds nothing and returns.
use crate::*;

fn legacy_home() -> PathBuf {
    program_files().join("WinRust")
}

fn new_home() -> PathBuf {
    program_files().join("RustShell")
}

fn files(p: &Path) -> usize {
    fs::read_dir(p).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { files(&e.path()) } else { 1 }).sum()
}

/// Copies what is missing on the other side; never overwrites, so a partly migrated folder finishes without losing the new files.
fn copy_tree(src: &Path, dst: &Path) {
    let Ok(rd) = fs::read_dir(src) else { return };
    let _ = fs::create_dir_all(dst);
    for e in rd.flatten() {
        let to = dst.join(e.file_name());
        match e.file_type() {
            Ok(t) if t.is_dir() => copy_tree(&e.path(), &to),
            Ok(_) if !to.exists() => {
                let _ = fs::copy(e.path(), &to);
            }
            _ => {}
        }
    }
}

/// `%ProgramData%\WinRust` and the same name under %APPDATA% / %LOCALAPPDATA%.
fn data_dirs() -> Vec<(PathBuf, PathBuf)> {
    ["ProgramData", "APPDATA", "LOCALAPPDATA"].iter().filter_map(|v| {
        let base = PathBuf::from(env::var_os(v)?);
        Some((base.join("WinRust"), base.join("RustShell")))
    }).collect()
}

fn reg_key(path: &str) -> bool {
    out("reg", &["query", path]).is_ok()
}

fn legacy_row() {
    // "RustShell Photo Viewer" pointed at SOFTWARE\WinRust\PhotoView: after the copy it points at the new key.
    if reg_key(r"HKLM\SOFTWARE\RustShell\PhotoView\Capabilities") {
        let _ = run("reg", &["add", r"HKLM\SOFTWARE\RegisteredApplications", "/v", "RustShell Photo Viewer", "/t", "REG_SZ", "/d", r"SOFTWARE\RustShell\PhotoView\Capabilities", "/f"]);
    }
}

pub(crate) fn migrate_legacy() {
    let old = legacy_home();
    let dirs = data_dirs();
    let task = out("schtasks", &["/query", "/tn", "WinRust-update"]).is_ok();
    if !old.is_dir() && !dirs.iter().any(|(o, _)| o.is_dir()) && !task {
        return;
    }
    log("migrate: WinRust -> RustShell");
    // settings first: the new programs read the new folders, and the old ones must not outlive them
    for (o, n) in &dirs {
        if !o.is_dir() {
            continue;
        }
        copy_tree(o, n);
        if files(n) >= files(o) {
            let _ = fs::remove_dir_all(o);
        } else {
            log(&tf!("migrate: {} не скопирована целиком, оставлена", "migrate: {} was not copied in full, kept", ja: "migrate: {} を完全にコピーできなかったため残しました", pt: "migrate: {} não foi copiada por inteiro, mantida", zh: "migrate: {} 未完整复制，已保留", o.display()));
        }
    }
    // registry: the same values under the new names, then the old branches
    let mut copied = false;
    for (o, n) in [(r"HKLM\SOFTWARE\WinRust", r"HKLM\SOFTWARE\RustShell"), (r"HKCU\Software\WinRust", r"HKCU\Software\RustShell")] {
        if reg_key(o) && run("reg", &["copy", o, n, "/s", "/f"]).is_ok() {
            copied = true;
            let _ = run("reg", &["delete", o, "/f"]);
        }
    }
    if copied {
        legacy_row();
    }
    let _ = run("reg", &["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "WinRustNightLight", "/f"]);
    // the task and the Installed apps entry of the old name
    let _ = run("schtasks", &["/end", "/tn", "WinRust-update"]);
    let _ = run("schtasks", &["/delete", "/tn", "WinRust-update", "/f"]);
    let _ = run("reg", &["delete", r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinRust", "/f"]);
    // Start menu shortcuts the old build wrote (WinRust Settings.lnk, WinRust Disk.lnk, WinRust.lnk)
    for e in fs::read_dir(program_data().join(r"Microsoft\Windows\Start Menu\Programs")).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with("WinRust") && n.ends_with(".lnk") {
            let _ = fs::remove_file(e.path());
        }
    }
    // the folder last: the rollback journals in it are still usable, so they move over first
    if !old.is_dir() {
        return;
    }
    copy_tree(&old.join("journal"), &new_home().join("journal"));
    let me = env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    if me.is_some() && me == old.join("WinRust.exe").canonicalize().ok() {
        log("migrate: this copy runs from the old folder, left in place"); // it can be deleted once it is not running
        return;
    }
    let _ = run("taskkill", &["/f", "/im", "WinRust.exe"]);
    let mut r = fs::remove_dir_all(&old);
    for _ in 0..15 {
        if r.is_ok() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(200));
        r = fs::remove_dir_all(&old);
    }
    if let Err(e) = r {
        log(&tf!("migrate: {} не удалена: {e}", "migrate: {} was not removed: {e}", ja: "migrate: {} を削除できませんでした: {e}", pt: "migrate: {} não foi removida: {e}", zh: "migrate: {} 未能删除：{e}", old.display()));
    }
}
