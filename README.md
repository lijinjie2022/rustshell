<p align="center"><img src="assets/logo.svg" alt="RustShell" width="120"></p>

<h1 align="center">RustShell</h1>

<p align="center"><b>A macOS-flavoured Windows shell, written in Rust.</b><br>
Menu-bar topbar, a dock instead of a taskbar, a native file manager and a native settings app — all Win32, all GDI, no web runtime.</p>

---

## Screenshots

**The desktop** — top bar, dock and desktop icons together (the shortcuts are a placeholder set, not a real machine):

![The whole desktop: top bar, dock and fence-free icon column](assets/screenshots/desktop.jpg)

**On a real machine** — the same bar and dock over a working desktop, with the fences a developer actually keeps (compilers and IDEs, office documents, chat apps):

![A real desktop with the top bar, the dock and five fences](assets/screenshots/desktop-real.jpg)

**Menu bar** — any application's menu, adopted into the top bar:

![The top bar with an adopted menu](assets/screenshots/topbar.png)

**Dock** — pinned apps, running apps and the trash in one pill; the hovered icon grows out of it and names itself:

![The dock with a magnified icon and its name](assets/screenshots/dock.png)

**Settings** — native Win32 pages, not a UWP host:

| Personalization | Taskbar |
|---|---|
| ![Personalization](assets/screenshots/settings-personalization.png) | ![Taskbar](assets/screenshots/settings-taskbar.png) |

**About** — version, developer, repository, upstream and licence:

![About](assets/screenshots/settings-about.png)

## What this is

RustShell is a **personal fork of [WinRust](https://github.com/Lemxy/WinRust)** that turns the shell into something that looks and behaves like macOS while staying a native Windows program: the bar is a set of `WS_POPUP` windows painted with GDI + GDI+, the dock is a rounded panel with real icon grouping, and the file manager and settings app are Win32 windows with hand-drawn chrome.

Nothing here is a theme on top of Explorer: the topbar replaces the taskbar, `rust-explorer` can replace the file manager, and the settings app replaces Control Panel pages with its own native ones.

> **Status:** public work-in-progress fork with tagged releases. The upstream project is under active development and this fork tracks it loosely.

## What this fork changes

| Area | Change |
|---|---|
| **Topbar menus** | Any application's menu is adopted into the bar — `GetMenu` for Win32 apps, MSAA (`IAccessible`) for WinForms menu strips, the accessibility tree for self-drawn bars. No per-app hard-coding; keyboard and mouse input is forwarded back to the owning window. |
| **Topbar window logic** | Front-window resolution across monitors, orphaned maximised windows re-adopted within 1.8 s, so a maximised Notepad no longer loses its menu row or blocks dock auto-hide. |
| **Dock** | Grouped row: pinned apps \| running apps \| trash, separated by a hairline divider. 26 px icons, 50 px pill, hover magnification. |
| **Themes** | 16 palettes (graphite, terminal, ruby, aurora, mist, win98, win7, GNOME, Ubuntu, KDE, macOS light/dark …). Custom colours are opt-in through `colors.txt` only — they never bleed into the stock light theme. |
| **rust-explorer** | Three-row chrome: tabs / navigation / actions. Search field, `＋ New`, copy/paste/rename/delete, `Sort`, `View` with working drop-downs, and drive cards with 16 px usage bars. |
| **rust-settings** | New native **Taskbar** page: auto-hide, bar size (small / standard / large), icon size (50–100 %), bar position (top / left / right / bottom). Writes `%ProgramData%\RustShell\*.txt` and broadcasts a repaint. |
| **Control Panel** | The "Taskbar and navigation" item (CLSID `0DF44EAA…`) now opens the native settings page instead of the "this is a UWP page" warning; `6DFD7C5C…` explains where the options now live. |
| **Auto-update** | Points at **this** repository and is signed with **this** fork's own ed25519 key. Upstream releases can no longer overwrite this build, and these releases can only reach people who installed this build once by hand. |

## Build

Requirements: Windows 10/11 x64, Rust stable (edition 2024), Visual Studio Build Tools with the C++ workload.

```powershell
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"

cargo build --release -p topbar -p rust-explorer -p rust-settings
# or everything, in the order the installer needs:
.\scripts\build-all.ps1
```

The launcher (`plugin-launcher`) embeds every plugin, so a release is a single executable — see `scripts/release.ps1`.

## Install

Download `RustShell.exe` from [Releases](https://github.com/lijinjie2022/rustshell/releases) and run it **as administrator** (it replaces shell components). It is a single self-contained exe: it offers a 15-minute try-without-installing mode, and **Custom** lets you tick components individually.

Every release also carries `RustShell-v<version>-win64.zip` — the same exe with the `payload\` folder it would otherwise unpack from itself, plus the licence files and docs. Unzip it anywhere and run `RustShell.exe` from there; a `payload\` next to the exe takes precedence over the embedded copy, which is what makes the unpacked folder a complete install on its own.

## Updates

Releases are signed. `update-key.pub` is this fork's public key; the private half lives in `%USERPROFILE%\.rustshell\update-signing.key`. Only builds carrying the matching public key accept a release, which means:

- an installed upstream WinRust will **not** auto-update into RustShell — install it once by hand;
- an install of the 0.9 line (which still used `WinRust.exe` and the old manifest format) does not auto-update either: run 0.10 once by hand, it renames the install in place (see `CHANGES.md`);
- an installed RustShell will **not** accept upstream releases.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option — the same terms as upstream. See [NOTICE.md](NOTICE.md) for attribution and [CHANGES.md](CHANGES.md) for the full list of modifications relative to upstream, as required by Apache-2.0 §4(b).

**Not affiliated with Microsoft or Apple.** "macOS" and "Windows" are trademarks of their respective owners; no Apple artwork, wallpaper or icon is distributed with this project.
