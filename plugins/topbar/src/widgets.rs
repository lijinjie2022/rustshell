//! topbar: mod widgets. The `widget` blocks of the mods run in rs-launcher (with the user's normal rights, never in this
//! elevated bar); their texts arrive in %LOCALAPPDATA%\RustShell\widgets.txt, one per line, rewritten only when one
//! changes. They sit as small pills between the tray icons and the system group. Not on a side bar: text does not fit.
use super::*;
use std::sync::Mutex;

static TEXTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STAMP: Mutex<Option<std::time::SystemTime>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join(r"RustShell\widgets.txt"))
}

/// Reads the file again when it changed; true when the texts did.
pub(crate) fn poll() -> bool {
    let Some(f) = file() else { return false };
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    if *STAMP.lock().unwrap() == stamp {
        return false;
    }
    *STAMP.lock().unwrap() = stamp;
    let new = parse(&std::fs::read_to_string(&f).unwrap_or_default());
    let mut t = TEXTS.lock().unwrap();
    let changed = *t != new;
    *t = new;
    changed
}

/// At most 6 widgets of at most 40 characters: a mod must not push the tray off the bar.
fn parse(s: &str) -> Vec<String> {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| l.chars().take(40).collect()).take(6).collect()
}

const PAD: i32 = 10; // inside a pill, each side
const GAP: i32 = 4;

/// The width the widgets take on the bar (0 without any, or on a side bar).
pub(crate) fn width() -> i32 {
    let t = TEXTS.lock().unwrap().clone();
    if t.is_empty() || vert() {
        return 0;
    }
    unsafe {
        let [_, f_small, _, _, _] = bar_fonts();
        let dc = CreateCompatibleDC(null_mut());
        let w: i32 = t.iter().map(|s| text_size(dc, f_small, s).0 + 2 * sc(PAD) + sc(GAP)).sum();
        DeleteDC(dc);
        w + sc(GAP)
    }
}

pub(crate) unsafe fn paint(dc: HDC, x0: i32, top: i32, bot: i32) {
    let t = TEXTS.lock().unwrap().clone();
    if t.is_empty() || vert() {
        return;
    }
    let [_, f_small, _, _, _] = bar_fonts();
    let mut x = x0 + sc(GAP);
    let (pt, pb) = (top + sc(4), bot - sc(4));
    for s in &t {
        let w = text_size(dc, f_small, s).0 + 2 * sc(PAD);
        let rc = RECT { left: x, top: pt, right: x + w, bottom: pb };
        fill(dc, rc, mix(pal().bg, pal().hover, 0.8), lozenge(rc)); // a lozenge in the macOS shape, the usual tile elsewhere
        SelectObject(dc, f_small);
        text(dc, s, rc, pal().text, DT_CENTER);
        x += w + sc(GAP);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn caps() {
        let many = (0..9).map(|i| format!("w{i}")).collect::<Vec<_>>().join("\n");
        assert_eq!(super::parse(&many).len(), 6);
        assert_eq!(super::parse(&"x".repeat(80))[0].chars().count(), 40);
        assert_eq!(super::parse("\n  \nCPU 5%\n"), vec!["CPU 5%"]);
    }
}
