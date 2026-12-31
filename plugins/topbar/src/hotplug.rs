//! topbar: the hot-plug icon — the volumes a USB stick, a memory card or a phone bring with them, and how to take one out
//! without pulling the plug.
//!
//! The bar owns "Shell_TrayWnd", so explorer's own "Safely Remove Hardware" icon is never registered anywhere: the bar
//! draws one itself. The entry lives in `TAPPS` like an app's icon (`key` = "hotplug"), which makes the bar's slot, the
//! chevron flyout, the tooltip and the overflow all work unchanged; only the click is ours, since there is no app window to
//! post a notification message to. The list behind it is read once a second and the icon comes and goes with it.
use super::*;
use rustshell_common::removable::{self, Drive};

/// The key this entry is known by, in the tray's "keep on the bar" list and in the click dispatch.
pub(crate) const KEY: &str = "hotplug";
/// The entry's icon id, which no app uses: the window is the bar's own tray host.
const UID: u32 = 0x5253;

thread_local! {
    static LIST: RefCell<Vec<Drive>> = const { RefCell::new(Vec::new()) }; // the volumes as of the last look
    static SIGN: Cell<u64> = const { Cell::new(u64::MAX) }; // what the list looked like then: MAX forces the next look to act
}

/// The hot-pluggable volumes that are there now (a copy: the caller may hold the menu open across an unplug).
pub(crate) fn list() -> Vec<Drive> {
    LIST.with_borrow(|l| l.clone())
}

/// How many hot-pluggable volumes are there now.
pub(crate) fn count() -> usize {
    LIST.with_borrow(|l| l.len())
}

/// What the list looked like: the letters and the names on them, so a repaint happens when one comes or goes, and not the
/// second the free space moves.
fn sign(l: &[Drive]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for d in l {
        for b in d.letter.to_string().bytes().chain(d.label.bytes()) {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// Reads the volumes again and keeps the tray entry in step: the icon appears with the first one, is replaced when the
/// device changes, and goes with the last. A change repaints the bar at once (the pill asks its own tick).
pub(crate) unsafe fn sync() {
    let now = removable::drives();
    let s = sign(&now);
    if SIGN.replace(s) == s {
        return;
    }
    LIST.with_borrow_mut(|l| *l = now.clone());
    let at = TAPPS.with_borrow(|t| t.iter().position(|x| x.key == KEY));
    match (at, now.first()) {
        (Some(i), Some(d)) => {
            let (tip, ic) = (tip_of(&now), drive_icon(d));
            TAPPS.with_borrow_mut(|t| {
                if let Some(x) = t.get_mut(i) {
                    if !ic.is_null() {
                        if !x.icon.is_null() {
                            DestroyIcon(x.icon);
                        }
                        x.icon = ic;
                    }
                    x.tip = tip;
                }
            });
        }
        (Some(i), None) => {
            let old = TAPPS.with_borrow_mut(|t| t.remove(i));
            if !old.icon.is_null() {
                DestroyIcon(old.icon);
            }
        }
        (None, Some(d)) => {
            let (tip, icon) = (tip_of(&now), drive_icon(d));
            TAPPS.with_borrow_mut(|t| {
                t.push(TIcon { hwnd: HOST.get(), uid: UID, guid: [0; 16], icon, cb: 0, ver: 0, hidden: false, tip, key: KEY.to_string() })
            });
        }
        (None, None) => {}
    }
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() {
        InvalidateRect(bar, null(), 0);
    }
}

/// The volume's own shell icon (a stick, a card, a camera), at the size the tray draws. The shell keeps the icon it hands
/// out, so the entry takes a copy: it is destroyed with the entry, and the cache stays whole.
unsafe fn drive_icon(d: &Drive) -> HICON {
    let ic = icon_at_path(&d.root(), icon_sc(16));
    if ic.is_null() { null_mut() } else { CopyIcon(ic) }
}

/// What the tooltip says: the one device by name, or how many when a hub brought several.
fn tip_of(l: &[Drive]) -> String {
    if let [d] = l {
        tf!("Безопасное извлечение: {}", "Safely remove: {}", ja: "安全な取り外し：{}", pt: "Remover com segurança: {}", zh: "安全删除硬件：{}", d.title())
    } else {
        tf!("Безопасное извлечение: {} устройств", "Safely remove: {} devices", ja: "安全な取り外し：{} 台", pt: "Remover com segurança: {} unidades", zh: "安全删除硬件：{} 个设备", l.len())
    }
}

/// The menu behind the icon: every volume it stands for, to open it or to take it out. A hub's four cards read as four
/// pairs, and the pick tells the volume from the action by the parity of its index.
pub(crate) unsafe fn menu(cx: i32) {
    let drives = list();
    if drives.is_empty() {
        return;
    }
    let mut items = Vec::with_capacity(drives.len() * 2);
    for d in &drives {
        items.push(fly::MItem::new(tf!("Открыть {}", "Open {}", ja: "{} を開く", pt: "Abrir {}", zh: "打开 {}", d.title())).hint(d.space()));
        items.push(fly::MItem::new(tf!("Извлечь {}", "Eject {}", ja: "{} を取り出す", pt: "Ejetar {}", zh: "安全弹出 {}", d.title())));
    }
    fly::menu(cx, None, items, move |k| {
        let Some(d) = drives.get(k / 2) else { return };
        unsafe {
            if k % 2 == 0 {
                open(&wide(&d.root()));
            } else {
                eject(&d);
            }
        }
    });
}

/// Takes `d` out, and says so where the user is looking: the drive leaving the tray and the pill is the confirmation, and a
/// refusal (a file still open on it) is a tip under the bar rather than a modal box — nothing was destroyed either way.
pub(crate) unsafe fn eject(d: &Drive) {
    match removable::eject(d.letter) {
        Ok(()) => {
            SIGN.set(u64::MAX); // the drive is gone: read the list now instead of on the next tick
            sync();
        }
        Err(e) => {
            let mut p: POINT = zeroed();
            GetCursorPos(&mut p);
            show_tip_ms(e.text(), p.x, 3000);
        }
    }
}

/// Opens the volume in the shell, the same way the dock's device cells do.
pub(crate) unsafe fn open_drive(d: &Drive) {
    open(&wide(&d.root()));
}
