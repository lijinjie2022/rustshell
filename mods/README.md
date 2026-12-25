# RustShell mods

Mods add your own features to RustShell: hotkeys, search commands, timers, reactions to what happens on the PC, widgets on the bar, text expansions.

## The mod store

Open Start: **Mod store** is pinned at the top and opens the store window (typing `mods` in the search card, Alt+Space / Win+S, opens it too). Every mod in this folder is a card, checked ones first; the tabs show all, checked or installed mods, and typing searches names, descriptions and authors:

- **✓ Checked by a moderator**: a RustShell moderator reviewed this exact file and signed it. RustShell verifies the signature and the file's hash before installing; a file changed after the review loses the mark and is refused.
- **Not checked**: in the catalog but not reviewed yet. You are warned before installing.

**Install** shows what the mod is, who made it and which permissions it asks for, and asks first; **Remove** takes it away. An installed script mod has two small buttons: its **log** (what it printed, its errors) and its **settings**. Installed mods live in `%APPDATA%\RustShell\mods\`; the search card picks up changes the next time it opens.

## Writing a mod

**New mod** at the bottom of the store creates `my-mod.rhai` from a template and opens it in Notepad. Save, open the search card (Alt+Space), and the mod is loaded. Check a file from a terminal:

```powershell
& "C:\Program Files\rs-search\rs-launcher.exe" --check my-mod.rhai
```

### The language

A script mod is a `.rhai` file: the RustShell mod language, [Rhai](https://rhai.rs) with block statements on top. Line ends need no `;`.

```rust
// name: Battery guard
// author: your-github-name
// description: warns when the battery runs low, shows it on the bar
// permissions: system

every 1.min {
    if battery() < 15 { say(`Battery ${battery()}%`) }
}

widget "Battery" 30.sec { `🔋 ${battery()}%` }

hotkey "Win+Shift+B" {
    say(`Battery ${battery()}%, CPU ${cpu()}%, memory ${ram()}%`)
}
```

The head comment (`name`, `author`, `description`, `permissions`) is shown in the store. The top level runs once when the mod loads and registers the blocks; the blocks run later.

### Blocks

| Block | Runs |
|---|---|
| `hotkey "Win+Shift+D" { ... }` | on a global shortcut |
| `command "Copy date" { ... }` | from a row in the search card (type part of the name) |
| `every 5.min { ... }` | again and again (`30.sec`, `5.min`, `2.hours`; at least 1 second) |
| `at "09:00" { ... }` | once a day at that time |
| `on window_opened(w) { ... }` | when a window appears (`w` is the window) · needs `windows` |
| `on window_focused(w) { ... }` | when another window comes to the front · needs `windows` |
| `on battery(level) { ... }` | when the battery level changes · needs `system` |
| `on clipboard(text) { ... }` | when the clipboard changes · needs `clipboard` |
| `widget "Name" 30.sec { "text" }` | the block's text shows on the bar, refreshed at that interval (5 s if left out) |
| `search q { [ ... ] }` | adds rows to the search card for the typed text `q`: return a string, an array of strings, or maps `#{title: "...", subtitle: "...", copy: "..."}` / `#{title: "...", open: "https://..."}` |
| `expand ";mail" { "me@example.com" }` | typing the trigger replaces it with the block's text · needs `keyboard` |
| `window "Title" 300 460 { col([ ... ]) }` | declares a window the mod draws itself: `show("Title")` opens it, `hide("Title")` closes it |
| `on_click "7" { ... }` | when the button whose text is `7` in one of the mod's windows is clicked (or that key is typed) |

### Functions

| Function | | Permission |
|---|---|---|
| `say(text)`, `say(title, text)` | a message box | |
| `open(target)` | a web page (`https://...`), a Settings page (`ms-settings:...`), a shell folder (`shell:...`), a folder or a document. Never a program or a script: returns `false` | |
| `now()`, `today()`, `time()` | `"2026-11-29 12:34:56"`, `"2026-11-29"`, `"12:34"` | |
| `setting(key, default)` | a value the user can change: the store's settings button opens the mod's settings file | |
| `save(key, value)`, `load(key, default)` | the mod's own memory, kept between restarts | |
| `print(x)` | a line in the mod's log | |
| `copy(text)`, `paste()` | the clipboard | `clipboard` |
| `windows()`, `active()` | the open windows / the one in front: `w.title`, `w.app` (`"chrome"`), `w.pid` | `windows` |
| `w.focus()`, `w.close()`, `w.minimize()`, `w.maximize()`, `w.restore()` | | `windows` |
| `w.snap("left")` | `left`, `right`, `top`, `bottom`, `full` of its screen | `windows` |
| `w.move(x, y, width, height)` | | `windows` |
| `cpu()`, `ram()`, `battery()` | percent (battery `-1` without one) | `system` |
| `play_pause()`, `next_track()`, `previous_track()`, `volume_up()`, `volume_down()`, `mute()` | | `system` |
| `keys("Ctrl+V")` | presses a combo | `keyboard` |
| `type(text)` | types text into the window in front | `keyboard` |
| `fetch(url)` | the text of an https page, only from hosts in the permission; `parse_json(text)` turns JSON into a map | `net:host` |
| `show("Title")`, `hide("Title")` | open / close one of the mod's own windows (see below) | |
| `calc(expr)` | `calc("(1+2)*3")` → `"9"`: `+ - * / %`, brackets, decimals, also `÷ × −`; scientific functions `sin cos tan asin acos atan ln log exp abs sqrt(`, the power `^` (`2^3^2` → `"512"`), and `π` / `e`; empty text when the expression does not parse | |
| `calc_prog(expr, base)` | the same expression in whole numbers for one base: `calc_prog("FF&0F", 16)` → `"15"`; `+ - * / % & \| ^ ~ << >>`, brackets, `0x` / `0o` / `0b` prefixes; a digit the base does not have makes it empty | |
| `fmt_base(dec, base)` | `fmt_base("15", 2)` → `"1111"`: the decimal text written in 2 / 8 / 10 / 16, capitals, minus sign kept | |

Everything else is plain Rhai: `let`, `if`, `for`, `while`, functions (`fn name(x) { ... }`), strings (`` `text ${expr}` ``), numbers, arrays, maps.

### A window of your own

A window block returns a tree: `col([...])` stacks its children top to bottom, `row([...])` puts them side by side, and
`label(text)` / `field(text)` / `button(text)` / `space(20)` are the things inside. Rows and columns share the space left
over, so the same window works at any size. The block runs again on every draw and after every click: read the mod's
own state (`load`) instead of keeping a variable, and the window always shows it.

A second word shades a thing the way the Windows calculator does: `button("7", "num")` for a digit, `button("÷", "fn")`
for a function, `button("HEX", "accent")` for the one that is switched on, and `label(text, "right")` for a value that
lines up on the right edge. A row shares its width evenly; `wide(5, label(...))` asks for five shares of it, so a short
word and a long number can sit on one line.

```text
fn expr() { load("expr", "") }

window "Calculator" 300 470 {
    col([
        field(if expr() == "" { "0" } else { expr() }),
        row([ button("7"), button("8"), button("9"), button("÷") ]),
        row([ button("C"), button("0"), button("="), button("+") ]),
    ])
}

hotkey "Alt+C" { show("Calculator") }

on_click "7" { save("expr", expr() + "7") }
on_click "C" { save("expr", "") }
on_click "=" { copy(calc(expr())) }        // calc: + - * / % ( ), also ÷ × −
```

`show` / `hide` work from any block. The window has an ordinary title bar; the content is drawn in the RustShell style,
and a click runs the matching `on_click` block (a key press does the same for a button with that one-character text).
Windows close when the mod is reloaded after an edit: open it again.

Typewriter keys reach a button by its text (`*` and `/` also stand for `×` and `÷`, `-` for `−`, and a letter tries both
cases, so `c` finds a `C`). A calculator is used with the numeric keypad, so those keys are read as well: the keypad
digits, `* / - + .`, and `Enter` for `=`, `Backspace` for `←`, `Delete` for `AC`. With NumLock on the keypad also sends its
character; the window takes one of the two, not both.

#### A dock icon that opens the window

The dock shows the Windows taskbar's pins, so a pin is a shortcut; a mod's window is not a program of its own, and a
shortcut to `rs-launcher.exe` would count as the running launcher instead of starting anything. What does work is the
launcher's `--show <title>` — the request that opens the window — sent by `rs-mod-show.exe`, a small program that ships
beside the launcher and has no windows of its own. `scripts\pin-mod-dock.ps1` writes the shortcut:

```text
.\scripts\pin-mod-dock.ps1 -Title 计算器 -Icon 'C:\Program Files\rscalc\rscalc.ico'
```

It writes `计算器.lnk` into the TaskBar folder (`rs-mod-show.exe --show "计算器"`) and stops the bar, which reads its pins
once at startup: rs-shell starts it back up a few seconds later with the new icon in the dock.

`--show <title>` opens the window of that name; when no window has the name, it runs the mod's `command` of that name
instead. That is how a mod with several windows is pinned once: the calculator's windows are `计算器 标准`, `计算器 科学`
and `计算器 程序`, and `command "计算器" { open_last() }` opens whichever one was used last.

### Permissions

```rust
// permissions: clipboard, windows, system, keyboard, net:api.open-meteo.com api.github.com
```

Without a permission its functions stop the block with a clear error. The store shows the permissions before installing, and moderators check that a mod uses them for what it says.

What a script mod can never do: start programs, read or write files (beyond its own settings, memory and log), load other code, reach hosts it did not declare, run as administrator. A runaway loop is stopped.

### Errors

Errors name the line and, for a typo, the function you probably meant (`line 4: unknown function cpy — did you mean copy?`). They go to the mod's log (the store's log button), a failing hotkey or command also says so on screen.

## Command mods (`.txt`)

The simple older format, one line per feature:

```text
hotkey Win+Shift+T = wt.exe
command Restart Explorer = taskkill /f /im explorer.exe
startup Clipboard tool = ditto.exe
```

Commands run like the Run box (Win+R) with your normal rights: unlike scripts they can start any program, so they get a closer review.

Key names (both formats): modifiers `Win`, `Ctrl`, `Alt`, `Shift` (at least one for a hotkey), then a letter, a digit, `F1`–`F24`, `Space`, `Enter`, `Tab`, `Esc`, arrows, `Home`, `End`, `Insert`, `Delete`. A combo another program already holds is skipped.

## Publishing a mod

1. Open a pull request that adds your file to this folder (`name.rhai` or `name.txt`: letters, digits, `-`, `_`) and one line to [`index.txt`](index.txt): `name.rhai | Name | What it does | your-github-name`. CI checks that the catalog and the files match and that every script loads.
2. A moderator reviews the code. Accepted mods are merged and signed: they appear in everyone's store with **✓ Checked by a moderator**, no RustShell update needed.

### For moderators

After reviewing a mod (and its every later change):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\sign-mods.ps1 name.rhai
```

It writes the file's SHA-256 into `verified.txt` and signs the list into `verified.sig` with the project key (the same key as the update manifests). Commit both with the mod. Files in this folder keep LF line ends (`.gitattributes`), so the hash matches what GitHub serves.
