//! The wallpaper the distribution ships. A fresh Windows shows a stock picture, so the installer puts our default in place
//! once (`%ProgramData%\RustShell\wallpaper.jpg`, the value rust-explorer paints). A wallpaper the user picked is left alone.
use crate::*;

const NAME: &str = "wallpaper.jpg";

/// Where the shipped picture lands: under Program Files-adjacent ProgramData, writable by the installer, readable by all.
pub(crate) fn target() -> PathBuf {
    program_data().join("RustShell").join(NAME)
}

/// Windows' own pictures count as "nothing chosen yet": a fresh account, Spotlight, or the default img0.jpg.
fn stock(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    l.contains(r"\windows\web\wallpaper\") || l.ends_with(r"\themes\transcodedwallpaper")
}

pub(crate) fn shipped() -> Option<&'static [u8]> {
    super::PAYLOAD.iter().find(|(n, _)| n.eq_ignore_ascii_case(NAME)).map(|(_, b)| *b)
}

/// Writes the shipped picture and makes it the background when the machine has none of its own. `Ok(false)` = the user has
/// a wallpaper we must not overwrite; `Ok(true)` = ours is in place and set.
pub(crate) fn apply_default() -> Result<bool, String> {
    let bytes = shipped().ok_or_else(|| format!("{NAME} is missing from this build"))?;
    let dst = target();
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    if !fs::read(&dst).is_ok_and(|b| b == bytes) {
        fs::write(&dst, bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    let path = dst.to_string_lossy().into_owned();
    let cur = reg_str(r"HKCU\Control Panel\Desktop", "WallPaper").unwrap_or_default();
    if !cur.eq_ignore_ascii_case(&path) && !(cur.trim().is_empty() || stock(&cur)) {
        log(&format!("wallpaper: kept the user's own ({cur})"));
        return Ok(false);
    }
    for (name, value) in [("WallPaper", path.as_str()), ("WallpaperStyle", "10"), ("TileWallpaper", "0")] {
        run("reg", &["add", r"HKCU\Control Panel\Desktop", "/v", name, "/t", "REG_SZ", "/d", value, "/f"])?;
    }
    // repaint now instead of at the next sign-in; the desktop paints from the registry value anyway
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER, SystemParametersInfoW};
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, wide.as_ptr().cast_mut().cast(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
    log(&format!("wallpaper: set to {path}"));
    Ok(true)
}
