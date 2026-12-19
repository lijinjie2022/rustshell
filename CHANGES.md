# Changes relative to WinRust

Upstream: <https://github.com/Lemxy/WinRust> (MIT OR Apache-2.0, Copyright (c) 2026 Lemxy).
This list exists to satisfy Apache-2.0 §4(b) ("state changes") and to keep merges with
upstream reviewable.

## 2026-12-19 — fork setup

| File | Change |
|---|---|
| `src/update/mod.rs` | `BASE` now points at `https://github.com/lijinjie2022/rustshell/releases` instead of the upstream releases. |
| `update-key.pub` | Replaced with this fork's own ed25519 public key. The private half lives outside the repository in `%USERPROFILE%\.winrust\update-signing.key`. Upstream releases can no longer be applied to this build; conversely, only builds installed from this fork accept these releases. |
| `scripts/publish.ps1` | The origin guard accepts `lijinjie2022/rustshell` instead of `Lemxy/WinRust`. |
| `scripts/release.ps1` | `gh release create --repo` targets `lijinjie2022/rustshell`. |
| `README*.md`, `NOTICE.md`, `CHANGES.md`, `assets/logo.svg` | Rebranded to RustShell; upstream README translations removed because they describe features and install flows of the upstream build. |

## Shell changes carried in this fork

These were made before version control existed in this working copy; they are the reason
the fork exists at all.

| Area | Files | Behaviour |
|---|---|---|
| Generic app-menu adoption into the topbar | `plugins/topbar/src/appmenu.rs` | Three strategies — `GetMenu` for Win32 apps, MSAA `ROLE_SYSTEM_MENUITEM` / `accDoDefaultAction` for windows with a separate menu-row child window (WinForms), and the accessibility tree (`ROLE_SYSTEM_MENUBAR`) for self-drawn bars. No application name or class name is special-cased. |
| Front-window resolution / orphan adoption | `plugins/topbar/src/appmenu.rs`, `main.rs`, `dockbar.rs` | `front()` finds the topmost normal window on the current monitor when the foreground window is elsewhere; `adopt_orphans()` re-adopts a maximised window whose frame crosses `rcMonitor.top`, runs within 1.8 s, and fixes "maximised Notepad loses its menu row" and "dock never auto-hides". |
| Dock grouping and metrics | `plugins/topbar/src/dockbar.rs` | Row split into pinned \| running \| trash with hairline dividers; 26 px icons, 50 px pill; grouped hover magnification. |
| Custom colours no longer override macOS themes | `plugins/topbar/src/main.rs`, `common/src/style.rs` | The macOS vertical gradient is only repainted from the palette when `custom_colors().is_some()`; `%ProgramData%\RustShell\colors.txt` is opt-in. |
| Three-row explorer chrome | `plugins/rust-explorer/src/ui.rs`, `main.rs` | `CHROME_H` 88 → 128; tabs / navigation / actions bands; search field; `New`, `Sort`, `View` drop-down menus wired to new hit keys (8/9/15) and `WM_UI` actions 15/16/18. |
| Drive cards | `plugins/rust-explorer/src/thispc.rs` | Tile 76 → 96, icon 48 → 52, 16 px usage bar (rounded, red above 90 %), brighter caption text. |
| Native Taskbar settings page | `plugins/rust-settings/src/main.rs` | `Op::{Autohide, BarSize, IconSize, BarSide}`, `PAGE_KEYS`/`ICONS` extended to 10 entries, new page writing `autohide.txt` / `bar-size.txt` / `icon-size.txt` / `side.txt` and broadcasting `RustShellStyleChanged`. |
| Control Panel items open native pages | `plugins/rust-explorer/src/main.rs` | `0DF44EAA-FF21-4412-828E-260A8728E7F1` spawns `rust-settings.exe taskbar`; `6DFD7C5C-2451-11D3-A299-00C04F8EF6AF` explains where folder/view options now live instead of warning about a UWP page. |

## 2026-12-19 — user-visible strings renamed, licence notices

| Area | Files | Change |
|---|---|---|
| Visible product name | `src/ui.rs`, `src/main.rs`, `src/install/{tools,trial}.rs`, `plugins/{topbar,rust-explorer,rust-settings,wiztree,rust-search,debloat}/src/*.rs` | Every string a user can read now says RustShell: installer pages and dialogs, Start-menu shortcut names (`RustShell Settings`, `RustShell Disk`), message-box titles, bar menus, mod store, tray/about texts. 97 lines across 25 files; comments renamed along with them. |
| Deliberately **not** renamed then | paths and identifiers | Kept for the 0.9 line, all renamed in 0.10 (next section): `%ProgramData%\WinRust`, `%APPDATA%\WinRust`, `HKLM\SOFTWARE\WinRust`, the `WinRust-update` task, `WinRust.exe`, `C:\Program Files\WinRust`, window class names, the `WinRustNightLight` Run value. Two names stay as they are to this day: the hosts markers (`# >>> WinRust DNS block >>>`, so blocks written by older installs stay removable) and the mod-store URL (the catalog lives upstream). |
| Change notices | all modified `.rs` / `.ps1` files | A one-line header states the file was modified and who owns the changes (Apache-2.0 §4(b)). |
| Release packaging | `scripts/release.ps1` | `LICENSE-MIT`, `LICENSE-APACHE` and `NOTICE.md` are attached to every release (§4(a)), and the release title is `RustShell <version>`. |

Known cosmetic leftovers, on purpose: an existing `WinRust Settings` / `WinRust Disk` Start-menu shortcut and the `WinRust Photo Viewer` entry under *Registered applications* are not removed by the rename — delete them by hand once, or reinstall the plugin from this build.

## 2026-12-20 — full rename: every name is RustShell now

The 0.9 line renamed only what a user reads. 0.10 renames the machine-level names too, so an installed copy has nothing
called WinRust left on disk, in the registry or in the task list.

| Was | Now |
|---|---|
| `C:\Program Files\WinRust\WinRust.exe` | `C:\Program Files\RustShell\RustShell.exe` |
| task `WinRust-update` | task `RustShell-update` |
| `HKLM\...\Uninstall\WinRust` | `HKLM\...\Uninstall\RustShell` (DisplayName `RustShell`) |
| `%ProgramData%\WinRust\*` | `%ProgramData%\RustShell\*` (lang, style, colours, themes, bar size, icon size, side, auto-hide, profile, auto-purge) |
| `%APPDATA%\WinRust\*` | `%APPDATA%\RustShell\*` (mods, pins, recent folders, pane width, desktop icon state) |
| `%LOCALAPPDATA%\WinRust\*` | `%LOCALAPPDATA%\RustShell\*` (run history, widgets, disk page) |
| `HKLM\SOFTWARE\WinRust`, `HKCU\Software\WinRust` | `...\SOFTWARE\RustShell` (PhotoView capabilities, `rtaskmgr` settings, night light) |
| ProgID `WinRustPhoto`, window classes `WinRust`, `WinRustLangList`, `WinRustStyleChanged`, mutex `WinRust-ExplorerLent` | the same with `RustShell` |
| `WINRUST_SID`, `WINRUST_STYLE` | `RUSTSHELL_SID`, `RUSTSHELL_STYLE` (the old names are still read) |
| `winrust-common` crate, `tools/winrust-sign`, `%USERPROFILE%\.winrust\update-signing.key` | `rustshell-common`, `tools/rustshell-sign`, `.rustshell\update-signing.key` (a key still at the old path is used as it is) |
| manifest and mods-list magic `winrust-manifest 1`, `winrust-mods 1` | `rustshell-manifest 1`, `rustshell-mods 1` |
| debloat / purge data `winrust-debloat`, `winrust-purge`, winget task folder `\WinRust\` | `rustshell-debloat`, `rustshell-purge`, `\RustShell\` |

`src/install/migrate.rs` moves an existing install in one step, on the first install/update that runs elevated: it copies
the three data folders (old ones are removed only once the copy is complete), copies both registry branches and points the
*Registered applications* row at the new key, deletes the old task, the old *Installed apps* entry, the stale
`WinRustNightLight` autostart value and any `WinRust*.lnk`, then removes the old folder — the rollback journals in it are
copied to the new folder first.

A consequence worth knowing: an installed 0.9 build cannot auto-update into this one, because the manifest magic and the
asset name (`WinRust.exe` → `RustShell.exe`) both changed. Install 0.10 by hand once; later 0.10+ releases update normally.

## 2026-12-20 — the release ships the whole build, not just the launcher

| File | Change |
|---|---|
| `scripts/release.ps1` | Besides `RustShell.exe` the release now carries `RustShell-v<version>-win64.zip`: the same exe, the `payload\` folder it would otherwise unpack from itself, both licence files, `NOTICE.md`, `README*.md` and `CHANGES.md`. Unzipped, the folder installs on its own — `%ProgramData%\…` aside, nothing outside it is needed, and a `payload\` next to the exe is what the launcher uses before its embedded copy. |
| `scripts/build-all.ps1` | Builds with `--remap-path-prefix=<repo>=.`, so panic messages carry `.\common\src\style.rs` instead of the build machine's path — that path also spelled out the pre-rename folder name. |
| `payload\` | `rs.exe` and `rs-launcher.exe` from the separate `plugins/rust-search` project are part of the folder as well, so the unpacked build is complete. |

## 2026-12-19 — third-party assets removed

| File | Why |
|---|---|
| `assets/th.jpg` | A film still with no project relation: referenced by no file in the tree, carried in from the initial fork import. Removed for copyright reasons. |
| `docs/screenshots/{explorer,run,task-manager,taskbar}.webp` | Upstream screenshots: they still show the WinRust name and the old Russian locale, and no file references them after the README rewrite. Removed rather than shipped stale. |

No wallpaper is bundled anywhere: `common/src/wallpaper.rs` only reads the user's own `HKCU\Control Panel\Desktop\WallPaper` (falling back to Explorer's `TranscodedWallpaper`) and paints a BMP copy, so the desktop picture is whatever the user has set.

## 2026-12-19 — show-desktop keys match Windows

| Key | Before | Now |
|---|---|---|
| `Win+D` | toggled show desktop | unchanged |
| `Win+M` | nothing (the key went to Explorer, which does not answer once the topbar replaced its taskbar) | minimizes every visible window and remembers the set |
| `Win+Shift+M` | nothing | restores exactly the windows `Win+M` / `Win+D` hid |
| `Win+Home` | nothing | minimizes every window except the one in front |

`common/src/desktop.rs` gained `minimize_all`, `restore_all` and `minimize_others` next to `toggle`; all three share one
window collector, so tool windows (topbar, the desktop, tray hosts), owned dialogs, cloaked UWP windows and already
minimized windows are never touched — the same set Explorer would minimize. `ReShell/src/hotkeys.rs` tracks Shift in its
modifier state so `M` can mean two different things, and `rs-shell` registers the same three chords through
`RegisterHotKey` for sessions where the low-level hook is not running.

Also fixed there: the `"topbar\0"` class name held a literal NUL byte instead of the `\0` escape, which made the file
read as binary to tooling (it compiled either way).

## 2026-12-19 — dock icons at the desktop's size

The dock used to paint 26 px icons from the bar's 24 px handles, stretched by `DrawIconEx`, and then briefly from 256 px
artwork shrunk by hand. Neither is the frame an icon file carries for small sizes, so both read as soft next to the
desktop's icons.

| File | Change |
|---|---|
| `plugins/topbar/src/dockbar.rs` | Icons are 32 px, the size `apply_icon_size` gives the desktop, so a cell shows the same frame the desktop shows. The pill grows with them: cell 44 px, pill 56 px at 100 % DPI. |
| `plugins/topbar/src/main.rs` | `item_icon` asks the shell for exactly the size that will be painted, without `SIIGBF_BIGGERSIZEOK`, so Windows hands back its own frame for that size instead of a resampled one. `icon_at_path` / `pin_icon_at` load at the resting size and cache per path and size. |

## 2026-12-19 — dock hover magnification

Hovering a dock icon now lifts a larger copy of it out of the pill while the pill keeps its height. The copy lives in its
own layered window (`topbar_dock_mag`), because a window cannot paint outside its own rectangle; it grows over five steps
from the resting icon's baseline, so it rises 20 px above the pill.

| File | Change |
|---|---|
| `plugins/topbar/src/dockbar.rs` | Hover no longer enlarges the icon inside its cell (a 36 px icon in a 32 px slot). `update_mag` / `stop_mag` drive the overlay: twice the resting size, thrown upward past the pill, and hidden on leave, drag, peek and auto-hide. |
| `plugins/topbar/src/main.rs` | `layered_icon` draws the icon with `DrawIconEx` into a cleared 32-bit DIB section and hands that to `UpdateLayeredWindow` — GDI writes the icon premultiplied, so the pixels around it stay transparent (drawn through GDI+ instead, the icon's surroundings came out as an opaque block). `big_icon` / `pin_big_icon` keep the largest frame each app ships, 256 px where it has one, for the magnified copy. `scale_icon` and the hover growth it served are gone. |
| `plugins/topbar/src/main.rs`, `dockbar.rs` | The hovered icon is named, as on a Mac: once the copy has reached its size, the app's name goes up above it in the same small popup the bar uses for its tooltips (`dock_tip`, measured by `tip_size`, shared with `show_tip`). The trash keeps the row's size, so only its name goes up, over the pill. The name is the window title for a running app (with `(+n)` for its other windows) and the shortcut's name for a pinned one, both from `tip_text`. |