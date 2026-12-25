// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
// `rs-mod-show.exe <title>` (or `--show <title>`): opens a mod's window in the running launcher. A dock pin starts this
// instead of the launcher itself: the dock groups a pin with the windows of its target exe, so a pin pointing at
// rs-launcher.exe would count as "already open" and a click would only raise the launcher's invisible window. This program
// has no windows, so every click starts it; it leaves the request and goes.
#![windows_subsystem = "windows"]
#[path = "../modshow.rs"]
mod modshow;

fn main() {
    let title = std::env::args().skip(1).filter(|a| a != "--show").collect::<Vec<_>>().join(" ");
    if title.trim().is_empty() {
        std::process::exit(2);
    }
    std::process::exit(modshow::show(title.trim()));
}
