// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! topbar: the two looks of the bar that the rest of the bar asks for (split out of main.rs; shares its items through
//! `super::*`). The gear and its Style menu used to live here: every switch it held is now a page of the Settings window
//! (个性化 and 任务栏), which writes the same files in the shared style store, so the bar picks a change up within a second.
use super::*;

/// Repaints the bar in the new look; `moved` = its place or size may have changed too.
pub(crate) unsafe fn relook(moved: bool) {
    let bar = BAR.load(Relaxed) as HWND;
    place(bar);
    if moved {
        bar_anim(bar);
    }
    apply_opacity(bar);
    InvalidateRect(bar, null(), 0);
}

/// The bars read the transparency from Settings when they compose a frame (`glass::submit`), so a change only has to repaint
/// them. Setting a window alpha here instead would switch the per-pixel frame off and dim the icons with the background —
/// which is exactly what a translucent bar must not do.
pub(crate) unsafe fn apply_opacity(hwnd: HWND) {
    InvalidateRect(hwnd, null(), 0);
}
