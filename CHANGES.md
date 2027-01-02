# Changes relative to WinRust

Upstream: <https://github.com/Lemxy/WinRust> (MIT OR Apache-2.0, Copyright (c) 2026 Lemxy).
This list exists to satisfy Apache-2.0 §4(b) ("state changes") and to keep merges with
upstream reviewable.

## 2027-01-02 — v0.15.4: the desk keeps its layout when the bar changes edge, one pill per folded box

**The desktop's boxes survive a change of the bar's edge** (`bar_strips`, `fence_monitors`, `fence_area`). Moving the bar from the top edge to the bottom used to leave every fence stacked on one another. Each strip the desk leaves free was built from the bar window's bottom edge without asking which edge that window stood on: `side.txt` had already been written as `bottom` while the bar itself still sat at the bottom of the screen, so the upper strip took 1080 as its *top*, the free area's height came out negative and `fence_fit_screen` shrank the whole desk — every box to its minimum, all of them to the same corner — and saved that layout. `bar_strips` reads the edge off the window's own rectangle now (`b.bottom <= sh/2` means the bar stands in the upper half, the other formula otherwise), and `fence_monitors` lays nothing out at all when the free area is under half the screen in either direction, so a half-switched shell cannot write a broken layout to disk any more. The geometry that had been ground down was brought back from the backup by name.

**A folded box is one pill again** (`layer_paint`, `flat_paint`, `fence_rect`). The stroke of a folded box was drawn on `fence_draw_h` — the band plus 6 px — while its fill only covered the 26 px head, so every folded box kept a 6 px cavity under it; the rows further down had the next pill lying over that cavity, the first row did not and showed a second hairline under the title. A folded box fills its whole face now and the stroke is drawn on that same face, so three folded pills come out equal at 26 px with the usual 4 px between them.

**A magnified icon is the only icon there** (`dockbar::paint`, `main.rs`'s bar rows, `mag_bar_show` / `mag_bar_hide`). While the enlarged copy of an icon stands over a cell, the cell's own size icon is not painted underneath it; both stop paths (`stop_mag`, `mag_bar_hide`) repaint the strip, so the resting icon is back the moment the pointer leaves. The hover plate that used to sit behind the enlarged cell is gone as well (`chip(r, on && !magnified)`).

**The tip clears the enlarged icon** (`show_tip`). A cell that magnifies has to hold its tip above the copy rather than at the bar's edge: the tip is placed a gap above the top of the 2× icon, so the enlarged picture is never covered by its own name. Elements that do not magnify — the bar's other buttons, the tray, the clock — keep the spacing they had.

**The dock's icons are smaller, and the bar is a little taller at the bottom edge** (`dockbar::icon_px`, `bar_h`, `icon_lift`). Dock icons are 22 px and the dock's height follows them down. With the macOS look and the bar on the bottom edge, the bar gains about 6 px so the application icons still have room, and they are centred on its height rather than lifted by the offset that suits the thin menu strip at the top. A hovered icon enlarges exactly like the dock's — the layered 2× copy over the bar, no plate under it.

**The bar's app icons lose the plate the dock never had** (`main.rs`, the app row's hover fill). A hovered slot whose icon is lifted to 2× (`mag_bar_show`) already had its hover weight zeroed, but the lozenge was still laid down in the bar's own colour: on the glass bar that opaque tile reads as a dark box round the enlarged icon, while the dock — which paints no plate under a magnified icon — shows nothing. Nothing is painted now when the pointer is the only reason there would be a plate; a slot that is active or pressed keeps its tint, and slots that do not magnify keep the plate they had.

**The Start list answers faster** (`fly.rs`). The three apps installed most recently keep the head of the list, each with its install day on the right; a separator row (`Entry::Sep`) closes them off; everything else is grouped under a pinyin initial — `#` for digits and symbols — and sorted by it, taken from the reading of the first character rather than from the characters themselves, so 中文 rows file under the letter they are typed with. A slim scrollbar (`SB_*`) down the right side of the column shows where in the list you are, and the module store has moved into the right-hand column (`STORE_Y`, `STORE_H`), which lets the panel come down to 760×640. The left column's labels are one step smaller and unbolded, its row pitch is tighter, the placeholder in the search field is one step smaller, and the store heading keeps its weight at the smaller size.

**Pictures with the release.** `screenshots\` gains seven: `2027-01-02-fences-bottom.png` (the desk after the bar was moved to the bottom edge — the boxes laid out, not collapsed), `2027-01-02-fence-fold-8x.png` (three folded pills at eight times, equal height and pitch), `2027-01-02-dock-magnify-5x.png` (a dock icon enlarged, no plate, its tip above the copy), `2027-01-02-dock-hover-4x.png` (the enlarged copy with the resting icon kept out from under it), `2027-01-02-tip-above-icon.png` (the tip on the bar's application row, clear of the enlarged icon), `2027-01-02-bar-hover-noplate.png` (the bar on the bottom edge: a hovered app icon enlarged with no dark tile behind it, the way the dock behaves) and `2027-01-02-start-menu.png` (the new Start list: newest three rows with their install days, the separator, the pinyin index, the scrollbar and the store on the right).

## 2027-01-01 — v0.15.3: the menus lose their frame, take the shell's pill and carry a real arc

**A popup row under the pointer wears the shell's own chip** (`style::hover_chip`, `menu.rs` `WM_DRAWITEM`, `fly.rs`'s row painter). The desktop and explorer menus drew a plain filled square for the hot row while the shell's other surfaces already answer a hover with a lozenge; the two now share one recipe, kept in `common/src/style.rs`: `hover_face()` (`mix(bg, accent, 0.34)`), `hover_edge()` (the accent itself), `hover_round()` (`min(h, w)`, and nothing at all in the square looks), `round_fill()` (a GDI+ anti-aliased rounded fill, its radius a diameter like `RoundRect`) and `hover_chip()` (the edge colour laid down first, the face inset by 1 px). The desktop menu paints the row's chip inset by 4 px across and 1 px up and down; the bar's flyouts — the Start list, the tray, the calendar, quick settings, the app menus and every other menu row — call the same thing through `glow_row`, so a hot row is one shape all over the shell.

**The 1 px grey ring around a popup is gone** (`menu.rs`, `popup_proc`, `WM_NCPAINT`). Windows wraps a popup menu in a `#A0A0A0` hairline painted in the non-client area, which read as a white edge on the dark card. The window `TrackPopupMenu` lives in is hooked once per size and its `WM_NCPAINT` is answered by filling the frame ring in the card's own colour, with the client area excluded from the clip so a frame repaint cannot blink the rows.

**A popup's corners are an arc, not a staircase** (`style::Shot` and `style::aa_corners`, `menu.rs`, `fly.rs`). Windows 10 rounds no popup and a window region can only cut whole pixels, so a region-shaped card came out as steps. The screen behind the card is now grabbed before the card appears (`Shot::take`, a 32-bit top-down DIB), every corner is blended against it: pixels the card fully covers keep the card's own painting (`GetPixel`, so the hairline survives), pixels the arc misses become the desktop they covered, and the two rings in between are `mix(backdrop, edge, k)` with `k` faded over two pixels. The window region is concentric with that arc and a couple of px wider (`CreateRoundRectRgn(-2, -2, w + 3, h + 3, …)`), because a region a hair narrower than the fade is what had been clipping the very pixels carrying it: the arc ran through the fade and left its own steps. The bar's cards — every flyout, the WiFi list after it resizes itself — are cut and blended the same way, their backdrop taken while the panel is still invisible.

**Light macOS gets the same card** (`round_popup`). The gate was `dark_macos()` — the macOS shape *and* a dark palette — so in the light palette nothing was rounded and the grey ring stayed; the look's own shape decides now (`style().mac_like()`), dark and light both.

**Rows sit closer together** (`menu.rs` `WM_MEASUREITEM`): a row is 29 px rather than 34 and a separator 7 px rather than 9, which takes a 16-row desktop menu from 568 px to 484 px with the icons and labels where they were.

**Pictures with the release.** `screenshots\` still holds the eight from v0.15.0 and v0.15.1, and gains five: `2027-01-01-menu-hover.png` (the hot row as a chip), `2027-01-01-menu-corner-8x.png` (a corner at eight times), `2027-01-01-menu-light-before.png` and `2027-01-01-menu-light-after.png` (the same light-palette menu before and after the gate fix), and `2027-01-01-menu-rows.png` (the tighter rows).

## 2027-01-01 — v0.15.2: minimise and maximise on the settings window's own caption

**The two caption buttons that did nothing now ask for their command themselves** (`rust-settings`, the window procedure).
The caption strip of the settings window is painted inside the client (see the note above `nc_size`), and the hit test
answers `HTMINBUTTON`, `HTMAXBUTTON` and `HTCLOSE` for the three buttons. Under a caption the window paints itself the
system's tracking of such a press never turns into a command: a press on close happened to work, a press on the two others
did nothing at all — the window did not move, did not grow, did not shrink. `WM_NCLBUTTONDOWN` and `WM_NCLBUTTONDBLCLK`
are answered in the window procedure now, with what the system would have sent: `HTMINBUTTON` asks for `SW_MINIMIZE`,
`HTMAXBUTTON` asks for `SW_MAXIMIZE` or — when the window is already zoomed — `SW_RESTORE`, and `HTCLOSE` keeps posting
`SC_CLOSE` so the close still runs the ordinary path. A double click on the middle button asks twice, so maximise then
restore, as Windows does. Every other hit code (the caption body, the four edges) still goes to `DefWindowProc`, so
dragging, double-click-to-maximise, snapping and the resize frame stay the system's. The press acts at once: there is no
press-then-slide-off cancellation, which is what a band drawn this way reads as anyway.

## 2027-01-01 — v0.15.1: a box that changes height carries the ones under it

**Changing a box's height carries the boxes under it** (`fence_resize`). Rolling a box up and opening it again already
pushed and pulled the chain below (`fence_fold`, `fence_follow`), but the corner grip that makes an open box taller or
shorter only wrote the new height and stopped there, so the rows it gained were laid over the boxes underneath: air that
had been left as a magnet pair became an overlap. The resize measures the box before the drag (`fence_draw_h`), measures it
after, and hands the difference to the same `fence_follow` the fold uses, so every box below — and its own chain — takes
that step and each pair keeps the air it shows. A box pulled one row taller pushes four rolled-up boxes down 80 px with
every gap untouched (355/385/415/448 → 435/465/495/528), and a box pulled back takes them up again. The wallpaper under
the drag is repainted over the union of the old and the new rectangle (`fence_backdrop`), so the rows gained or given up
leave no smear.

**The release keeps the old pictures and adds two.** `screenshots\` still holds the six from v0.15.0, and gains
`2027-01-01-resize-before.png` and `2027-01-01-resize-after.png`: the same column with the open box at five rows and then
at six, so the table of boxes below can be seen stepping down with the air between them unchanged.

## 2027-01-01 — v0.15.0: several boxes under one hand, and pictures with the release

**Ctrl and a click puts another box in the set.** A plain press still picks the one box under the pointer (`FSEL`), and the
menus and the settings plate still act on that one; a press with Ctrl held adds the box under the pointer to the set a click
started and paints it selected (`FMULT`), so a column of boxes can be collected without dragging anything. The press that
adds a box adds only — the set is carried by a later press, which is what makes "select these three, then move them" read as
one gesture. A box in the set is painted with the same accent as the single selection, so what will travel is visible before
the button goes down.

**A set travels rigidly: every box in it takes the same step** (`fence_move`). The dashed outline is drawn once per box
(`dash_show` takes the list of places, and `FDASHR` holds the edges in the outline window's own pixels), so a tall open box
and a rolled-up one under it show their own landing places rather than one box of the wrong height. On the drop every member
is offset by the same amount and nothing is pushed aside and no column is closed — a set that is put down somewhere else
simply stood somewhere else a moment later, and the air between its boxes is exactly the air the user left.

**Letting go of the set** (the desktop's icon list, and the frame window): a click on an empty part of the desk clears both
the box and the set; a right click there clears it too; and a press on a box that is not in the set drops the set and takes
that one box instead. Deleting a box and making a new one clear the set as well, because a set of indices stops meaning
anything once the list it indexes has changed.

**The release carries pictures of the desk itself.** `screenshots\` holds them under dated names, and `release.ps1` copies
every `YYYY-MM-DD-*.png` from there into the asset folder, so GitHub and the GitCode mirror both get them next to the exe,
the zip and the manifest.

## 2027-01-01 — v0.14.0: a set of icons of its own, and a desk that keeps its columns shut

**The macOS look gets a set of drawn icons.** Twelve of them — this PC, Control Panel, Recycle Bin (empty and full),
Network, a folder, a text file, an image, an archive, Notepad, the calculator and the terminal — are built into
`rust-explorer` as multi-size `.ico` data (16, 32, 48 and 128 px per file, the small three as 32-bit DIB so the shell's own
image lists take them, the largest as PNG). They are handed to the shell's image lists **in place** (`icons.rs`): the
`IImageList` that `SHGetImageList` returns has no binding in `windows` or `windows-sys`, so the module calls its vtable
directly (`Add` at slot 3, `ReplaceIcon` at 4) and writes the new icon back into the shell's own list, which is what makes
the icon views, the nav tree and the shell's folders all show it without a wrapper anywhere. The desktop and the This PC page
additionally draw straight from the module by path (`icons::draw_path`), because the row's learned index arrives too late
there. Only the macOS style asks for them: under any other style `icons::on()` is false and every call falls back to the
system icon, so nothing changes for the other looks. Known residue: switching styles while the shell runs patches the list of
a window that is already open, so a running shell shows the old icons until it restarts; and a row inside the Recycle Bin's
own list keeps the system's small icon (only the window's header carries the new bin).

**A row of drives in This PC is a third tighter.** The card was 96 px tall with 78 px of content, and the 19 px of slack
under every drive read as a gap between them; the row is 91 px now, so the same 1/3 of the slack is gone and the cards sit
on each other the way the shell's own do.

**A rolled-up box could not be dragged onto another one.** `fence_settle` measured the box and its neighbours with
`fence_box_h`, the height they have when open. A rolled-up box is a title band, so it was looking for a place under a frame
several times its own height and shoved itself off the very neighbour it was aiming at. Both sides are measured with
`fence_draw_h` and each neighbour with its own `fence_upad` now, so a rolled-up box lands under another rolled-up box with
exactly the air the pair shows.

**Dropped between two boxes, the lower one moves down instead of the drop lapping over it** (`fence_insert`). The push-out
loop that used to shove the dropped box off any box it touched is gone; the box keeps the slot it was dropped on, and the
box under it moves down by the air a magnet pair leaves, taking its own chain with it.

**A box lifted out of a column closes the column** (`fence_compact`). Every press snapshots all the boxes; on the drop the
box that hung under the one that left comes up into its slot — to the air that pair showed, or to the screen's top edge when
the box that left was the head of the column — and the chain under it rides along, so a column of three dragged apart reads
as a column of two plus the one that left instead of a hole.

**The box titles are drawn plainer.** 12 px at weight 400 instead of 13 px at 600: the bold title read heavier than the
count beside it and than everything else on the desk.

## 2027-01-01 — v0.13.9: a stick in the tray, a stick beside the trash, and a desk that finds its screen

**The bar shows the hot-plug icon.** Explorer's own "Safely Remove Hardware" icon is registered with whichever
"Shell_TrayWnd" answers for the notification area, and that is the bar: the icon never existed anywhere on this shell. The
bar now draws one itself, as a tray entry of its own (`key` = "hotplug" in `TAPPS`), so the bar's tray slot, the chevron
flyout, the tooltip and the overflow all work unchanged; only the click is special, because there is no app window to post
a notification message to. The entry appears with the first removable volume, carries that volume's own shell icon, is
replaced when the device changes and goes when the last one does; a left click lists every volume with "open" and
"safely remove", a refusal (a file still open on the drive) is a tip under the bar rather than a modal box. It stays on the
bar for as long as a drive is plugged in: a device the user cannot find is a device they pull out with the writes in flight.

**Which volumes those are is asked of the device, not guessed from the letter** (`removable::drives`). A stick answers
`DRIVE_REMOVABLE`; a USB hard disk reads as a fixed disk but still says `DeviceHotplug` to `IOCTL_STORAGE_GET_HOTPLUG_INFO`,
and both can be pulled, so both are listed. An empty card slot (no room to report) is skipped, and a fixed system disk
answers neither question and never appears.

**The pill carries a cell per drive beside the trash.** A plugged-in volume stands right of the Recycle Bin in the Dock, with
the same chip and hover as an app: a click opens the volume, the right button offers "open" and "safely remove", the name
goes up over the pill on hover, and a file dropped on the cell is left alone — the cell is a door, not a folder. The cells
are their own slot ids (`DEV - j`), so a stick that comes or goes moves only the cells past the trash and never an app's
index, and the pill widens to hold them. The tip over a drive's cell carries the room on it as well as the letter
("H:  used 15.2 GB, 13.5 GB free of 28.6 GB", `Drive::fill`): an icon says nothing about how full the stick is, and the
question is always asked just before copying something onto it.

**Taking a drive out is the system's own dance** (`removable::eject`): flush, `FSCTL_LOCK_VOLUME` (which fails while a file
is still open on it — the refusal is the point), `FSCTL_DISMOUNT_VOLUME`, allow the media out, `IOCTL_STORAGE_EJECT_MEDIA`.
On this machine a SanDisk Ultra leaves both the tray and the pill within the second and stops answering on its letter, which
is what Windows' own "safely remove" does: the letter stays reserved, the media is gone, and it comes back by unplugging and
plugging the stick in again.

**A drive's right-click is down to one row.** The Dock cell's menu no longer repeats "open" — a left click is what opens a
volume — so what is left above the cell is "safely remove", and the room on the volume moved into the hover tip above it.
One short row in a 272 px card left most of it empty, so a menu without a header is now measured to its widest row
(`fit_w`: the label, its accelerator and the air a row keeps, 150 px at the least, 360 at the most — a long label such as
the purge row's used to be cut by the fixed width) — the drive's menu, the trash's and the bar's own right click all draw
at the width they need, while a menu that carries an app's header keeps the fixed width and its header's air. The hover
label that names the cell goes first, too: it stood exactly where the menu opens, and the menu was read through a strip of
text left hanging under it.

**A right click on the bar opens its menu where the pointer is.** The bar's window is the pill — 1187 px of screen starting
at 366 — so the client x of a click is not a screen x, while every flyout is placed in screen coordinates. The right-click
menu was therefore opened a whole pill to the left of the pointer; the pill's own left edge is added now (and left alone on
a side bar, whose window does run the screen's height).

**The cell says which volume it is.** Every stick's shell icon is the same picture, so two of them in the pill told the user
nothing, and neither said its letter. A chip in the accent colour now stands over the icon, centred on it, with the letter on
it (`H:`): the font is the UI face at 11 px bold, cached across paints, and the text is drawn with a transparent background —
an opaque one slaps a white slab over the chip and takes the white letter with it. The cell keeps only a few pixels of air
over an icon, so the chip rests on the icon's top edge, a few pixels down onto the drawing itself rather than floating clear of
it.

**The three icons at the left end stand as close as the menu titles.** An app button's slot was what Search and Task View sat
in, and a slot pads its icon widely, so Start, Search and Task View stood 37 px apart while the titles beside them stood 17 —
one run of items visibly cut into two rhythms. Where the bar keeps to those three and the titles (the macOS bar, no buttons to
place), the two lead slots are now cut down to a menu title's own air around its text (`lead_w`, `lead_gap`) and the air
before Search goes a little negative, since the Start slot already pads its logo: the gaps come out at 17, 17, matching the
16–19 of the titles. The hover pills, the click boxes and the tooltip anchors follow the same numbers.

**The names under the desktop's icons drop another two pixels.** `DESK_TEXT_DROP` stands the label below where the control
would place it — the icons of a fence (and of the bare desktop) were hugging their names — and it goes from 2 to 4. The cell
grows by the same two pixels (`set_desktop_spacing`, 98 → 100) so a two-line name still clears the next row's icon, and the
rename box follows the label it edits.

**A maximized window takes the whole screen in the macOS look too.** The pill is a floating bar, and it was still reserving its strip as an appbar: a maximized window stopped 28 px down and the pill stood over the band it left. `strip_of` now yields nothing for a horizontal macOS bar (`strip_of`, `style().mac_like()`), so the work area is the whole screen and such a window — taken over or not — reaches the top edge. Which is why the bar has to get out of its way: `fs_update` watches the window in front and, while it is a maximized one (`fg_maxed`: zoomed with a caption, or a window the bar already took over), slides the bar away (`MAX_HIDE` beside the fullscreen flag in `bar_step`, and `keep_in_place` leaves it alone). The pointer at the top edge — or an open flyout — brings it back with the window's own menus and three buttons, exactly as before; nothing else in the way (the desktop, another app in front, a window of the shell) makes it hide. A taken-over window stands at y = 0 rather than under the bar now (`appmenu::take`, `lift`), so the whole screen is the client area and no band of wallpaper is left at the top; its own menu row is not parked behind the bar either, since the bar no longer stands on the screen to hide it.

**And a window that handed its bar over wears the bar's own size of letters.** Its row was drawn with `bar_fonts()[0]`, the 13 px face a button's label takes, while the bar's own menu titles are set at the menu size (`menubar::title_font`, `fly::menu_px`): a maximized window carried a row a pixel larger than the bar it stood on, so the same app read two ways depending on whether it was maximized. The row is measured and drawn with the menu-title face now (`appmenu::take`/`paint`), so a handed-over window's menus, its title and the bar's own titles all come out at one size.

**The clock's 上午/下午 stands at the time's own size.** A short time glues the locale's day marker onto the digits, and they were drawn in one face: a CJK marker fills its em box, so `下午` stood taller than the digits beside it and the row read as two sizes. The marker is cut off the time (`clock_pieces`, by `day_markers_of` — `LOCALE_S1159`/`LOCALE_S2359`) and drawn in a face one step down from the digits and in the regular weight rather than their semibold (`CLOCK_MARK_PX`, the fifth of `bar_fonts`), measured in that same face so the cell is still as wide as what stands in it; a Latin `AM`/`PM` and a 24-hour locale keep the digits' face, since their ink already matches.

**And a rule separates the clock from the battery.** The battery's number and the time stood side by side with nothing between them but air, and the two ran together as one run of numbers. The bar's own hairline (`hair_v`, the mark it already puts between the app buttons and the tray) now stands in the middle of the air between the group's last ink and the clock's first (`e` from the battery's measured percentage), on the side bar too (`hair_h`); it is drawn ahead of the clock's hover pill, which takes it back into its surface while the clock itself is hovered.

**A box rolled up takes the boxes stacked under it with it.** A fence's columns are magnets: rolled up, the box kept its own bar and left a hole as tall as the rows it took away, and the box that had been held edge to edge under it now stood over nothing. Rolling a box up now moves the boxes chained under it up by exactly the rows it gave away, and unrolling pushes them back down (`fence_follow`, called from `fence_fold` — the title bar's double click and the menu's "roll up" alike). The chain is read off the outline the box had *before* it took its new height, because by then nothing rests on it any more, and it is walked box by box, so a whole column follows rather than only the first box of it; a box that sits beside the column does not, and the test for "under" asks for half an icon cell shared across, since two hand-placed columns side by side miss each other by a few pixels and a frame is drawn wider on its left. A box that lands lapping over the edge above it is stood off that edge again by the very air the two frames showed while both were open — a hand-placed pair laps a few pixels, which is invisible while the box above keeps its rows and is not while it is a bare bar, and landing it flat on the edge itself leaves twice the frames' own inset as slack. The ground the column covered before and after is handed back to the desk, which paints the wallpaper under the boxes that moved.

**The boxes come back onto a screen that is suddenly smaller than the one they were laid out on.** A box's place is kept in the primary monitor's own icon pixels, so a laptop (1920 × 1080) taking over from the 4K screen the desk was arranged on left every box past its right or bottom edge — out of reach, and the icon list dragged out with them (the desk would hang). A box's place now belongs to a screen of a certain size: the desk's own primary size is written down (and every screen it has been on, in `desktop-fences-monitors.txt` beside `desktop-fences.txt`), and every layout pass compares the two. On a screen the boxes have never stood on, the whole desk is drawn in — every box moves by the same amount, so the arrangement the user built (two columns, boxes held edge to edge in pairs) survives — then anything that still does not fit is clamped, shrunk to the cells the screen holds, or given the nearest clear spot rather than drawn over a neighbour (`fence_shift_screen`, `fence_fit_screen`, `fence_refit_screen`). The screen that is leaving keeps the boxes' own place on it, and when it comes back they are put back there by name, so 4K out, work on the laptop, 4K in again ends where it started. What a screen remembers is the boxes' places only, not their members, so the file stays a handful of lines a screen. `WM_DISPLAYCHANGE` asks for one more layout pass once the list has its own new size, which is when the boxes learn which screen they are on.

**Every box rolls up at once, from the desk's own menu.** The "分类框" submenu carries one more command: rolled up, a desk full of boxes reads as a list of its titles instead of a field of icons, and one click brings them all back (`fence_fold_all`). The command is a switch — while any box stands open it is "收起全部分组" with a down chevron, and once everything is rolled up it is "展开全部分组" with an up one, so the same row undoes itself — and it is greyed out while the desk has no boxes. The boxes are closed top first, so each box a column hangs from rides the box above it the way a single box's own roll does; the ground the boxes gave away is handed back to the wallpaper in one pass rather than a box at a time, and the boxes come back exactly where they stood.

## 2026-12-31 — v0.13.8: the bar's shade sits on its plate, and a maximized window can have the whole screen

**A hidden bar no longer leaves a frame of shadow at the screen's edge.** The shade under the bar and the pane that blurs
what is behind it are layered windows of their own, and they were only re-placed when the bar painted: an auto-hidden bar
slides out by moving and then hiding its window, which paints nothing, so both stayed exactly where they were last drawn —
a lit grey frame hanging over the top of a maximized window. `bar_step` now re-places them on every step of the slide
(`shadow::follow`, `blur::follow` — both already hide themselves when their bar is not visible), so they travel out with
the bar and go when it does, and come back with it.

**And the shade is drawn tighter around the plate.** Over a wallpaper a shade nine pixels wider than the bar and sitting
2.5 px lower read as lift; over a window's white caption it read as a second, grey capsule poking out at both ends, with an
extra edge along the bar. The pane now reaches 6 px to either side and 10 px below, the fade is 7 px, and the drop is down
to 1 px (`SIDE`, `BELOW`, `FADE`, `DROP`), so the shade hugs the plate's own outline instead of trailing it.

**And the pale band that made the ends look detached is gone.** Tighter numbers did not settle it: over a light caption the
ends still showed a bright seam between the plate and its shade, so the shade seemed to stand off the bar rather than leave
it. The seam was the blur pane, not the shade. That pane is a plain rectangle and DWM frosts all of it, stadium-shaped region
or not, and it was painting *over* the shade — its frost blurred the shade's darkest ring into the background right where the
ring should meet the plate. Two things put the order right: `bar_step` now runs `blur::follow` before `shadow::follow`, and
the shade claims its place in the z-order on every call rather than only when it moves (it used to return early once it had
settled, so the blur, which re-inserts itself under the bar every step, quietly stayed on top). The shade also runs 2 px
back under the plate (`TUCK`) so the plate's own anti-aliased edge cannot leave a hairline of background between the two.

## 2026-12-31 — a maximized window that keeps the whole screen

**A switch for it, next to "hide it until needed".** With auto-hide on, a maximized window now reaches the screen's top edge
and keeps its own caption, and the bar slides out of its way instead of taking the window's title bar over: the screen's work
area keeps no strip at all (`strip_of`, already true with auto-hide) and nothing is lifted or captioned for the bar
(`appmenu::follow_front`/`waiting`/`growing`). The bar comes back the way any auto-hidden bar does — the pointer at the top
edge — and then draws over the window it sits on. "应用最大化时顶栏让位（窗口占满全屏）" in Settings › Taskbar
(`Style::max_hide`, `max-hide.txt`, on unless the file says 0) owns the choice, and it means nothing while auto-hide is off: a
bar that is always on screen still needs its strip.

**And the strip is given back the moment the switch flips.** The work area used to be cut once, at start and on display
changes, so turning auto-hide on left a maximized window with a band of screen it could not use until something else moved.
`place` now writes down the strip it reserved and the one-second tick compares it: a different strip re-places the bar and the
work area at once, and the maximized windows already on the screen are fitted to it.

## 2026-12-31 — the window's own buttons in the middle, and a bar with room for them

**A handed-over window's three buttons stand in the middle of the bar.** They used to follow the title, whose middle was the
bar's middle, so the buttons landed half a title to the right of it — right where the app buttons, the tray icons and the
clock live, and one of them could be covered. Now the buttons are centred on the bar itself and the title ends at the rule in
front of them, running left towards the bar's own menus (and cut with an ellipsis if the room there is short), so nothing else
on the row can ever reach them (`plugins/topbar/src/appmenu.rs`: `dots_x`/`rule_x`/`title_x`, `head_need`).

**Its title keeps a lane of its own, and the menu row no longer crowds it.** The titles of a bar's menus stood with nine pixels
of air on each side; seven now, and the window's own menu row in the same tightness, so the row ends some twenty pixels
earlier and the whole block of menus sits where a Mac puts it. Behind it stands a hairline — the same rule the title has before
its buttons — and the title may not start until eight pixels past it: a title that used to run into the last menu now begins
after a gap, and the air is counted in `head_need`, so a wide title widens the strip instead of squeezing up against the menus
(`appmenu::SEP_AIR`/`TITLE_AIR`/`head_lead`, `menubar::PAD`). The room `want_w` leaves for the row is measured with the widest
button slot a macOS bar hands out, so the model never promises more room than the layout then takes, and neither the window's
buttons nor its title can end up under anything else on the row.

**And the row keeps that block free — the strip grows instead.** `head_need` reports how far the block reaches left from the
middle, `want_w` grows the bar until the app button group fits beside it, `shown_n` folds buttons into the “more” chip on the
same account, and `layout` ends the button group at the block's left edge instead of centring it under it
(`plugins/topbar/src/main.rs`). Measured on this machine: the three discs of a maximised Notepad sit at 569/588/607 px in a
1187 px bar, i.e. exactly centred, with the tray side clear.

**The restart and shut-down buttons are gone from the bar.** The pill between the system group and the clock was the last
thing to appear on a strip that has to hold the clock, the system group and the tray; the Start menu has had both commands all
along. The default in `common/src/style.rs` flipped to *off* (`topbar-power.txt` now says so, where `topbar-no-power.txt`
used to say the opposite), Settings still shows the switch (“重启和关机按钮”), and the bar's `power_keys`, the pill's hit
area and the tooltip follow it, so turning it back on is all it takes to get them.

**Bluetooth devices fold into one cell when the bar is as wide as the screen.** A cell per device (glyph, level and a hairline
each) is what finally pushes a full row past the screen; `bt_folded` then gives the run one cell, and a click on it lists the
devices — name, level and kind — instead of opening the old page directly, while the tooltip says how many it stands for. The
fold is decided with every device counted and let go only when the room is back for all of them, so the strip cannot grow,
fold, shrink and unfold on consecutive frames (`plugins/topbar/src/main.rs`: `bt_shown`/`bt_folded`, `sys_w_of`,
`right_w_of`, `want_w_of`, `bt_menu`).

## 2026-12-31 — a bar that is as wide as what it holds, and names with room to breathe

**The macOS pill grows with its row.** The golden-ratio width is now a floor, not a fixed size: the bar measures what its row
needs — the right block (clock, power, the system group, the mods' widgets, the tray icons) plus the left one (menu titles,
Search, Task View, Start and the app buttons) with the air at both ends — and takes that width, still centred, so both ends
grow away from the middle as pins, windows, tray icons or a wider menu arrive, and never past the screen itself
(`bar_w`/`want_w`/`right_w` in `plugins/topbar/src/main.rs`, shared with `second.rs::bar_rect`, so second-monitor bars do the
same). Growth is triggered from `refresh_windows`, which re-places the bar when the row's need changes, so opening or closing
an app resizes the strip at once rather than after a display change.

**Its buttons grow with it, too.** On a macOS bar the button slot is now measured from the room the group really has (left end
to the tray icons, less the menu titles and a margin), instead of the older estimate that reserved a whole right block on both
sides — that estimate is why a 1187 px bar still drew 16 px buttons. The other styles keep the estimate they were tuned with.

**And when even the screen is not enough, the extra buttons fold into one chip.** At the widest the bar can ever be — the
screen itself, less its two pixels of air — a row holds only so many buttons at the smallest slot it ever uses; anything past
that would have to sit on the tray. `shown_n` counts that room, and the row keeps `Start` plus the buttons that fit, giving one
of its places to a “more” chip (`MORE`, drawn as `…` after the last visible button) that lists the rest on a click: a line per
window of every folded button, and a line that starts a pinned app which is not running. A short row never grows a chip — at
least two buttons have to be hidden for one to pay — and the dock bar, which carries the apps below and shows only Start, has
none at all. Hit-testing, the drag-to-reorder slots and the minimise animation all count only the buttons that are really on
the row, and a window whose button is folded flies to the middle of the bar instead of to a place that is not there. The
centring also learned to allow for the menu titles standing inside the run when Start is pinned in the corner, which used to
push the last buttons over the tray once a row was full.

**The desktop's names sit two pixels lower.** The icons of the boxes (and of the desktop) were hugging their names; the name is
painted `DESK_TEXT_DROP` below the control's own label rect and the cell grew by the same two pixels
(`plugins/rust-explorer/src/main.rs`), so a two-line name still has room inside its cell and the next row's icon still starts
where it did.

## 2026-12-31 — the macOS bar becomes a floating strip at the golden ratio

**The macOS bar is a pill, not a shelf.** In the macOS-style looks the bar no longer runs from edge to edge: it takes
`MAC_W = 0.618` of the screen's width — the golden proportion — and sits centred, its own 2 px of air on either side kept as a
floor for very narrow screens and a 360 px minimum so the groups inside never collide (`plugins/topbar/src/main.rs`, `mac_w`;
`bar_x_w` and `second.rs::bar_rect` share it, so second-monitor bars are cut the same way). It also keeps its top flush with
the monitor's top edge, so the strip still meets the screen the way the Windows bars do.

**One row of clock, so the strip can be thinner.** The clock used to stack the time over the date; the band had to hold two
lines. The two now stand in one row — the time in the semibold face, the date after it in the small dimmed one, the pair
centred in a cell as wide as both together (`CLOCK_GAP`, `CLOCK_PAD`) — and the macOS bar's height drops by 12 px from the
Windows one (28 px at 100 %, floor 24), its ends keeping a third of that as their radius. The side bar keeps the two lines: it
is tall, not thin. The unit test that guards the cell now checks that both fit the one row in every locale at 200 %.

## 2026-12-31 — v0.13.7: an eighth colour for icons, palettes that come with the release, a look you can hand over in one line, frosted glass behind the bar, and a bar that floats with a shadow

**Icons get a colour of their own.** The look had seven colours; upstream's palette has eight, and the eighth is `icon` — the
icons and the glyphs drawn from the private-use characters the bar's symbol face is made of. It falls back to the text
colour, so every existing look is unchanged, and it is set like any other colour on 任务栏 → 颜色 → 图标与符号. A glyph drawn
in an accent, a warning red or a hover tint keeps that colour: the eighth colour repaints the idle icons, not their state. The
setting is read wherever an icon is drawn in a neutral ink (`plugins/topbar/src/main.rs`, `text()`), so the search button, the
task view button and the tray flyouts follow it without touching their call sites.

**Fourteen palettes come with the install.** Upstream keeps its colour schemes in `assets/themes/*.txt` and offers them in the
personalisation page; here they live in `common/src/style.rs` as `SHIPPED`, one line per look — Mist Teal, Resource Blue /
Purple / Green / Amber / Red in a light and a dark cut, and Clay in two — and are listed beside the user's own looks under
任务栏 → 已保存的外观 → 我的外观. The row names the palette the screen's colours match, or 自定义配色 when they match
none, and counts the shipped palettes and the saved ones apart. A saved look under the same name replaces the shipped one, so
a shipped palette can be tuned and kept under the name it came with.

**A look travels as one line of text.** 复制当前外观的分享码 puts `RUSTSHELL-LOOK-1:<base64url>` on the clipboard — the
style, the eight colours and the bar's opacity, base64url so it survives a chat window — and 从分享码导入外观 reads the same
line back, saves it as a look of its own in `themes.txt` and applies it at once. The prefix is RustShell's own; upstream's
`WINRUST-LOOK-1:` codes are not accepted, because a look written against RustShell's colour order and style names is not the
same look in WinRust.

**The bar is frosted, not merely see-through.** A bar is composed with its own alpha and handed to the window manager per
pixel (`glass.rs`), and a window manager cannot blur what it is handed that way. So each bar now owns a second, plain window
pinned just under it in the z-order, told through `SetWindowCompositionAttribute` to blur what is behind it; the bar's plate
lies over that blurred backdrop. Two details were needed before Windows 10 22H2 blurred anything at all, both measured here:
the pane's DWM frame has to be stretched over its whole surface with `DwmExtendFrameIntoClientArea(-1)` — an accent policy
paints the frame, and a window without one accepts the policy and draws nothing — and the policy has to be re-sent whenever
the pane moves. 任务栏 → 外观 → 任务栏毛玻璃（模糊背景）turns it on and off live (`%ProgramData%\RustShell\glass.txt`,
default on); off, the plate sits on the sharp desktop as before, for anyone who prefers it or whose graphics driver shows the
blur slowly. Second-monitor bars and the dock's rounded pill get a pane of the same shape.

**A look can now carry a rainbow under its glass.** A fifth column joined a look's line in `common/src/style.rs` — `aurora`,
0 to 100 — read and written like the bar's opacity (`%ProgramData%\RustShell\aurora.txt`, hot-reloaded), and the palette's
own colours stay the ones everything is drawn in: the rainbow only tints the plate under them. `plugins/topbar/src/glass.rs`
paints it through the frosted plate, teal at the left edge through blue and violet to pink and a warm rose at the right, with
a slight lift at the top and a slight shade at the bottom, so the bar reads as one sheet of coloured glass rather than a
striped band; the plate's alpha is untouched, which is what keeps it half-transparent. Whether the tint lightens toward white
or deepens toward black follows the palette, not the style's own day-or-night flag: the macOS shape is a light style, and
reading that flag turned the bar white under white labels. Two looks ship with it — 炫彩 (macOS shape, dark navy palette,
75 %) and 炫彩 浅色 (macOS shape, pale palette, 65 %) — beside the other palettes under 任务栏 → 已保存的外观, and
任务栏 → 外观 → 炫彩打底（彩虹渐变）switches the tint off for any look (`aurora.txt` 0, the default, so no existing look
changes).

**Surfaces are chosen by the palette now, not by the style's flag.** A dark palette in the macOS shape used to get a white
card and a white-content backdrop with white labels on it, because `card()` and `backdrop()` asked the style whether it was a
light one. Both ask `palette_dark()` instead — the palette's ink against its own background — so the settings window, its
cards, its drop shadows and its caption buttons all follow the look's colours whichever shape it borrows. (The caption's own
background still comes from the window manager unless the window draws its own caption — see the last paragraph of this
section; Windows 10 22H2 here ignores the caption-colour attribute for every window, Notepad included.)

**Each colour row in 任务栏 → 颜色 now shows its colour as a small square right of the `#RRGGBB`, between the number and the
arrow** — the same place on every row, so the eight can be compared at a glance; the square is hairline-outlined, because a
background near the card's own grey would otherwise have no edge. The number itself keeps the quiet secondary ink it had.

**The settings window draws its own caption, so a dark look no longer has a white strip above it** (a trial of the idea on one
window before it is taken any further). Windows 10 hands the caption to the window manager, and the window manager paints it
in its own colour: `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)` is honoured — the strip turns neutral #2B2B2B — but
`DWMWA_CAPTION_COLOR` and `DWMWA_TEXT_COLOR` are Windows 11 only, and `WM_NCPAINT` is answered while the pixels still come
out system-coloured, so a title bar in the look's own colour has to be drawn by the window. The window therefore keeps its
client to the whole window in `WM_NCCALCSIZE` (the work area when maximised, so the strip never hides behind the bar) and
paints the top `SM_CYCAPTION + SM_CYSIZEFRAME + SM_CXPADDEDBORDER` pixels of it as the caption — 31 px at 96 dpi, the height
the system caption and the frame above it used to take, so the body keeps the place it always had — in the sidebar's plate,
with a hairline under it, the program's own icon and window name at the left and three buttons at the right (the close one
red under the pointer, the middle one showing restore while maximised). Behind that, `WM_NCHITTEST` answers the way Windows
does: the resize edges of the hidden frame, `HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE` over the buttons, `HTCAPTION` over the
rest of the strip, so dragging, double-click to maximise, snapping and the system menu stay the system's, and
`WM_NCMOUSEMOVE/LEAVE` light the buttons. Two things had to be measured rather than assumed: the client is not the whole
window until the frame is worked out again (`SetWindowPos(… SWP_FRAMECHANGED)` right after creation — without it the window
manager keeps the caption strip it laid out and the client stays 924×581), and every mouse message the body handles now
arrives 31 px higher, so the window procedure shifts the vertical half of the packed point before its own hit tests, and the
body's own surface is the client minus the strip, blitted down by it.

**The self-drawn caption belongs to one look only: the macOS shape in a dark palette.** Every other look keeps the system's
caption, which is the right one on a light look and the neutral one on a dark Windows shape. `common/src/style.rs` names that
look `dark_macos()` (the macOS shape — 标准 macOS, macOS 深色, 自动 — with ink lighter than its own plate) and the settings
window asks it everywhere the strip matters: the height it lays the body out from, `WM_NCCALCSIZE`, `WM_NCHITTEST` and
`WM_NCMOUSEMOVE/LEAVE` all fall back to the system when it answers no, and the strip the self-drawn look used is handed back
while the window is open — the style broadcast re-reads the colours from disk first (`reload_colors`, or the window would
measure with the palette it had a second ago), works the frame out again with `SetWindowPos(… SWP_FRAMECHANGED)` and paints
at once. Measured live here: a dark look gives a 940×620 client, a light one 924×581 (the caption is back), and back again
940×620, with the window's outline never moving.

**The rainbow underlay now follows that look too.** Picking a look in 个性化 or under 已保存的外观 sets the tint by the same
rule — `follow_aurora()` writes `aurora.txt` 100 for the dark macOS look and 0 for every other one — so choosing 炫彩 turns it
on and choosing anything else turns it off, without a second click. A saved look keeps the value written in its own line (炫彩
浅色 has 65), and a tint switched off by hand stays off until the next look is picked, because the rule runs where a look is
picked and not on every repaint. The bar's own frosted plate asks the same question before it paints the tint
(`plugins/topbar/src/glass.rs`), so a leftover 100 in `aurora.txt` cannot put a rainbow under a light look.

**And the backdrop's macOS shade follows the palette, not the style's day flag.** The dark palette and the light palette were
chosen by `palette_dark()`, but a third branch caught every remaining macOS-shaped style with the hard-coded dark greys
`#303032 → #1A1A1C` — which is what a dark macOS look wearing light colours (a hand-tuned look, or 深色 + 浅色配色) got: a
dark strip across the content area while the sidebar and the cards were light. The shade is now picked by the palette alone,
two branches.

**The 深色外观 switch now carries the colours with it.** That view-menu item only exchanged the shape (macOS ↔ macOS
深色), so a palette mixed for one side stayed on the other: turning the dark appearance off under 炫彩's navy left the bar,
the desktop and the folders dark-on-dark. `style::carry_palette(dark)` runs with the switch (and with Windows' own
light/dark change in the settings window) and moves the colours to the look's other cut by name — 炫彩 ↔ 炫彩 浅色,
`… Light` ↔ `… Dark` — dropping them altogether when they match no look and belong to the other side, which hands the screen
back to the style's own palette; colours of one's own that were mixed for the side being switched to are kept. The rainbow
follows the same rule as everywhere else (`follow_aurora`).

**A caption that changed under a window in the background now repaints at once.** The immersive-dark attribute is honoured,
but the window manager keeps the caption it already painted for a window that is not the foreground one: switch the look
while a folder window sits behind another window and the strip keeps its old colour until that window is clicked — the
attribute was set, the pixels stayed white. The one step that repainted a stale caption in every measurement here was a pair
of `WM_NCACTIVATE` messages, once with the state opposite to the window's own and once with its own
(`GetForegroundWindow() == h`) after `SetWindowPos(… SWP_FRAMECHANGED)`; `RedrawWindow(RDW_FRAME|RDW_UPDATENOW)`,
`DwmFlush` after the attribute, `WM_NCPAINT` and a lone `WM_NCACTIVATE(FALSE)` all left the strip as it was
(`plugins/rust-explorer/src/ui.rs`, `dark_title()`). Measured with the window inactive throughout: 255,255,255 → 0,0,0 on a
dark look → 255,255,255 back, no click in between.

**The macOS bar ends in a lozenge, and everything it highlights is rounded to match.** The bar keeps its full width, but both
of its ends are now semicircles of half its height, and every highlight on it — a menu title, the search and Task View buttons,
an app, a tray icon, the system group, the clock, the power pair, a widget, a row in a flyout, a button on the second monitor's
bar — is drawn as a lozenge instead of a small-radius tile. The ends come from the bar's own alpha (`glass::submit`): the plate
fades out along the cap's rim (`cap_cover`), which leaves the curve antialiased and the window a plain rectangle, and the
frosted pane behind it takes the same round region (`blur.rs`) so its square corners cannot show through the bar's rounded ones.
The contents keep 12 px from the ends in this shape (`end_pad`), because a cell at the old 6 px had its outermost corner cut by
the curve. `lozenge()` hands `RoundRect` the corner size it wants — twice the radius: passing a radius there is what made the
earlier tiles look nearly square. Square styles keep their tiles, and a side bar stays rectangular.

**The macOS bar floats: two pixels of air at its sides, and its top flush with the screen's edge.** The macOS shape keeps 2 px
off the screen's left and right edge (`bar_air`) and its strip is 4 px thinner (`bar_h`), so the plate reads as a rounded bar of
its own instead of a strip welded to the corner. Its top edge is the screen's own top edge — the 2 px of air it kept up there
left a sliver of wallpaper above the plate, which read as a gap — and it fills its strip to the last row, so a maximized window
below still starts on the same row and nothing overlaps. Measured here: the window at (2, 0), 1916×36, in a strip of 36. The
bars on the other monitors take the same air (`second::bar_rect`); the dock and the side bars keep their own geometry. The
contents inside the bar keep their 12 px from the ends.

**The floating bar casts a shadow.** The plate now drops a soft shade onto what is under it, and the shade cannot live in the
bar's own frame: it would have to leave the plate's edge, and every pixel of a layered window with any alpha at all catches the
mouse — a 12 px dark skirt under the bar would swallow clicks meant for the top of a maximized window. So each bar gets a pane of
its own (`plugins/topbar/src/shadow.rs`): 9 px wider either side and 12 px lower, pinned just under its bar in the z-order,
painted as a black stadium of the plate's own width and height with a squared falloff at its rim (nothing at all under the plate,
which covers it), and created WS_EX_TRANSPARENT, so the mouse goes through it to whatever lies behind — verified with
`WindowFromPoint` at 200,40 landing on the desktop rather than the pane. The shade is kept in step by the bar's own paint, so it
follows the auto-hide slide, a display change and a style change, and is hidden when the shape is not the macOS one (or for the
dock and side bars). Its sheet is re-made only when the size changes, not per frame.

**The desktop boxes cast a shadow too.** Each fence now drops a soft shade on the wallpaper around its frame, the way the
floating bar does: ten one-pixel bands, each a single GDI+ fill of the outer rounded rectangle less the inner one
(`ui::Layer::fill_ring_a`, alternate fill rule), following a quadratic ramp so the rim fades out over the width of the shade
instead of ending on a line — and drawn as a *ring* rather than as filled rings, so nothing of it lands under the plate, which
is see-through and would otherwise take the tint across its whole face. The shade sits a pixel lower than the frame, as light
comes from above, and is skipped when there is no wallpaper bitmap to mix with (a live wallpaper: a shade drawn with alpha would
be mixed against the key colour and vanish). A box repaint now carries the shade with it (`fence_inv` inflates by the shade's
reach), so a moved or re-selected box cannot leave a stale rim behind. Measured on a bright wallpaper: ten pixels of ramp from
250 to 131 at the frame's edge.

**And the depth of that shade is the user's to set.** 任务栏 → 外观 → 阴影深度（任务栏与分类框）offers 关闭 / 浅 / 标准 / 深
(`%ProgramData%\RustShell\plate-shadow.txt`, 0/45/100/150, hot-reloaded, default 100 — the depth both shades were tuned at, so
nothing changes until it is touched). The number is a percentage, not a switch of its own: the bar's pane scales its own tuned
darkness by it (`shadow.rs`) and the boxes scale theirs (`fence_shade`), so one setting keeps the two the same material, and
关闭 means 0 — the bar drops its pane entirely and the boxes skip the ring. The desktop takes the number into the style it
compares on its two-second tick (`PAINTED_STYLE`), because the "style changed" broadcast carries colours and not this value: a
new depth reaches the boxes without a click, and the bar picks it up on its next paint, since it repaints as it moves.

**A box being moved now waits under a dashed outline instead of sliding along.** Dragging a box by its title used to carry
it and its icons across the desktop frame by frame, so the whole arrangement moved under the pointer and the spot it would
land on was never visible; now the press changes nothing, a dashed rectangle in the accent colour stands where the box would
settle — snapped by the same rules, exactly the box's size — and the box and its icons go there when the button is released.
The outline is one-pixel runs of six with five pixel gaps in the accent colour, corners square on purpose: it is a guide,
not a frame. It had to become a window of its own to stop the desk blinking. The boxes live in a layered, colour-keyed
window, and Windows hands such a window *all* of itself as the clip box however small a part of it is invalidated; its paint
begins by setting every one of those pixels back to the key colour before any box is drawn, so an outline drawn there — and
the step that erased its previous position — repainted every box on the desk and read as the whole desk flashing on each
mouse move. A window of its own (`rs-dash`, as the drop slot already is) has nothing to erase but itself: the box keeps its
size while it is carried, so the dashes are painted once and the drag after that only moves the window, and the boxes' layer
is never asked to paint. Measured over a 22-step drag at 55 ms a frame: the four boxes the outline never crossed held their
title rows to the same brightness in every frame, and the drop no longer repaints the layer either — only the two places the
box stood in are invalidated, so the rest of the desk keeps its pixels. Resizing a box still follows the pointer, since that
redraws the box's own edge rather than carrying it somewhere else.

**A box's title bar carries the same rainbow as the bar above it, and the frame stops being the darkest line on the desk.**
On a dark macOS look the boxes' hairline was mixed from the plate and the palette's divider, and a single pixel of near-black
edge read heavier than the plate it belonged to against a bright wallpaper; it is now lifted a third of the way toward the
palette's dim ink on any dark palette, and left exactly as it was on a light one, where the dark line *is* the shape. The
unselected box's title bar takes the 炫彩 underlay the top bar takes — the same strength from `aurora.txt`, the same palette
rule (`dark_macos()`), so any other look leaves the band flat — and it is laid down as a real horizontal ramp through
`ui::Layer::fill_round_ramp` (`GdipCreateLineBrushFromRectI` plus `GdipSetLinePresetBlend`, five stops, the plate's own alpha)
rather than a flat tint. The ramp is sampled where the rainbow actually stands over that box: both surfaces ask
`aurora_at` with their own x over the primary screen's width, so a band shows the slice of the rainbow hanging above it and
two boxes side by side read as two pieces of one rainbow instead of two squeezed copies. Two conversions are needed for that
and both were found by measuring the pixels, not by reading the code: the boxes are painted in the desk's own pixels, which
start at the *virtual* screen's corner (this desk reports x from 8262), so the primary's left edge comes off first — without
it every box landed past the rainbow's right end and all five bands came out the same navy; and the shared colour table is
packed `0xRRGGBB` while the plates are filled from a COLORREF, so the bytes go round once more on the way out. The rainbow's
colour stops themselves moved from `plugins/topbar/src/glass.rs` into `common/src/style.rs` (`aurora_at` / `aurora_mix`), one
copy for both surfaces. The flat GDI way out (no GDI+ bitmap) fills the same band with the middle of its ramp, since GDI has
no gradient. A selected box keeps its accent plate: the rainbow says "this is a box", the accent says "this is the one".

**The dock wears the same rainbow as the bar above it.** 炫彩打底 lit the menu bar's plate and the desktop's boxes and left the
dock's pill the one grey surface on the desk. It takes the underlay now, from the same switch and under the same rule — the
macOS shape with a dark palette and nothing else — read once in `underlay()` and applied per pixel in `compose()`
(`plugins/topbar/src/dockbar.rs`). Only the pill's own flat plate is tinted, recognised by the colour it was filled with, so a
hover chip, the drop ring, the two hairlines and the rim keep their colours and the icons stay exactly as they were drawn.
The rainbow runs across the pill's own width, so the whole teal → blue → violet → pink → rose arc is on it at once instead of
the slice of the bar's that happens to stand over it. `key()` carries the strength, so turning the switch repaints the pill on
the next tick rather than on the next hover: measured here, the plate under the icons walks from #344D5E at the left end to
#683C4A at the right, and goes back to a flat #484850 the moment `aurora.txt` reads 0.

**The boxes' shade has a switch of its own, and it is off until asked for.** 任务栏 → 外观 gained 分类框阴影 straight above
阴影深度: a live switch (`%ProgramData%\RustShell\fence-shadow.txt`, 0 by default, so a fresh install and every existing one
start with the boxes flat on the wallpaper) that gates `fence_shade` in `plugins/rust-explorer/src/main.rs`. The depth above
still says how deep it is once it is on, and the floating bar keeps its own lift either way — the boxes' rim is the one
surface where a light-on-dark hairline reads as weight over a bright wallpaper, which is why it is asked for rather than
given. Flipping it calls `set_fence_shadow`, which broadcasts the style message, so the desk repaints at once: measured
here, the pixel row just under a box's bottom edge goes from the wallpaper (#FDCB9A) to the rim's first band (#866B52) and
back while the switch is clicked, with the bar's shadow untouched.

**A file can be dropped onto a ZIP, and it goes inside it.** The list's drop target took folders only, so a drop on an archive
fell through to "the folder shown", which made it a no-op — dragging a file onto `x.zip` did nothing at all. A `.zip` row is a
target of its own now (`DropT::target` in `plugins/rust-explorer/src/main.rs` returns the row plus a flag that says it is an
archive): the row lights up while the pointer is over it, the effect offered is a copy (the file it came from stays where it
is), and the drop hands the paths to `jobs::add_to_zip`. The archive is rebuilt beside itself — every entry it already holds
copied over byte for byte by `zipx::copy_entries`, which walks the central directory and re-emits each local header with the
sizes the directory knows, never inflating and re-compressing — then the dropped files are packed after them, folders
recursively, and the result is renamed over the original, so a half-written file never becomes the archive. A name that is
dropped in again replaces the copy already there instead of standing beside it, the way Explorer offers to. Measured here: a
`out.zip` holding `before.txt` took `drag-me.txt` (126 → 248 bytes, both entries intact), took the folder `subdir` with
`subdir/` and `subdir/inner.txt` (→ 461 bytes), and a second drop of an edited `drag-me.txt` left four entries with the new
text in it. Only ZIP: our writer speaks that format, and a `.7z` or `.rar` has no packer here to write into.

**The box ships looking like the machine it is built on.** A fresh install reads no files at all, so every default in
`common/src/style.rs` is what a new box looks like — and those defaults were still the ones this shell was started on last
week: the light macOS shape, upstream's Apple-grey dark palette, the bar at 70 %, a firm icon shadow, Start at the left end,
app buttons left of it, and no rainbow. The look it is actually developed on has now been written down as the defaults, so
the release opens the way this screenshot does and no `%ProgramData%` file has to say so:

- `Style::DEFAULT` is `MacosDark` — the macOS shape on the top edge, in a dark palette.
- The macos-dark palette in `PALS` is the look's own colours now: `#10182a` surfaces, `#2c3a55` lines, `#18233a` hover,
  `#24314a` active, the mint `#2bd2c6` accent (the rainbow's own first stop), `#f4f8ff` ink over `#b9c7de` secondary and
  `#f4f8ff` icons. Every other style keeps the palette it came with, so switching to 浅色 still gives the light macOS look
  its own colours instead of a navy bar under white cards.
- `AURORA_DEFAULT` is 100: the rainbow is on out of the box. Only the dark macOS look mixes it into anything (the bar, the
  dock's pill and the desktop boxes all gate on `dark_macos()`), and picking another look writes the number it calls for
  through `settle_aurora`, so a light look on a new install is still flat.
- `OPACITY_DEFAULT` 70 → 75, `SHADOW_STR_DEFAULT` 160 → 90 (the 极淡 step, now the first of `SHADOW_STR_STEPS`).
- `align_left()` is off unless `align-left.txt` says 1 — the app buttons sit centred like Windows 11's, Start alone at the
  corner — where it used to be on by default.
- `reset_all()` (the gear menu's 恢复默认) now lands on those same numbers and clears to `Style::DEFAULT`, instead of the old
  bottom-edge / 60 % / `Style::Normal` set it used to restore, so "restore" can never disagree with a fresh install.

The wallpaper needed nothing: `assets/wallpaper/default.jpg` is already the picture this machine runs, byte for byte
(`D5DB6647…2E44`, 235 182 bytes), and the installer keeps away from a wallpaper the user picked. Verified by emptying
`%ProgramData%\RustShell` of every appearance file and restarting the bar and the desktop: the screen matches the previous
one within a 0.23 % pixel difference (the clock and the CPU readout), and Settings, owning no files to read, reports
macOS 桌面（深色）, 不透明度 75 %, 毛玻璃 on, 炫彩打底 on, 分类框阴影 off, 阴影深度 标准, 图标阴影浓度 极淡, 选中图标底色 深,
字体 跟随系统, 10 pt, 位置 顶部, 应用按钮 居中, 开始按钮 单独放在角落.

## 2026-12-31 — v0.13.6: a folder that keeps up with programs writing into it, and names that clear the icon

**A file another program puts in the open folder now shows up without F5.** The window only listed a folder again when
something of its own had finished — a copy, a zip, an extract — and RustShell's own "compress to ZIP" does refresh. It is
the outside tools that did not: WinRAR's "add to <name>.zip", 360's compressor and the like write the archive behind the
window's back, so the new file stayed invisible until a manual refresh. A real folder window now remembers the folder's
own last-write time and a 700 ms timer re-lists it when that changes; writes elsewhere in the folder, renames and deletes
move the same stamp. Nothing is watched on virtual pages ("This PC", "Network", "Control panel", inside a zip), and the
timer stays quiet while one of RustShell's own jobs is running, because that job's own refresh already covers it.

**Names in the medium icon view sit clearer of the icon.** The name started 2 px above the icon's slot and pressed against
the picture; it now starts 2 px below the slot, 4 px lower than before.

## 2026-12-30 — v0.13.5: a dot for apps that only live in the tray, a button group that centers beside the tray area, and a second bar that follows its switch

**WeChat never resets its tray icon and opens no window while it is hidden, so the old signal could not light the dot.**
The dock used to watch the taskbar-flash flag, and a window that has been closed to the tray has none to flash. The dot
now comes from the message store itself — `message_*.db` and its `-wal`, the newest set under `xwechat_files` — and a
write only counts when WeChat is not in front, was not activated in the last 10 s, and did not change its window
visibility in the last 8 s, because showing or hiding the window writes to that same store. Opening WeChat clears the dot
as before. Reading the store costs one stat per poll; a message that arrives while the window is being shown can leave a
dot, which clears the moment the chat is opened.

**The button group is centered between the Start button and the first tray icon.** It used to be centered across the whole
bar, so the tray area counted as free space and the group sat right of center; it was also sized from the pinned buttons
alone, so extra windows hung off to the right. The group's span now excludes the tray area and its width counts every
button.

**The "every monitor has a taskbar" setting no longer waits for a restart.** It only wrote a flag file, and the second bar
was rebuilt from `place()` alone, so toggling it changed nothing until RustShell was started again. The main bar's timer
compares the flag and rebuilds the second bar when it changes.

## 2026-12-30 — v0.13.4: "restart RustShell" works even when no rs-shell copy is running to hear it

**The restart after an update no longer depends on a process that may not be there.** Both the bar's prompt and the
Settings page ask for a restart by writing `restart-shell.txt` in `%ProgramData%\RustShell`, and the only thing that
reads that file is an rs-shell process: it ends the bar, the desktop and the mods and starts them again. On an install
where only the bar and the desktop were wired up (the install runs the bar and the desk from their own scheduled tasks,
and rs-shell from `rs-overlay`), nothing was left to read the request: the button said it was restarting, the file stayed
on disk, and the update only appeared once the user started `rs-shell.exe` by hand — which consumed the waiting request
on its way up. `updatecheck::restart_shell` now writes the request and listens for it: the running shell takes it within
a few seconds, as before; when nothing takes it, a copy of rs-shell is started for that one job with a new
`--restart-shell` argument, which serves a pending request and exits. No shell takeover, no extra resident process, and
a copy that cannot be found is reported in the bar instead of leaving the button silent.

**The Settings window keeps itself open long enough for that.** Its self-close after "restart" was 1.2 s, chosen for the
case where the shell ends the window itself a second after the click; it is 9 s now, because the fallback may need up to
six of them before it starts the copy. The shell still ends the window in the normal case, so nothing is left lingering.

## 2026-12-30 — v0.13.3: the boxes' round corners are smooth again, and the resize grip stays inside the frame

**The rounded corners blend with the wallpaper once more.** Every edge pixel of a box is mixed with the picture behind it,
and that sample had started to miss the picture entirely. The box rectangles are already in the icon area's own pixels,
which are the virtual screen's pixels counted from its own corner — the same numbering the wallpaper bitmap uses — but
the sample added the layer window's screen position on top, which was zero as long as that window covered the whole desk.
Cutting the window down to the boxes (the blink fix) moved its corner thousands of pixels away, so every sample landed
outside the picture, the mixed edge pixels fell back to the nearly black key colour, and the corners read as a grey
staircase while the straight edges, which lay on whole pixels and never took that path, stayed clean. The offset is zero
again, and the corners come out as the smooth arc they are drawn as.

**The resize grip no longer breaks the frame, or sticks out of it.** Two things were wrong with the small patch that
sits in a box's lower right corner. It was painted after the frame line, so it covered the hairline running through that
corner — a 1 px break at three of the four corners once the corners became round. And the patch is 13 x 13 while the box
is rounded by 12: the corner fill clamped each radius to half the shorter side, 6.5, so the patch's arc was squarer than
the frame's and poked out through it. Invisible while a box is idle and drawn with a 1 px hairline, it showed clearly
once a box was selected and wore the 2 px accent frame. The patch is drawn before the frame stroke now, and the radii are
clamped per edge instead — two corners on one side may not add up to more than that side — so a 12 px corner fits a 13 px
patch and the chip fills exactly the wedge the round corner leaves inside the frame.

**A selected box's grip wears the accent colour.** The pale chip used to stay pale in a selected box, a white blob in the
middle of the blue outline. It now takes the frame's own accent colour, with its three dots a shade paler so they still
read as a grip, and the corner of a selected box is one solid accent corner.

**A box's own menu no longer repeats "sort into groups".** Laying the whole desk out into the boxes is a desk-wide
command, so it stays where it was and where it belongs — the desktop's own "Groups" submenu — and is gone from a single
box's right-click menu, which now only carries what applies to that box.

## 2026-12-30 — v0.13.2: an icon can be dragged into place inside a box, and the boxes stop blinking while it travels

**A box's icons can be dragged into a new order.** Holding an icon and moving it over the box previews the arrangement a
drop would make: the icon leaves the screen, the icons that stood after its cell move up one, and a tinted slot marks the
cell it would fill — the make-room feedback of a phone's home screen. The preview is committed to
`desktop-fences.txt` on the drop, and a drag that ends anywhere else puts the box back exactly as it was. A drag that
starts on several selected icons carries all of them, in the order they stand in the box; icons dragged in from another
box (or from the bare desk) join at the slot and leave the box they came from. The set of icons a drag carries is fixed
the first time it reaches a box, so a selection that changes mid-drag cannot sweep a second icon along.

**The slot sits on the icon, not on the cell.** The control stands each item's box — picture and one-line label, 75 x 47
here — 24 px left and 2 px above the corner of the cell it was told to occupy. Both the slot's rectangle and the cell it
is decided from are measured from that box now: reading the pointer against the bare cells picked the cell to the left
whenever it was in a cell's right third, which put the slot one column off from the icon under the pointer.

**Nothing blinks while a drag crosses cells.** A colour-keyed layered window repaints all of itself however small a part
is asked for, and `fence_paint` clears the whole window to the key before it draws the boxes — so every cell a drag
crossed showed the desk with its boxes missing for a moment, on the whole virtual screen (9600 x 2162). The layer is now
only as large as the boxes it carries (1363 x 782 here), and since its corner is no longer the desk's, the paint works
through a viewport shift so every rectangle keeps its own meaning. The drop slot became a window of its own, one cell
big, moved rather than redrawn: moving it costs a cell, and the boxes' layer is not touched at all while an icon travels.
The erase is left to the paint that follows it — `BeginPaint` sends `WM_ERASEBKGND` first, and painting there as well
drew the whole layer twice for every invalid rectangle. Twelve frames sampled every 40 ms across a drag are identical
now; four of them used to be missing their title bars.

## 2026-12-29 — v0.13.1: the plate wraps the name, and the fences wear the bar's own glass

**In the medium-icon view the selection plate covers the file name.** The control hands each item a rectangle measured
for the picture and *one* line of label (96 x 70 here), and the drawing of an item is clipped to that rectangle -- so
the plate could never be taller than the icon plus one line, and a two-line name (nearly every name) stuck out
underneath it. The plate is now measured from the name itself: `grid_draw` counts the lines with the list's own font,
widens the clip region to the last line for the length of the paint (`GetClipRgn`, clear, `IntersectClipRect`, restore),
washes that strip with the list's background and draws the plate round it. `redraw_row` invalidates the taller band on
hover, and a selection change repaints the whole list, since the plate now reaches past the rectangle the control thinks
the item owns.

**A fence's title bar is the same surface as the bar.** It was a flat `mix(bg, accent, 0.10)` -- opaque, with a tenth of
the accent colour in it -- so in a light look it read as a pale blue plate next to the bar's neutral, wallpaper-tinted
one. The title bar now wears the very thing the bar wears: the palette's background at the strength Settings gives the
bar (`bar_opacity()`, 70 % by default), mixed with the wallpaper behind it. A selected box keeps its accent tint on top
of that. Without a picture to mix against (a live wallpaper, or no layer to draw into) the bar falls back to the flat
palette colour, never to a half-transparent fill, which would mix with the colour key and turn dark.

**The desktop's wallpaper bitmap became a DIB section.** A see-through title bar asks `Layer::commit` to mix every one of
its pixels with what is under it, and reading thousands of pixels through `GetPixel` made dragging crawl. The picture is
now a top-down 32 bpp DIB section whose pixels are kept, so the sampler is an array read -- which also speeds up the
anti-aliased edges the boxes always had. The two-second safety timer compares the bar's opacity as well as the style, so
a change that misses the broadcast still reaches the boxes.

## 2026-12-29 — v0.13.0: two folders side by side, a look that follows Windows, and a viewer you can flick through

**The file manager shows two folders at once.** A new 并排对比 switch in the toolbar (and Ctrl+Shift+D) puts this
window on the left half of its monitor's work area and opens a second window on the right half. That second window
is the file area only: no navigation pane, no ribbon, no switch of its own -- the tree and its ~330 ms of shell icons
stay with the window it was paired from. It keeps its own tabs, address bar and toolbar, so the folder beside the
first one can be navigated somewhere else. The pairing window never writes `window.txt` while it sits at half
screen: the place it stood at goes to `pair.txt`, and turning the switch off -- or closing either side -- puts the
window back there. This is two windows rather than two panes in one, because the window is one `State` behind 98
`ST.with` call sites: sharing the tree, the tabs and history would have meant duplicating all of it.

**The picture viewer's arrows moved to the picture's own edges.** Previous and next now sit on the left and right
edges of the picture, vertically centred, 40 u square: round, 40 % opaque when the pointer is elsewhere, 70 % under
it, and dimmer still when there is no picture that way. The hint follows the arrow instead of the toolbar. Rounding
them exposed an older bug: the viewer never called `GdiplusStartup`, so `GdipCreateFromHDC` failed every time and
every "rounded" plate in the window had quietly been a plain rectangle. It is started now, once, and the plates are
round for real.

**Desktop icons carry the Dock's soft shadow, under one switch, at a density the user picks.** A Settings row
(桌面图标阴影浓度: 极淡 / 标准 / 明显 / 浓重) writes `icon-shadow-strength.txt`; the mask cache keeps a full-coverage
alpha and the composite scales it, so the same code paints all four densities. The Dock keeps its own 130 of 255 --
it draws on a dark bar, where the desktop's 160 would read as a smudge.

**A seventeenth look: 自动 (`auto`).** It follows Windows: `AppsUseLightTheme` for light or dark, and the accent
colour for the tint. The hard matches against a style name in the bar, the dock and the bar's menu became
`mac_like()` and `light()`, so a look that behaves like the macOS one (Colourful, Blur, macOS-dark) is recognised
by behaviour rather than by name. Choosing a look, a template or the accent in Settings now also writes Windows:
the two dark-mode keys, `AccentColorMenu`, `AccentColor`, `StartColorMenu` and the DWM accent colour, then a
`WM_SETTINGCHANGE` broadcast -- the shell and the apps that follow Windows agree instead of drifting apart.

**Two dark-theme switches became one row.** The old pair toggled the same look from two sides, and the "off" value
was hard-coded to 0, which is the *on* value of one of the two keys: the switch could not turn the dark theme off.
One row, 「深色主题」, writes both keys and switches the skin to `macos` / `macos-dark` in the same click.

**Desktop fences change with the look without a manual refresh.** They paint on their own transparent layer window,
so the parent window's `InvalidateRect` never reached them, and the style broadcast arrived while `State` was
borrowed (the guard swallowed it). `desk::fences_restyle()` now repaints them, the broadcast is handled before the
borrow, and a two-second `WM_TIMER` (7) compares what was painted with the style now in force as a safety net.

**Rename is F2 again.** The `M` shortcut that a test build carried was taken back out: one key for one action.

**The mirror's first run on a fresh tag.** `sync-gitcode-release.ps1` read GitCode's 404 -- a release that is not there
yet answers it as JSON while curl still reports success -- as a broken answer and skipped the mirror. That is exactly
what happened for this release: the tag had to be pushed to GitCode by hand and the sync rerun. A 404 now means "none
yet", and the script creates the release and puts the assets on it.

## 2026-12-29 — v0.12.13: the update source ships, and the mirror rides along with every publish

The update-source work described in the 2026-12-28 section below reaches a release here; v0.12.12 predates it. Two
follow-ups came with it.

**No proxy in `auto`.** The two named proxies left the list as well as the default chain: `自动` is GitHub direct and then
the GitCode mirror, and a user who wants a proxy types one as a custom address (the prefix form is still accepted there).
A mirror that answers in the country needs nothing in front of it.

**`scripts/publish.ps1` pushes the mirror too.** It used to push `origin` alone; it now pushes the same branch to the
`gitcode` remote afterwards, so one command keeps both copies level. GitHub stays the one that counts: its push failing
stops the publish, while a mirror that does not answer is reported in one line, and a machine without
`~/.rustshell/gitcode-token.txt` skips the mirror. The token lives outside the repository, read by a repo-local
credential helper, so it is never written into `.git/config`, an artifact or a diff.

**The mirror carries the release, not only the tag.** GitCode's repository mirror copies refs, so `v0.12.13` arrived
there as a tag with no release behind it, and the update source that reads GitCode would have reported the previous
version. `scripts/sync-gitcode-release.ps1` now creates (or updates) the release through GitCode's v5 API and puts every
asset on it through the presigned upload slot the API hands out per file, and `release.ps1` runs it once GitHub has
published. An asset already there at the right size is skipped, so rerunning is harmless; what the script cannot do is
reported in one line, and the release stays published on GitHub either way.

## 2026-12-28 — the update source is the user's choice, and a mirror is not a second-class one

GitHub answers slowly or not at all from mainland China, and the release had one address to go to: `github.com`, with
`gh-proxy.com` and `ghproxy.net` as prefixes when the direct download stalled. A user who knows which host reaches them
had no way to say so, and the repository is now mirrored to GitCode, which is a release host of a different shape.

**The choice.** Settings → 关于 → **更新源** offers four: `自动`（GitHub, then the GitCode mirror), `GitHub 直连`,
`GitCode 镜像`, and **自定义地址**. Typing an address - a release host `…/releases` or a proxy prefix - is choosing it, so
the custom entry applies at once; the row under it shows what is set and a click edits it. The two named proxies
(`gh-proxy.com`, `ghproxy.net`) are no longer offered: the GitCode mirror answers in mainland China without a proxy in
front of it, and both remain reachable by typing one as a custom address.

**One description of a source, not two.** `common/src/updatesrc.rs` answers "which addresses serve this file" for both
sides (the Settings/bar's look and the launcher's install), from `%ProgramData%\RustShell\update-from.txt` (id) and
`…\update-url.txt` (the custom address). A release host keeps GitHub's layout - `<host>/<owner>/<repo>/releases` holds the
newest release's files and `download/<tag>/<file>` - which is what GitCode mirrors; a proxy is a prefix put in front of
the GitHub address.

**The look no longer asks `api.github.com`.** The lightweight check used GitHub's API, which a mirror of the repository's
releases does not answer: it now reads `version v…` out of the signed `manifest.txt` of the newest release on the chosen
source, trying the next source when one does not answer. The install itself never trusted an unsourced answer and still
does not: `manifest.sig` is checked with the owner's key and every file against the sha256 that manifest names, so a
mirror can be chosen freely without handing it the right to install something.

`update-source.txt` records `<source id> <place>`, so a source that delivered last is remembered only for that source and
switching from one to another starts at its first address instead of a place that meant something else.

A failure names the host and the reason in one line (`gitcode.com: no release file there (a web page came back)`), because
the bar that shows it fits one line and a full address pushed the reason out of sight.

**The two hosts spell "newest" differently.** GitHub has an alias that stands where the tag goes
(`releases/latest/download/manifest.txt`); GitCode puts the alias in the tag slot instead
(`releases/download/latest/manifest.txt`) and answers the other spelling with its own web page, status 200. So a source is
now a base address **plus** a spelling, and `updatesrc::latest(name)` / `updatesrc::asset(tag, name)` build the addresses
for both kinds. A typed address of one's own is guessed from its host (`gitcode` in it → GitCode's spelling) and, when the
host says nothing, both spellings are tried in turn.

## 2026-12-28 — the bar's own menu titles take their size from the system's menu font

The bar's own menu titles (文件 / 编辑 / 显示 / 前往 / 窗口 / 帮助) were drawn at a hard-coded 13 px, so they stood out against
every other menu on the machine - the fly-outs they open, the clock, the menus of the apps the bar answers for.

They now take their height from the system's own menu font (`NONCLIENTMETRICS.lfMenuFont`, 12 px at 96 dpi here), which is the
size a system menu bar's titles have too. Settings → 任务栏 → 外观 → **菜单字号** pins it instead when a fixed size is wanted:
`跟随系统` (the default), 9, 10, 11, 12 or 14 pt. The value lives in `%ProgramData%\RustShell\menu-size.txt`; `0` or no file
means "the system's".

The fly-out menus follow the same size: their rows are the letters plus the 13 px of air a Windows menu leaves them, instead of
the 25 px that were right for 12 px letters only. The titles' width cache is keyed by the size, so a change redraws the row
without a restart.

## 2026-12-28 — a menu's last row is no longer cut to a sliver

**What a user saw.** `文件` ended in a single pixel line where `关闭窗口 Ctrl+W` should be, and `帮助` cut `任务栏设置…` in half:
any menu whose last item asked for a line above it lost that item.

**A line above is not a line of its own.** `sep` says "draw a line above this row"; the height code read it as "this row *is* a
line" and gave a labelled row 1 px, so everything after the line was drawn inside a sliver and clipped. Now only a row that
carries no label at all is the 1 px separator (with 7 px of air either side); a labelled row keeps its full height and merely
gets the 7 px of air above it.

## 2026-12-28 — the bar keeps the windows it can answer for

**A window that came back fought the bar.** Taking a window over means turning it into an ordinary window of the same size
first, and that step also wrote a `WINDOWPLACEMENT` - `SetWindowPlacement` then put the window back on its old restore
rectangle, toolkits such as LCL read that as "the user restored me" and maximized themselves again, the next tick saw a window
that had "moved itself" and gave the title bar back, and the window was shunned from then on. The placement is now written
only when the app has no usable restore rectangle of its own, so the takeover no longer pushes the window around.

**A held window that maximizes itself is put back.** When the bar is not the foreground window and something maximizes a
window it answers for, that window was left without a caption, sitting over the bar. It is now put back under the bar on the
next tick, like a maximized window the bar holds.

## 2026-12-27 — "重启 RustShell" works even after the bar was given up on

**What a user saw.** 关于 → 重启 RustShell put a request in `restart-shell.txt` that sat there for minutes; the bar never
came back.

**Why.** After four failed starts `overlay_watch` wrote `gave-up.txt`, handed the desktop back to Explorer - and returned,
leaving the process alive with no one left to look at the request; a start that found a recent `gave-up.txt` returned the same
way. Every later request went into a file nobody read.

**Now.** The give-up is a state, not an exit: the loop keeps running, serves a pending request at the top of every pass, clears
the marker, and puts the bar back under watch. A request that arrives while the bar is not being supervised is carried out
within the next three seconds - measured: request written at 23:4x, `overlay: a restart was asked for, watching the bar again`
and the bar's own `restart:` line right after.

## 2026-12-27 — only Notepad's menu row is merged into the bar

The bar used to draw an app's menu row itself for every window it answered for. Two things made that wrong for most apps:

* a window that draws its own menu row (LCL, Qt, most toolkits) is not a Win32 menu at all - the bar has nothing to read, and
  the row it drew was a copy of nothing;
* an app's menu items can carry bitmaps (`MIIM_BITMAP`), and a bitmap cannot be copied out of another process
  (`GetObjectType` and `GetObjectW` across processes come back empty), so a merged menu loses every icon - Lazarus' IDE menu
  came out as bare text next to its own icon-laden menus.

Two rounds narrowed it. First only windows with a real `HMENU` were merged (the rest kept their own row, still hidden under the
bar while the bar answered for the window). Then the rule became one app: **`notepad.exe` is merged, everything else gives up
its title bar only and keeps its own menu row** - which is what a system menu bar does with such apps anyway. The interim
"leave the menu row to the app" switch went away with that; there is nothing left to choose.

## 2026-12-27 — a window laid out onto the screen comes in under the bar too

Some apps open with a window the size of the screen without ever asking Windows to maximize it: they lay themselves out onto
the work area they found at start (which, before this bar claimed its edge, was one bar taller), or onto a screen remembered
from a maximized session. Windows only moves a window it maximized itself, so such a window kept its caption and its menu row
behind the bar - neither taken over by the bar nor uncovered.

The bar now reads "covers the work area" with a bar's worth of slack **while the window's caption sits behind the bar**: one
that stops up to 64 px short of an edge is laid out onto the screen just the same, and is taken over exactly like a maximized
window - caption off, let into the bar's lower edge, title and menus on the bar. A window that sits inside the work area and
merely stops short is one the user placed, and keeps the tight slack it had before.

A window that is the screen's width but clearly shorter than it (a player, a tool panel) is not taken over; the bar instead
fits it in under itself - down by what the bar takes, its height cut to what is left - too big to have been dragged there
(80 % of the screen on both axes), and so is a window nothing claims an edge over.

## 2026-12-27 — the menu the bar draws reads like the app's own menu

The bar draws an app's menu row itself, and its fly-out menus stood in for that app's menus while looking nothing like them:
38 px rows, the shell's own UI face, accelerator letters stripped off ("撤销" instead of "撤销(U)"), shortcuts set in a pale
12 px cut, separators taking a whole row of their own.

The menu now borrows the system's own metrics — `NONCLIENTMETRICS.lfMenuFont` (cached per scale) at a 25 px row, a 7 px
separator with air either side instead of a row, one font for both the label and its shortcut, and the accelerator suffix kept
with only its `&` dropped, since the bar draws text with `DT_NOPREFIX`. A menu that answers an app's menu now reads like that
app's menu: same face, same size, same row.

## 2026-12-27 — a maximized window really gives up its own title bar

**What a user saw.** With the bar on top and `顶栏不透明度` below 100 %, a maximized window showed its *own* caption — and its
own menu row — through the bar: two title rows stacked, one of them a ghost. The bar only parked the window's frame behind
itself, so the frame was still there to be seen.

**The frame comes off instead of being parked.** A window the bar answers for now loses `WS_CAPTION` for real (after giving
up `WS_MAXIMIZE`, so the frame is measured once and measured right), and it loses its Win32 menu as well — the bar draws that
row itself, and one left standing behind a see-through bar is a second row. The client area lands exactly on the bar's lower
edge, so nothing of the window is behind the bar at all, at any opacity.

**Everything comes back when the window gets its own bar back.** The green button, minimize, and every give-back path restore
the original style word *and* put the menu back on the window; a window that is not held never notices. The bar keeps re-taking
the frame — and the menu, which toolkits such as LCL put back on the window while they lay it out — each tick, in case an app
resets either. When the bar itself goes away the held windows are given everything back on the way out, so a restart of the
shell never leaves one sitting there stripped.

**One guard.** A held window is moved up so its (now empty) frame edge sits under the bar; that must not be mistaken for a
full-screen game by the auto-hide logic, so `fg_covers` skips windows the menu bar answers for.

## 2026-12-26 — the shipped defaults are the look this shell is developed on

A machine with no settings yet used to come up as upstream does: the bar at 100 % on the bottom edge, snapping off, mods
refused while elevated. The defaults now match what the shell is tuned to here, so a fresh install lands on the same look
instead of on something that has to be re-done by hand:

* `顶栏不透明度` starts at **70 %** (`OPACITY_DEFAULT`, was 100) — the see-through plate that keeps its icons and its labels;
  "reset colours and opacity" in Settings goes back to that value too;
* the bar sits on the **top** edge (`SIDE_DEFAULT = Side::Top`, was bottom);
* window **snapping is on** (`topbar-stick.txt` absent now means on, was off);
* **mods load while elevated** (`mods-allow-elevated.txt` absent now means on, was off) — the shell runs with UAC off on these
  machines, where every process is elevated and the old default dropped every mod without a word. A machine that keeps UAC on
  can write `0` and get the guarded behaviour back.

Nothing else moved: the style was already macOS (`Style::DEFAULT`), and the icon size, bar size, dock magnification, dock icon
shadow, desktop plate (76) and desktop font size (10 pt) already shipped at their current values. Language still follows
Windows' display language rather than being pinned.

## 2026-12-26 — the bar's transparency no longer dims what is on it

**What a user saw.** `顶栏不透明度` set the whole window's alpha, so at 90 % the icons and the labels faded with the
background — and at 70 % the clock and the tray were hard to read while the bar itself was still a flat slab.

**The frame is composed with its own alpha.** Both the primary bar and the ones on the other monitors now paint onto a
32-bit sheet (`glass`), and `UpdateLayeredWindow` hands the result over: the background at the strength Settings asks for,
icons at full strength. The drawing code is untouched — it paints the background first, `mark()` keeps a copy of it, and
`submit()` gives each pixel its alpha by comparing the finished frame with that bare background: a pixel the drawing never
touched is background and gets the slider's alpha; anything else — icons, hover pills, running dots — is content and stays
opaque, with a 32-step ramp so anti-aliased edges stay smooth. At 100 % the frame is opaque, exactly the bar that was there
before; below that the wallpaper shows through the glass and the icons do not move a shade. A layered window passes clicks
through fully transparent pixels only, so the bar still answers everywhere the background is drawn.

**Letters ride on what they sit on.** Pinning glyphs opaque rang every stroke in a pale rim at low opacity: an anti-aliased
edge is a partly-light pixel, and making it fully opaque leaves a halo the plate no longer explains. So `text` notes the box
of each string and what was under it before drawing (`glyphs_begin`/`glyphs_end` on the bar's own sheet only), and
`submit()` gives those pixels the alpha of what they were drawn on: on the plate a label fades exactly as the plate does, and
on a hover tile it stays solid with the tile. A lone private-use character — the search glass, a speaker, a battery, the
refresh arrow — is an icon drawn as a font glyph and is left solid like any other icon.

`apply_opacity` no longer calls `SetLayeredWindowAttributes` (that would switch the per-pixel frame off again): a change only
repaints the bars, which read the value when they compose.

## 2026-12-26 — the dock's pill is translucent glass, its icons are not

**What a user saw.** The pill at the bottom was a solid white slab: nothing of the wallpaper came through it, and the icons
sat flat on it. Where the bar can be dimmed (`顶栏不透明度`), the dock ignored that too — it drew a plain opaque frame.

**Two layers, one frame.** `paint()` used to draw the pill and its icons into a single opaque bitmap and `BitBlt` it to the
window, so anything translucent would have had to dim the icons as well. The dock is now a `WS_EX_LAYERED` window fed by
`UpdateLayeredWindow`, and a frame is composed from two 32-bit sheets: the glass (pill, hover tile, hairlines, peek sliver,
trash chip — GDI, full strength) and the glyphs (every icon, `DrawIconEx` into a cleared sheet, so GDI hands them over
premultiplied). `compose()` premultiplies the glass to `GLASS` (84 %) and lays the icons over it untouched — the icons keep
all of their colour, the glass lets the wallpaper through. The rounded corners remain the window's region; the soft shadow
Windows draws around a shaped window does not exist for a layered one, and a translucent pill reads against the wallpaper
without it.

**And a shadow under the icons, with a switch.** The shadow is the icons' own alpha, blurred (`sc(3)`) and dropped `sc(2)`,
laid on the glass under each icon — it follows the icon's shape instead of boxing it. `个性化 › Dock 图标阴影` turns it off
(`%ProgramData%\RustShell\dock-icon-shadow.txt`, on unless 0). No extra window and no extra pass: it is a cheaper frame than
the opaque one that was there before, because the glass is only premultiplied once.

## 2026-12-26 — the installer no longer loses to a running copy of `rs.exe`

**What a user saw.** Installing (or updating from the setup window) failed on machines where a search was running or the
boot tasks had not let go of the image yet: `rs.exe` was copied with a bare `std::fs::copy`, so Windows' "the file is in
use" came straight out as an installation error, and the search component was left half updated.

**The copy ends what holds it, then retries.** `install()` in `rust-search` now goes through `put()`: the `rs` processes
running the installed image are ended first (`stop_running` matches on the image path, so another folder's copy and the
installing copy in the payload folder are untouched), then the copy is retried for ~6 s on "in use" (32) and "access
denied" (5) — the same contract the launcher's own `put()` already had.

**`rs-mod-show.exe` failures are reported instead of dropped.** That copy was `let _ = put(...)`: a mod-pin launcher left
stale by an update showed up nowhere, not even in the warnings. It is killed first (it only lives long enough to post
its message) and a failure now lands in `install.log` and the warning count.

**"Restart RustShell" also restarts the mods' host.** It used to end and start the bar and the desktop only, so
`rs-launcher.exe` — which owns every mod window — kept the build it was started from until the next sign-in, and the
calculator (or any other mod) stayed on the old code. `restart_shell` now ends it as well, waits for it to really be
gone, and starts it again the way its logon task does; the open mod windows close with it and are reopened from the dock.
The automatic update itself is unchanged: `swap_all` renames the running exe aside and moves the new one in, so a running
program cannot block it.

## 2026-12-25 — a click on a desktop box no longer flashes the other boxes

**What a user saw.** Pressing a desktop box made every other box blink. The press was taken as the start of a drag, and
the end of a drag laid the icons out again, repainted the whole icon list and the whole frame layer — even when the
press and the release were in the same cell and the box had not moved at all.

**A drag that moved nothing does nothing.** `fence_move` and `fence_resize` return as soon as the button comes up in the
cell it went down in: no relayout, no list invalidation, no layer invalidation. A real drag still ends the way it did.

**A box that takes the accent repaints itself and the one that lost it**, instead of the whole layer window (which is
the whole virtual desktop): `fence_select` invalidates just those two rectangles. A click on a box's title went from
~250 ms of cpu in `rust-explorer` to ~78 ms, and no other box is painted at all.

## 2026-12-25 — the calculator opens in the mode it was left in

**What a user saw.** The calculator keeps its mode: leave it in the programmer window and `Alt+C` brings the programmer
window back. A click on the dock icon did not — the standard keys came up with the "程序" tab lit, because the tab reads
the saved mode while the keys belong to the window.

**One name per mode.** The three windows are now `计算器 标准`, `计算器 科学` and `计算器 程序`, and the tabs and `open_last()`
switch between those names. No window is called `计算器`, so a request for `计算器` — the dock pin, the bar's search field,
`rs-launcher --show 计算器` — finds no window and lands on the mod's `command "计算器" { open_last() }`.

**`--show <title>` runs a command of that name when no window has it** (`has_window` in `mod_ui.rs`, `run_mod_command` in
`rs-launcher.rs`). A real window title still wins, so `--show "计算器 科学"` opens that one window directly.

## 2026-12-25 — a dock icon that opens a mod's window

**What a user saw.** The calculator is a mod: `Alt+C`, the bar's search field and the window's own tabs were the only ways
in. A click on a dock icon would have been the fourth, and a dock icon is a pin, and a pin is a `.lnk`.

**Why a plain pin could not work.** The dock shows the Windows taskbar's pins and starts one the way Explorer does: the
shortcut's target with its arguments. A mod's window, though, is made by `rs-launcher.exe` on its own thread and lives in
that process, so a shortcut to the launcher would either start a second copy (which sees the running one and goes away) or,
if it pointed at the running launcher's exe, count as "already open" — the dock groups a pin with the windows of its target
exe — and a click would only raise the launcher's invisible window.

**`rs-launcher.exe --show <title>`** leaves the title in `%LOCALAPPDATA%\RustShell\mod-show.txt` and posts `WM_MODSHOW`
(`WM_APP + 32`) to the running launcher, which opens that window on its own thread; nothing running yet, it starts a
launcher and waits up to five seconds for it. The window lets the message through with `ChangeWindowMessageFilterEx`,
because a pin is started by Explorer while the launcher runs elevated. `scripts\pin-mod-dock.ps1 -Title 计算器 -Icon …`
writes the shortcut into the TaskBar folder and restarts the bar, which reads the pins once at startup.

**`rs-mod-show.exe`** (`src/modshow.rs` and `src/bin/rs-mod-show.rs`, listed in `payload.txt` so the installer and the
updater put it beside the launcher) is what the shortcut points at: the same request, in a program of its own with no
windows, because a pin that pointed at `rs-launcher.exe` would group with the running launcher — "already open" — and a
click would only raise its invisible window.

## 2026-12-25 — the programmer window is laid out like the Windows calculator's

**What a user saw.** The programmer window still ended with a plain `A B C D E F` row and a `0 . +` row, its four base
lines were two labels with two bases each, and every button was the same grey: a digit and a function were told apart by
reading them.

**A button can be shaded, a label can line up on the right, a row can weigh its children.** `button(text, tone)` takes
`num` (a digit), `fn` (a function) or `accent` (the one that is switched on) and paints it at another shade of the
background, the way the Windows calculator separates its keys; `label(text, "right")` puts a value against the right
edge; `wide(5, node)` takes five shares of a row's width (`row` shares it evenly otherwise), so a one-word button and a
long number fit on one line. `DrawTextW` with an empty string is skipped now: in a right-aligned box it took the launcher
down with an access violation in `user32`, and empty labels are the natural spacer for such a row.

**The programmer window follows that layout.** `HEX DEC OCT BIN` are four lines of their own with the current result
beside them, the base that is on is painted in the accent colour, then come the bit operators, the edit keys
(`↑ % CE AC ← ÷`), `A B | 7 8 9 ×`, `C D | 4 5 6 −`, `E F | 1 2 3 +` — the hexadecimal digits beside the decimal ones,
as in the Windows calculator — and the bottom row `( ) ± 0 . =` with `=` in the accent colour. `↑` brings the last result
back, `CE` drops only the number being typed, `±` flips its sign. The three tabs are shaded by the mode they open too.

## 2026-12-25 — the calculator grows scientific and programmer modes, and a keypad

**What a user saw.** `calc.rhai` was one window of `+ - * / %` and brackets. It also had to be clicked: typing a digit
did nothing on a numeric keypad, and `Enter` did not count as `=`.

**The expression engine learned the rest of a calculator.** `calc()` now parses `sum → term → power → unary → atom`, so
`^` exists and is right-associative (`2^3^2` is `512`); `π` (and `pi`), `e`, the prefix `√` (`√9`, `√(9)`), `sqrt(`, and
`sin cos tan asin acos atan ln log(=log10) exp abs(` are atoms of their own. A result that is not finite — `tan(90)` —
comes back as empty text instead of `inf`, the same way a parse error already did.

`calc_prog(expr, base)` is the whole-number twin for the programmer window: literals are read in the given base (or with a
`0x` / `0o` / `0b` prefix), and the operators are `+ - * / % & | ^ ~ << >>`. Division and remainder are `checked_*` and
shifts wrap with the count clamped to 0..64, so `1/0` and `1<<99` return empty text rather than panicking the launcher;
a digit the base does not have (`7` in base 2) is refused by `i64::from_str_radix` and also comes back empty.
`fmt_base(dec, base)` writes the same number in another base, which is what the two label lines under the field show.

**A mod window is now used from the keyboard like a calculator.** `WM_KEYDOWN` reads the numeric keypad (`VK_NUMPAD0..9`,
`* / - + .`), `Enter` as `=`, `Backspace` as `←` and `Delete` as `AC`; `WM_CHAR` routes a typed character to the button
whose text it is, with `* / -` standing for `× ÷ −` and a letter tried in both cases. With NumLock on a keypad key sends
both a key and its character, so the key branch stays out of the way when NumLock is on (`GetKeyState`) instead of the digit
counting twice. Both branches pass a 0-based leaf index to `fire()` — the click path already did, and the first version of
the key path passed the 1-based one, which pressed the button next to the intended one (`1` typed `2`).

**`calc.rhai` became three windows.** 标准 / 科学 / 程序 at the top switch between them (`hide` the other two, `show` the
one asked for, remember the choice in `mode`); `Alt+C` and the search card's `计算器` command reopen the last one. The keys
sit where the Windows calculator puts them: the edit keys (`% ( ) ←`, and `AC` in the scientific and programmer windows)
along the top like its `% CE C ⌫` row, `7 4 1` down the left, the operators in the right column, `0` under `AC` and `=`
along the bottom; the scientific window keeps its two function rows above all that. The programmer window adds a
`HEX DEC OCT BIN` row for the input base, `A`–`F`, the bit operators `<< >> & | ~ ^`, and two label lines that show the
current result in all four bases at once. The clear key is `AC` rather than `C`, so `C` can be the hex digit. Everything
else still lives in the mod's data file (`expr`, `dec`, `base`, `mode`), so a reload keeps the numbers.

**The launcher no longer dies when Alt+Space is somebody else's.** The global hotkey used to double as the single-instance
guard: `RegisterHotKey` failing put up a modal "Alt+Space is taken (is the launcher already running?)" box and returned,
which is what a user saw after another program (an IME, a screenshot tool) had taken the combination — and no mod ran at
all. Now a second instance goes away silently (the window class is the lock) and a failed hotkey is only logged, with a
background retry every 5 s until the key is free: mods, the topbar's search button (it posts `WM_HOTKEY` directly) and
everything else keep working meanwhile.

## 2026-12-25 — 0.12.10: a mod can draw its own window, and a calculator that does

**What a user saw.** Mods could put a number on the bar, rows in the search card, a message box on the screen — and
nothing else. A mod that is a small tool (a calculator, a converter, a launch pad) had no way to show buttons, because the
mod language could only reach the desktop through the few functions the API offered, and none of them opened a window.

**What was added.** Two blocks and a handful of node constructors:

```text
window "Calculator" 300 470 { col([ field(...), row([ button("7"), button("8") ]) ]) }
on_click "7" { save("expr", load("expr", "") + "7") }
```

`window` declares a window (title, logical size, content block); `show("...")` / `hide("...")` open and close it from any
block; `on_click` says what a button does by its text. The content block returns a tree of `col` / `row` / `label` /
`field` / `button` / `space` maps, which is a plain Rhai expression, so `if` and `for` work inside it. `mod_ui.rs` lays
the tree out (rows share their width, columns their height, so one window works at any size), paints it with the same
GDI+ rounded shapes, colours and fonts the store window uses, and turns a click into the matching `on_click` block.
A typed character does the same for a button whose text is that one character, which is what makes the calculator usable
from the keyboard.

**Why it is a separate module on the launcher's thread.** A block runs on a worker thread, and a window that other
threads own cannot be parented, focused or painted safely: `show()` in a worker only leaves a request and posts
`WM_MODUI` to the launcher, which builds the window on its own thread. The content block runs again on every draw, so what
the window shows is always the mod's current state — a mod keeps its variables in its data file (`save` / `load`) rather
than in a Rust-side copy that would go stale on the next reload. Loading mods again (an edited file) closes their windows:
a reopened window draws the new script instead of a block pointer into the old one.

**No permission.** The window is drawn by RustShell inside its own process: a mod still cannot read the screen, run a
program or touch a file outside its own three, so a window needs no entry in `// permissions:`. `calc(expr)` came along
with it — `+ - * / %`, brackets, decimals and the `÷ × −` the buttons write — because Rhai has no `eval` and a
calculator mod cannot add two numbers without one.

**The first mod that uses it: `calc.rhai`.** A window calculator in about 60 lines of script, in the store with the
others (`Alt+C` opens it; `=` copies the result). It is the example the README documents, and the reason the node set is
what it is: every control in it is a `field`, a `button` or a `row`.

## 2026-12-24 — 0.12.08: the Start list folds into its folders, and keeps what was started lately

**What a user saw.** The Start panel was one flat run of every shortcut the Start menu holds. A package that ships ten
shortcuts (360压缩 and its site, an installer per version, a debugger per compiler) filled the page with rows that repeat one
program, and the app you wanted was a scroll away; nothing remembered which apps are actually used.

**Why it was written that way, and what replaced it.** The list was built by walking the two `Programs` folders and pushing
every `.lnk` into one vector, sorted by name: the folder an item sits in was thrown away, which is exactly the structure
Windows' own Start menu shows as groups. Rows are now one per folder — a subfolder of `Programs`, or, for the shortcuts left
loose at the top of the tree, the program folder their targets point into (`lnk_target` + its parent) — and a folder of one
is not folded, because a row that opens into a single row costs a click and saves nothing. The two sources are merged by
name, so a `Start Menu` folder and the loose shortcuts that point into the same install (`Circuit Design Suite 13.0` and
`circuit design suite 13.0` from the two hives) read as one row instead of two identical ones.

A folder row carries the folder's own icon, or the first app's when it was folded by target folder, the number of apps it
holds and an arrow; clicking it opens the apps under it, indented one step, and several folders can stand open at once. The
row's members are ordinary app rows — Enter, right-click and the same launch path — so a group only changes what is drawn,
not what a click means. Search still lists plain apps: a folder row cannot answer a name query, and folding results away
under a row that must then be opened would cost a click per result. Opening or shutting a folder bumps a generation counter
that the filtered list is cached against, and the scroll and the selection are pulled back inside a list that just got
shorter.

**The empty space on the right became a place for what is used.** The panel grew from 560 to 800 logical px: the list keeps
452 and the rest is a card of the apps started from Start lately, three tiles across with the app's own icon and name,
newest first — the thing Windows puts under "Recommended", except that it lists what was actually started rather than
suggestions. Launching an app from the list or a tile moves it to the front; a right-click on a tile starts it again, shows
its shortcut, or drops it from the card; the wheel over the card does nothing, because that column does not scroll and a
list creeping under a pointer that is not on it reads as a glitch (the wheel's `lParam` is in screen coordinates, so the
panel asks for the cursor and maps it in). The record is `%APPDATA%\topbar-recent.txt`, one path per line, so it survives
a restart of the bar.

## 2026-12-24 — 0.12.07: the macOS menu bar let go of other screens, and the photo viewer grew tools

**What a user saw.** With the bar at the top in a macOS style, maximizing an application on a second or third screen made
it flicker, stop redrawing and stop answering the pointer; the same maximized window on the primary screen was fine, and
switching the bar to the bottom made it go away.

**Why.** Two places in the app-menu takeover worked from "the window in front" without asking which screen it stands on,
although the takeover itself (`take`) does ask and refuses windows on another screen:

- `growing` answers the LOCATIONCHANGE hook, and its caller locks the window (`LockWindowUpdate`) so it goes straight from
  its old shape to the one the bar gives it. A window on another screen was locked for a takeover that never came: it
  stopped drawing until the lock was lifted, and an app that lays itself out on every move spends that time unpainted.
- `follow_front` kept such a window in `HELD`: taken when it stood on the primary screen and then carried to another one,
  every tick put it back at the rectangle it had been taken at — across the desk — and the app maximized it again where it
  was, over and over.

**The fix.** Both ask `ours(win)` first: a window that stands on another screen is never locked, and one that has been
carried away is let go of in place (`give_back_here`: caption and frame back, maximized again on the screen it is on,
without moving it).

The same pass made the bar a single instance. Nothing stopped a second `topbar.exe` from starting while the shell's own
supervisor was bringing one up — a manual start, or an update that leaves the old process alive for a moment — and two bars
place bars on every screen and fight over the work areas, so windows are pushed between two rectangles. The bar now takes a
name at startup (`Global\RustShellTopbar`) and a second one leaves at once; the name goes back to the system when the
process ends, so a killed bar never blocks the next one.

The Start panel on a second bar opened in the middle of that screen, with its button standing at the left: it was centred on
the bar instead of hung off the button. It now follows the Start button of the bar it was opened from — centred when the
buttons are centred, at the edge when they are aligned left — and stays on that monitor.

**What 0.12.06 got wrong, and is undone here.** It read the same complaint as "these screens should reserve no strip" and
removed the reservation: a window maximized on a second screen then took the whole monitor and the bar floated over its
title bar, so the window had no visible caption to drag or double-click. These screens reserve their strip again; the
maximized window stops under the bar with its caption in place, and the flash it was meant to cure came from the app menu
above, not from the reservation.

**The photo viewer got the actions a picture usually needs.** Right-click, or a key: `H` flips it left to right, `V` top to
bottom, `C` copies it, `W` sets it as the desktop background, `R` goes back to the file, and the menu lists the same actions
with the keys beside them. A flip changes only the pixels on screen — the file is never rewritten — so a copy hands over
both the picture as it looks now (`CF_DIB`) and the path it came from (`CF_HDROP`, so pasting into an explorer window still
gives the file), and a flipped picture is written out (`%LOCALAPPDATA%\rs-shell\photo-wallpaper.bmp`) before it becomes the
background, which is otherwise handed to Windows as the original file. Every action says what it did in a short line for a
moment, because a copy makes no sound and a flip is invisible on a symmetrical picture.

A picture can also be turned, a quarter of a right angle at a time: `[` and `]`, or the two curved arrows in the toolbar, or
the menu. Every turn is made from the pixels the file was decoded into, not from the last version on screen, so eight presses
come back to where it started, crisp, without a layer of resampling and without a canvas that creeps outwards; the quarter
turns move whole pixels and lose nothing, a 45° step is resampled once, and the canvas grows to hold the corners, which are
filled with the style's background. The status line names what has been done ("45° to the left", "mirrored left to right",
"file untouched") and keeps reporting the file's own resolution, not the size of the canvas a turn has grown it into.

It also has a toolbar now: a strip above the picture with the same actions as buttons — previous and next, zoom out, zoom in,
fit, 1:1, the two flips, the two turns, back to the file, copy, wallpaper, delete — drawn in the shell's own plate and colours
(rounded hover plates that go square with a square style, glyphs from Segoe Fluent Icons / MDL2 Assets, the flip and turn
arrows from Segoe UI Symbol, which has both pairs), dimmed when there is nothing to do, separated into groups, and dropped
from the right when the window is too narrow for them. A plate under the button the pointer rests on says in words what that
button does, and the key that does the same, because an icon alone is a guess; it is drawn in the window, so it needs no
tooltip control and no second window. The status line under the picture reports what the last action did, and otherwise what
the picture is: format, file size, resolution, whether it is shown flipped or turned, and at the right where it stands in the
folder with its zoom. The picture is clipped to its area, so a zoomed one no longer runs under either strip, and the field
behind it follows the style instead of being a fixed graphite.

## 2026-12-24 — 0.12.06 (withdrawn): no strip on the other screens

**What a user saw.** On a monitor other than the primary one, maximizing a window made it flash and jump between two
sizes; on the primary screen the same window was fine.

**Why.** Each per-monitor bar reserved a strip of its own screen (`SPI_SETWORKAREA` with the monitor's top edge pushed
down by the bar's height) so that a maximized window would stop below the bar. On the primary screen that reservation is
confirmed by the shell's appbar registration, so Windows and the shell agree on one rectangle. On a screen with no appbar
registered, a maximizing application does not read that reserved strip back: it maximizes to the monitor, gets trimmed to
the reserved work area by us, maximizes again — two rectangles chasing each other, which is the flashing.

**The fix.** These bars reserve nothing now: a window maximized on a second screen takes the whole monitor and the bar
floats over it, the way the dock already behaves. Only the primary screen keeps its strip, where the shell answers for the
appbar. The same pass also stops a maximized window from being read as "fullscreen" on those screens (it now covers the
bar's own band, which used to hide the bar), gives back a strip an earlier version left on those screens, and sends the
minimize / restore animation to the button on the screen the window lives on instead of across the desk to the primary
bar.

**Withdrawn.** The release was pulled and the reservation is back (see 0.12.07): taking the whole monitor left a maximized
window with no caption the user could see or reach, and the flashing it was meant to cure came from the app menu reaching
for windows on those screens. The two parts that still stand are kept — a maximized window there is no longer read as
"fullscreen", and the minimize / restore animation goes to the button on its own screen.

## 2026-12-24 — 0.12.05: the calendar was drawn twice as large as its panel on a scaled display

**What a user saw.** On a Windows 11 laptop (display scaling 125 %) the month in the clock panel came apart: the day
numbers and their lunar lines spread out past the right edge — the Saturday and Sunday columns were gone — the last week
was drawn below the "Notifications" heading, and today's accent square sat on a day that was not today. The same build on
a Windows 10 desktop at 100 % was correct.

**Why.** `r()` already multiplies its four arguments by the display scale. `cell_of` hands the painter a cell that has
been through it, so building the number's rect with `r(cell.left, cell.top + 3, …)` scaled it a second time: at 100 %
(scale 1.0) that is the identity and nothing showed; at 125 % the whole grid was laid out at 1.56× inside its own panel
and clipped, while the headers, the rule and the accent square, which use each rect once, stayed put.

**The fix.** `day_num` and `day_lunar` build both rects from the cell's own edges and add only `sc()`-ed offsets, so the
cell is scaled exactly once. A unit test lays out December 2026 at 150 % and asserts every number keeps its column and
every cell and its two lines stay inside the panel.

## 2026-12-24 — 0.12.04: an install put the exes back but not the logon wiring

**What a user saw.** After the 0.12.03 fix was installed on the machine that had been looping, RustShell ran, but the
desktop at the next sign-in was still the stock Windows one — icons, taskbar, nothing of ours. Starting `rs-shell.exe`
by hand brought the RustShell desktop up at once.

**Why.** Two values decide whether the overlay owns the desktop, and only the *rust-explorer* install writes them:
`HKCU\Software\rs-shell\ReplaceExplorer = 1` (`--overlay` hands the desktop over only while it is 1) and the `rs-overlay`
task (`rs-shell.exe --overlay`, the single thing that starts all of this at logon). Breaking a restart loop by hand means
removing that task, and an update — a new zip over `Program Files`, or "update all" — replaced the exes without putting
it back. `rs-shell` without arguments is a different path: shell mode spawns the bar and `rust-explorer.exe --desktop`
without consulting either value, which is why the manual start "fixed" it.

**The fix.** `rs-shell --ensure` writes the missing wiring and nothing else: `ReplaceExplorer` when it is not 1, the
`rs-overlay` task when it is absent or does not start *this* exe with `--overlay` (same definition the install writes:
this user, at logon, never elevated; the HKCU Run entry as the fallback), and it clears a cool-down marker left by a
build that kept dying, which would otherwise mute the copy installed now. It does nothing at all while
`rust-explorer.exe` is not next to it — then Explorer's desktop is the right one.

**Where it runs.** `install_plugin` calls it after every install and update (`overlay_sync`, a warning if it fails), so
"update all" repairs a machine whose task had been removed. `RustShell.exe ensure` does the same for a copy replaced by
hand, which is how the zip gets installed.



## 2026-12-24 — 0.12.03: a Run key that Windows tolerated and `start` did not
**What a user saw.** On a Windows 11 machine, after the update, RustShell kept restarting itself; signing out of
`rs-shell.exe` in Task Manager made the system behave, starting it again brought the loop back, with a dialog in the
foreground: *Windows cannot find 'C:\Program'. Make sure you typed the name correctly, and then try again.*

**What that dialog is.** `cmd /c start` cuts its command line at the first space. A Run key may hold an unquoted
`C:\Program Files\Vendor\App.exe` — Windows itself starts those fine, `start` does not, so it looks for `C:\Program`.
This machine's own HKCU Run has six of them (OneDrive, DingTalk, 360画报, WorkBuddy, yuntun, and an Epson status agent
under HKLM's 32-bit key). `rs-shell` replays those keys at logon, in `run_shell` and again in `start_autostart` after
Explorer is ended, and it passed the line through as it came.

**The fix.** `start_command()` quotes the executable on its own and leaves the arguments as they were; a line that is
already quoted is passed through untouched, and one that is not an `.exe` we can tell apart (scripts, URIs) is left
alone as before. Both call sites use it. Unit test: `quotes_an_unquoted_run_line`.

**Why the loop, and the fuse.** `rs-shell` gives the bar four tries (`supervise`, `overlay_watch`) and then hands the
session back to Explorer and exits. Anything that starts it again — `Winlogon\Shell`, the `rs-overlay` task — begins
the same round, so "giving up" was undone by the next start. It now writes `%LOCALAPPDATA%\rs-shell\gave-up.txt` before
exiting, and a copy started in the next five minutes waits the cool-down out without touching the bar at all; thirty
seconds of a bar that stays up clears the marker, so a one-off crash still recovers.

**Two more of the same kind.** `rs-shell --enable` wrote `Winlogon\Shell` without quotes — the same unquoted path, one
key higher, and Windows retries *that* on every sign-in. It quotes now. And `topbar`'s "the files on disk are newer than
this bar" test compared the strings (`v0.12.02` vs the crate's `0.12.2`), so a bar started from a release whose tag is
spelled out offered to restart on every start; it compares the numbers, like the rest of the updater.

## 2026-12-24 — topbar: a paired device's battery on the bar

**What a user asked for.** The level of the Bluetooth mouse, keyboard or headset should sit on the bar, next to the
volume and the laptop's own battery — the numbers Windows shows in "Bluetooth & other devices".

**Where the number actually lives.** The obvious source, the device association (AEP) property store, answers nothing:
`System.Devices.BatteryLife`, `BatteryPlusCharging` and the rest come back empty on every endpoint of a real machine,
while Settings still shows "M96BT2 51%" and "MINISO-A18 70%". The value the system page displays is the device node
property `DEVPKEY_Bluetooth_Battery` ({104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2), a one-byte level the stack writes
from the GATT battery service or from AVRCP. `--bt-props <filter>` (endpoint view, or `container:` for the container
view) stays in the binary as the way to see that on another machine.

**Reading it.** cfgmgr32 is not in `windows-sys`, so `btbat.rs` declares `CM_Get_DevNode_PropertyW` once (raw-dylib).
Two things about it cost time: its `PropertyType` is an *out* parameter (a pointer, not the value the SetupDi style
takes), and a node that belongs to a switched-off device has to be located with `CM_LOCATE_DEVNODE_PHANTOM`, or the
locate answers CR_NO_SUCH_DEVNODE. The size-query pass with a NULL buffer answers CR_BUFFER_SMALL rather than a size,
so the value is read in one call into a 16-byte buffer and interpreted by the type that comes back (the level arrives
as a byte, not a dword).

**Why three passes, and the bug underneath them.** Enumerating the ids and reading the level took three passes in a row and
answered a different set each time (3 devices, then 1, then 2). The cause was not cfgmgr32 dropping phantom nodes as first
assumed: `CM_Get_Device_ID_ListW` hands its ids out back to back inside one buffer, and the slices cut out of it were passed
straight to `CM_Locate_DevNodeW` with no terminator. The locate then read on into the next id and answered CR_INVALID_DEVNODE
(0x1e) — which is also why the same device was there in one process and gone in the next, and why every property read failed
with it. Each id is now copied out with its terminator (`z`), and twelve reads in a row answer the same four devices. The
three passes stay: they are cheap, and they still cover an enumeration that loses a node.

**Connected, not merely paired.** A paired device that is switched off keeps its nodes, and the last level it reported, in the
device tree — the row Windows' own page shows — and that row must leave the bar. Nothing in the tree says whether the device is
on: a paired-but-absent headset locates with and without `CM_LOCATE_DEVNODE_PHANTOM`, carries `DN_STARTED`, and answers the same
`DEVPKEY_Device_IsPresent` byte as the headset that is playing (checked side by side on this machine, node by node, key by key
via `--bt-keys`), so no node flag can be used for this. Neither does the registry: `BTHPORT\...\Devices\<addr>` keeps
`LastSeen` / `LastConnected` and nothing boolean. The one answer that is a real answer is the one the stack gives per address:
`BluetoothDevice` / `BluetoothLEDevice` `FromBluetoothAddressAsync` and then `ConnectionStatus` — the flag Settings prints as
"Connected" instead of "Paired". The association store's `System.Devices.Aep.IsConnected` says the same thing, but its query
stalls for tens of seconds at a time on this machine (it ends up queued behind an earlier query and never returns), and a bar
cannot wait for that; the per-device call takes a few milliseconds once the stack has the device objects, and every paired
address is asked on a thread of its own every two seconds, so the set is fresh without touching the store. A read keeps only the
rows whose address is in that set; `fold` then drops a cell the moment its address leaves the set, so a headset that is switched
off disappears instead of lingering at its old level, and only a device that is still connected but was missed by one pass keeps
the level it had, so a cell cannot blink. The half-hour memory stays as the outer bound for an address that never comes back.
What this machine shows today is one cell — the headset that is playing, `SANSUI 100%` — where it used to show four.

**Reacting to a device coming or going.** `watch`, from the bar's once-a-second timer, re-asks the stack off the window thread
(that is the two-second refresh above) and starts a level read the moment the set of addresses changes, which is what makes a
cell appear within a couple of seconds of a headset being switched on and vanish as soon as it goes away. The window procedure
also answers `WM_DEVICECHANGE` (DBT_DEVNODES_CHANGED) where the system sends it: that broadcast is not delivered to this window
on the machine this was built on — checked with `RUSTSHELL_BT_LOG`, which writes every device event and every read to a file —
so the watch is the path that does the work, and the message is kept for the machines that do send it. For ten seconds after
either, the bar reads every second (never more than three times a second: the notifications arrive in bursts), because a headset
publishes its level a moment after it connects.

**On the bar.** The system pill gained one cell *per device*, between the volume and the machine's battery: the glyph of
that device and its level, lowest level first. A cell is only there while a device reports a level, so a desktop spends no
width on it; `SYS_BT` is counted per device by `sys_w()` and by the hit test, and each cell is its own hover key
(`BT_I - n`) so the tooltip names the device under the pointer ("M96BT2 51% · keyboard"). A click opens
`ms-settings:bluetooth`, the page that explains the numbers. At most four cells are drawn: the four lowest levels are the
ones worth watching, and a bar cannot give away its whole width. A hairline opens every cell and one closes the run before
the machine's battery — "100%" next to "100%" reads as one number otherwise, and a run glued to the volume reads as part of
it. The hairline is the bar's own mark, the one already standing between the app buttons and the tray (`pal().line`, one
pixel wide, eighteen units long, centred: `hair_v` / `hair_h`), so a separator looks the same wherever it stands; it is
counted by `sys_w()`, owns no hover key of its own, and runs across the side bar too. A worker thread re-reads every 15 s
while nothing moves, and repaints the bar when the list changed.

**Colour.** The glyph carries the level: green from 30% up, the system amber between 15% and 30%, red below 15% (`bt_col`,
checked by a test at the two boundaries, which belong to the friendlier band). Each signal colour is pulled a little towards
the bar's own background (18% green, 24% amber, 10% red): at nine pixels a pure green or amber glows, and the amber would
read as white. The percentage itself stays in the bar's text colour — a red number and a red glyph next to each other turn
the cell into a warning label, and the glyph already says how bad it is.

**Which icon a device gets.** The glyph has to say what the device is, and a paired device is often switched off, so its
nodes are phantom and a devnode walk reaches no children. Three sources, in order: the service GUID in the node's own id
(A2DP, AVRCP, hands-free, headset → a headset glyph); the class of the HID collections the device tree keeps for its
Bluetooth address (the address is in the *parent* key's name — `..._Dev_VID&0232c2_PID&6621_REV&0001_e4002d3d6868&Col01`
— while the instance below it is only a location like `9&af38037&0&0000`, which cost one wrong guess); and, for a BLE
keyboard whose HID collections the tree keeps without an address ("ConvertedDevice"), the device name. That is how the
machine's four devices come out as keyboard 51%, headset 70%, headset 100%, keyboard 100% — the same icons Settings shows.

## 2026-12-23 — topbar: the bar's menu without the Personalization shortcut

**What changed.** The bar's right-click menu lost its "Personalization" entry: Windows Settings is right above it and
opens the same app, so the row only added one step. The items below it moved up; the optional "Remove Windows junk"
row (shown when purge is installed) sits above "Close the bar" as before.

**A bug found while moving it.** That optional row was inserted at index 4 and recognised again by its index in the
callback (`if pu && i == 4`). With one row gone the numbers shift, so the row and its action are now inserted and
picked at index 3, next to the item they follow.

## 2026-12-23 — topbar: a menu on the other monitors' bars too

**What a user saw.** Right-clicking a bar on a second monitor did nothing at all: `second.rs` handled only the left and
middle buttons, so the window procedure fell through to `DefWindowProcW`. Even if it had called the existing menu code,
the panel is placed from the primary bar's edges (`pop_y`, `GetSystemMetrics(SM_CXSCREEN)`), which would have put it on
the primary monitor, hundreds of pixels away from the click.

**The fix.** The menu got a third anchor next to "hang from the main bar" and "stand on the dock": `fly::menu_on` takes
the bar's own screen rect and whether it stands at the monitor's top (`MENU_FRAME`), and `toggle` then places the panel
against that rect, clamped to that monitor's screen instead of the primary one's width. `context_menu_on` and
`app_menu_on` reuse the primary bar's item lists and callbacks, so both menus behave the same everywhere. The second
bar's window procedure now handles `WM_RBUTTONDOWN`: a window button opens its list menu, anything else opens the bar's
own menu.



**What a user saw.** Collapsed to icons, the sidebar's ten pages were a row of symbols with no way to
tell what they open short of clicking each one. The tooltip machinery already existed, but it was wired to
exactly one thing: the "suspicious" cell of the Processes table.

**The fix.** `model::nav_hint` gives each page a one-line explanation ("Live CPU, memory, disk, network and
GPU graphs, with the details behind them"), and `on_mouse_move` now maps any hit on the sidebar to a tip: a
page icon shows `label — hint`, the hamburger shows whether it collapses or expands the bar. The row-cell
branch is unchanged.

One visual fix came with it: the tooltip panel had a fixed 430 px width, which for a single short line was
a mostly empty slab. It now measures the text and adds the padding, still capping at 430 px so the long
"suspicious" reasons keep wrapping where they used to.

## 2026-12-23 — desktop boxes: rounded corners that are actually round

**What a user saw.** Zoomed in, the corner of a desktop box was a staircase: the title band's round corner
and the hairline frame were cut as whole pixels, because both were filled through a region
(`CreateRoundRectRgn` + `FillRgn`/`FrameRgn`). The resize tick in the bottom-right corner was a square
patch sitting on the round corner, and it stuck out past it.

**Why GDI+ straight into that window was not the fix.** The box window is colour keyed
(`SetLayeredWindowAttributes(..., LWA_COLORKEY)`), which is one bit of transparency: a half-covered pixel
drawn there is blended towards the key colour, so on a light wallpaper the edge reads as a *thicker hard
edge*, not a softer one.

**The fix.** `ui::Layer` rasterises the shapes into a 32 bpp ARGB bitmap with GDI+ (anti-aliasing on,
pixels offset by half a unit), then writes it out pixel by pixel: nothing drawn becomes the key colour,
fully covered stays opaque, and every partly covered pixel is mixed with the wallpaper pixel it covers,
read through `GetPixel` on the wallpaper bitmap the desk already keeps. `fence_paint` builds one layer per
paint over the clip box only, draws the band, the frame, the scrollbar and the grip into it, flushes it,
and then draws the labels as GDI text on top (ClearType needs the device, not a bitmap). On a live
wallpaper, where the picture behind the desk is a window and not that bitmap, the edge keeps the old
key blend.

Three details that matter for how it looks:

1. The 1 px frame's path sits half a pixel in from the edge, so the line lands on one pixel instead of
   spreading over two half-lit ones (measured: `rgb(45,45,47)` on a single column either side).
2. The grip keeps its patch, but the patch is cut with the box's own radius on its bottom-right corner,
   so it fills the wedge the round corner leaves instead of sticking out into the wallpaper.
3. The grip's three dots are drawn in the palette's dim colour, so they read on the dark patch.

If GDI+ hands out no bitmap the paint falls back to the old region drawing (`flat_paint`): hard corners,
but the boxes are there and clickable rather than missing.

## 2026-12-23 — 0.12.01: a delete the bin guard refuses goes through Explorer, and the window refreshes itself

**What a user saw.** On this machine every permanent delete from the bin window failed with "Access denied (os error 5)"
while the file system itself was fine: a filter in front of `$Recycle.Bin` refuses writes to files that are already
there, and it refuses them by *process*, not by user -- the same delete issued by a process that Explorer started
succeeds. Separately, the bin changed behind the window's back never showed up until F5 (stock Explorer has the same
habit here), so a delete done elsewhere, or one this window had to hand over, left rows that were no longer true.

**The fix.**

1. **A hand-over instead of a refusal.** When a delete is refused with access denied, the paths go into a request file
   (`%TEMP%\rustshell-purge.req`) and this exe is started by `explorer.exe` with no arguments; `main()` sees the
   request first (`run_shell_job`), deletes, writes the answer, and exits without a window. No new binary, no installer
   change, and the window's own privileges are untouched. `empty_all` uses the same path for whatever survives its own
   pass, so one hand-over cleans a whole bin instead of one refusal per item.
2. **The answer is not trusted, the disk is.** The guard has answered a hand-over with "OK" while leaving the file in
   place, so `via_shell` ignores the answer's contents: after each hand-over it stats every path, and what is still
   there gets one more hand-over. The child verifies too, and reports "still there" rather than a success it did not
   carry out. `each` and `empty_all` decide what left by `symlink_metadata`, never by the answer's word.
3. **The window refreshes itself when it comes back.** `WM_ACTIVATE` (throttled to once per 2 s, skipped while a read
   or empty is running) has a worker list the bin again, diff the `$I` set against the rows, and only when something
   differs post `MSG_RESYNC`: rows are added and removed, the order is kept, the selection is kept, and the header's
   icon and counts follow. No F5.
4. **A 刷新 button, and F5 now means the same thing.** The header gained a fifth pill between "全部还原" and
   "清空回收站"; it and F5 both force the diff above (no 2 s throttle), the header says "正在刷新…" while the worker
   looks, and the button greys out until it is back. F5 used to re-read the whole bin from scratch, which on 46 000
   items threw the list away and re-streamed it; the diff lands the same truth in about a second and keeps the
   selection.

Measured on this machine, bin of 46 200 items:

| Step | Result |
| --- | --- |
| Delete 2 items (both refused in-process) | handed over, Explorer's child deleted all 4 files, list updated, no dialog |
| Hand-over round trip, 4 paths | 3.4 s (one exe start included) |
| Refresh after the bin changed behind the window | rows appear/disappear on the next activation, ~1 s, no F5 |
| 刷新 button with a new item in the bin | row on top in <1 s, selection and order kept, header back to the count |

**Also in 0.12.01.** The Settings window now closes itself once RustShell has been asked to restart. It used to say
"正在重启 RustShell…", wait six seconds, and stay open — after an update that meant an old program showing old files
next to a shell that had already been replaced, with nothing to tell the user it was safe to close by hand. A second
timer (1.2 s) posts `WM_CLOSE` after the request; the line is readable, then the window goes. If the request itself
fails the window stays and says why.

| Step | Result |
| --- | --- |
| 关于 → 重启 RustShell, measured on the deployed build | line drawn at +0.4 s, window gone by +2.4 s, desktop and dock back by +6 s |

## 2026-12-23 — 0.12.01: the Recycle Bin paints its first row in 0.3 s

**What a user saw.** With a bin of a few tens of thousands of items the window sat on "Reading the Recycle Bin…" for
about nine seconds, and then everything appeared at once. The list was never usable before the whole bin had been read.

**Why.** Three things added up, and one of them was an own goal: `list()` read every `$I` file *and* stat every `$R`
file on one thread, collected the lot, and only then handed it to the window (`WM_LOADED`).

Measured on this machine, on the user's own bin (44 500 items over two drives):

| Per item | Cost |
| --- | --- |
| `read_dir` of a bin folder, with each entry's `is a folder` bit (44 000 entries) | 25 ms total |
| one `stat` of a `$R` file | 85 µs → 2.3 s for the bin |
| one read of a `$I` file | 101 µs → 2.8 s for the bin, single-threaded |
| the same reads on 8 threads | 1.45 s (1.9×); 16 threads changed nothing |

**The fix.**

1. **The rows stream.** A pool of readers parses the `$I` files on every core (capped at 8, the number this machine
   stopped gaining at) and hands them over in batches of 48; the window takes a batch on a 50 ms timer and repaints.
   The list is clickable while the rest is still arriving, and the header counts what is left ("Reading the Recycle
   Bin… 1920/44 568"). The order settles once, when the last reader stops.
2. **No stat per item.** Every `read_dir` entry already carries its attributes, so the "is a folder" bit that decides
   the icon comes out of the same listing the scan was doing anyway. Verified against a real stat over all 33 841 `$R`
   entries: 0 mismatches. That is 2.3 s of the nine removed outright.
3. **The row list is indexes.** `ITEMS` holds positions into `ALL` instead of cloned items, so a streaming tick costs a
   walk over the items and no allocation -- which is what made re-applying the list 20 times a second affordable.

| Recycle Bin, 44 500 items | Before | After |
| --- | --- | --- |
| First row on screen | 9.08 s | **0.33 s** |
| Everything listed (order settled) | 9.34 s | **3.41 s** |
| Threads doing the file system work | 1 | up to 8 |

Medians of three runs each, old and new binaries, driven by a script that reads `LVM_GETITEMCOUNT` through
`SendMessage` every 25 ms until the count stops growing.

## 2026-12-23 — 0.12.00: a pass over what the shell costs to show itself

Nothing here adds a feature. Every process was timed where its cost actually lands — the dock over a sweep of the
pointer, a folder as it opens, the details list as it repaints and scrolls, the desktop as it repaints, the top bar and
the shell while idle, the settings window as it starts — and the expensive parts were fixed or, where the code was
already reasonable, left alone with the number to prove it.

| Where | Before | After |
| --- | --- | --- |
| Explorer opens a folder (`C:\Windows\System32`, 5035 items, to a painted window) | 465 ms | **218 ms** |
| Details list, full repaint of 5035 rows | 11.83 ms/frame | **6.36 ms/frame** |
| Details list, scroll one row | 13.10 ms/row | **7.12 ms/row** |
| Go up one folder (incl. rebuilding the left pane) | 88 / 9 / 99 / 90 ms | **16 / 6 / 33 / 21 ms** |
| Desktop, full repaint (1920×1080) | 60.9 ms/frame | **51.0 ms/frame** |
| Dock, frame-to-frame difference while the pointer sweeps it | 25.7 (28 torn frames) | **5.0 (11)** |
| top bar idle | 0.6 % CPU, 53 MB | unchanged — already cheap |
| `rs-shell` idle | 0.00 s / 10 s CPU, 8.9 MB | unchanged |
| Rust Settings, cold start to window | 70–97 ms | unchanged — not worth touching |

All numbers are medians over repeated runs on the same machine (1920×1080, 100 % scaling), measured by scripts written
for this pass that drive the real binaries through `PostMessage`/`RedrawWindow` and time the work with a stopwatch; the
dock row is the capture-and-count harness described below.

### The dock no longer blinks as the pointer runs along it

**What a user saw.** Moving the pointer over the dock's icons made the whole pill flash: the bar went blank for an instant
on every step from one icon to the next.

**Why.** `paint()` drew straight into the window's DC: the panel's fill and rim went to the screen first, then each icon in
turn. A hover crossing invalidated the entire window (`InvalidateRect(hwnd, null(), 0)`), so every crossing put a frame on
screen that was still being composed — the pill without its icons. Moving along the row produced a burst of those.

**The fix.** The frame is composed into a memory DC the size of the pill — a bitmap kept between frames, since hovering
repaints the pill constantly — and reaches the screen in one `BitBlt` at the end of `WM_PAINT`. Nothing half-drawn can be
seen any more, whatever invalidates the pill.

**Measured.** A capture harness grabbed the pill every ~17 ms while the pointer swept the row (a DIB `BitBlt`, no
`System.Drawing`), then counted, per frame, the pixels that can only be an icon (saturated or near-black; the panel is a
low-saturation grey). Old build: 148 frames, 28 frame-to-frame jumps over 3× the median, one frame with the icon count at
36 % of the median — the flash itself — and a largest frame-to-frame difference of 25.7. New build: 151 frames, 11 jumps,
no frame below 97 % of the median icon count, largest difference 5.0. Both runs swept the same row with the same pointer
speed and the same icons.

| File | Change |
| --- | --- |
| `plugins/topbar/src/dockbar.rs` | `back_buffer()` + `BACK` (a memory DC and bitmap kept per size); `paint()` composes into it and `BitBlt`s once at the end |

### A folder opens before its left pane is built

**What a user saw.** Nothing was wrong exactly, but the window took half a second to appear on a folder with thousands of
entries, with the disk quiet — the work was not the folder.

**Why.** `WM_CREATE` built the navigation tree inline: `ui::nav_init` took 317 of the 401 ms spent in `WM_CREATE`. Inside
it, the first `SHGetFileInfoW` drags the shell's system image list into this process (about 68 ms), the first
`SHGetKnownFolderPath` per folder id resolves through the shell (about 77 ms), and the device, network and Control Panel
icons cost another 126 ms — all before the window was made visible.

**What it does now.** `ui::nav_attach` in `WM_CREATE` only records the panes; `WM_NAVBUILD` (posted, so the message queue
returns first) runs `nav_init` and re-lays the tree. The window is on screen and the folder's rows are listed while the
pane is still filling. `known_dir` also keeps its answer for the life of the process, and `portable_devices` for three
seconds, since the left pane asks for all seven known folders every time it is rebuilt and "This PC" enumerated its
children on every shell repaint.

### The details list stops asking Windows the same questions per row

**Why it cost.** Each row, on each paint, sent eight messages to the list control to learn the column widths, the image
list and the icon size — then created and destroyed a brush for its stripe, and rebuilt its date, type and size strings
from scratch. A 5035-row repaint did that 5035 times.

**What it does now.** One `PAINT` record is filled at `CDDS_PREPAINT` and dropped at `CDDS_POSTPAINT` (the metrics are the
same for every row in a frame), one stripe brush is reused, and the formatted strings are kept per text in `LTEXT`
(the date only re-reads "today" once a second; the table is dropped past 4096 entries so a renamed or resized folder does
not keep stale text).

### The blur under a desktop name is made once per name

**Why it cost.** Every desktop repaint drew each name and then blurred it four times for the shadow, at the font's size.
The mask depends only on the name, the label box and the font — so a repaint of an unchanged desktop repeated work whose
answer could not have changed.

**What it does now.** `soft_shadow` keys the finished mask on (name, label box, font signature — height, weight, italic
and face name read back from the DC's font) and keeps the premultiplied result; a hit copies it and blends. A change of
font or of font size changes the key, so the shadow still follows the text it belongs to, which is the whole point of
computing it from the DC's current font.

### `opt-level = 3` was tried and rejected

Built `rust-explorer` alone with `CARGO_PROFILE_RELEASE_OPT_LEVEL=3`: 1,861,632 B against 1,449,984 B for `"s"`, and
slower where it counts — 6.71 ms/frame repaint, 8.55 ms/row scroll, 269 ms start against 6.36 / 7.12 / 218 for `"s"`.
The profile stays `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.

### Timing the code instead of guessing at it

`mark(what)` writes a microsecond stamp to `%TEMP%\rust-explorer-start.log` when `RS_START=1` is set, and is called at
every stage of startup (COM and DPI init, chrome, navigation pane, list creation, view applied, directory read, first
paint) and at `chrome paint`, `nav paint`, each row's `qa`/`known` row and the left pane's build. It is what showed that
`WM_CREATE` was the cost rather than the directory read, which the profiling-by-feel earlier had assumed.

| File | Change |
| --- | --- |
| `plugins/rust-explorer/src/main.rs` | `mark()` startup tracing behind `RS_START=1`; `WM_NAVBUILD` (`WM_APP + 13`) with the left pane built after the window shows; `known_dir` memoised per process; `portable_devices` cached for 3 s |
| `plugins/rust-explorer/src/ui.rs` | `PAINT`/`LBRUSH`/`LTEXT` frame caches with `cached_date`/`cached_kind`/`cached_size`; `nav_attach`/`nav_init` split; `SHADOWS` mask cache in `soft_shadow` |

## 2026-12-23 — 0.11.11: a folder opens at the speed of its names, and the calendar reads in Chinese

### A folder's size comes when it is looked at

**What a user saw.** Opening a folder that holds many subfolders (a package folder, `C:\Windows\System32`, a drive with
dozens of project folders) took seconds, and the disk lit up while the window was already usable: the listing walked every
subfolder recursively as soon as the rows existed.

**Why it was there.** `load()` called `folder_sizes()` with every folder row: a background thread then did a full
`read_dir` walk of each one and posted each total back. The number was only ever painted in the details list — the icon
views showed nothing — so most of that walking was spent on numbers nobody was looking at.

**What it does now.** Sizes are asked for, not assumed:

- the listing itself walks nothing: `load()` only pre-fills the folders an earlier visit already measured (the cache is
  keyed by the folder's last write time, so a folder that changed is measured again);
- the details view asks for the folders it is *showing* (timer 13, the visible range from `LVM_GETTOPINDEX` /
  `LVM_GETCOUNTPERPAGE`), so scrolling into view is what starts a walk, one folder at a time;
- picking a folder (`LVN_ITEMCHANGED`, newly selected) asks for that folder at once — this is what fills sizes in the
  icon views, which show no size column of their own;
- a single walker thread works through a queue (`SIZE_QUEUE`), drops jobs whose listing is gone (`GEN` era), and keeps a
  folder that was asked twice out of it twice;
- the details list now draws a folder's size once it is known (`ui.rs` used to paint files only), and leaves the cell
  empty until then.

**Measured here.** Window visible, sizes not yet walked: `C:\Windows\System32` 597 ms, `target\release` 634 ms,
`G:\BaiduNetdiskDownload` 605 ms (start to a visible window, process cold). In the details list the visible folders get
their numbers a moment later; the rest only when they are scrolled to or picked. `cargo test -p rust-explorer`: 46 passed.

| File | Change |
| --- | --- |
| `plugins/rust-explorer/src/main.rs` | `Row.sized`; `row()`/every row literal; `load()` pre-fills from the cache and only calls `size_visible()`; `folder_sizes()` replaced by `DIRSIZES` cache + `SIZE_QUEUE` + one walker; `size_visible()`, `size_pick()`, `size_prefill()`; timer 13; `WM_DIRSIZE` marks the row sized; `GETDISPINFOW` shows a folder's size only once known |
| `plugins/rust-explorer/src/ui.rs` | `list_draw` carries `sized` and paints a folder's size when it is known |

### 农历 and festivals under the calendar's days, in Chinese

**What a user saw.** The calendar was Gregorian in every language: numbers only. Windows' own calendar in Chinese prints
the lunar date under each number and, on the days that have one, the festival in its place (元旦, 春节, 平安夜 …), which is
what a Chinese user reads the month with.

**What it does now.** `plugins/topbar/src/lunar.rs` computes the calendar instead of carrying a table of it. New moons and
solar terms come from Meeus' low-precision series (ch. 25 and 49: about a minute of accuracy, far finer than the day the
grid asks about) and the rules are the ones in force since 1645 — the month begins on the day of the new moon in China
Standard Time, the month holding the December solstice is month 11, and the first month in that span without a 中气 is the
leap one and repeats its predecessor's number. Festivals are the solar ones on their fixed days, 清明 by the Sun's
longitude (15°), the lunar ones by month and day, and 除夕 as the day before the first day of the first month — the
twelfth month's own length decides which day that is.

The grid draws the number a little higher and the lunar line under it, in a new 11 px font; festival days print the
festival in a brighter ink, a lunar month's first day prints its name (冬月, 闰六月 …), and everything else prints the day
(初二 … 廿三 … 三十). Today's pill keeps both lines in the pill's ink. The panel is 24 px taller for it (six rows of 44 px
instead of 40), which the notifications below simply follow.

**Checked.** `cargo test -p topbar` runs the module's own tests: the Julian-day round trip, the Spring Festival of
2021–2030, 中秋 and 端午 of 2024–2026, the leap months of 2020, 2023, 2025, 2028, 2031 and 2033 (闰十一月, the case that
breaks table-free implementations less careful than this one), the Qingming day of 2024–2027, and the cell texts
themselves. The 2026-12-23 grid was read back against 中国科学院紫金山天文台's 2026 calendar: the day is 十一月十五 and the
twelfth month opens on 9 December (冬月), as printed.

| File | Change |
| --- | --- |
| `plugins/topbar/src/lunar.rs` | new: the lunar calendar (new moons, solar terms, leap months, lunar dates) and the festival table; unit tests |
| `plugins/topbar/src/fly.rs` | the calendar grid draws the lunar line under each number in Chinese; `CAL_H` 340 → 364, rows 40 → 44; a tenth painter font (11 px) |
| `plugins/topbar/src/main.rs` | `mod lunar;` |

## 2026-12-23 — 0.11.10: the bar starts on Windows 10 builds older than 2004

**What a user saw.** Installing the 0.11.9 build and letting it start the bar produced
"topbar.exe - 无法找到入口 / 无法定位程序输入点 GetNetworkConnectivityHint 于动态链接库 C:\Program Files\topbar\topbar.exe 上".
No window, no bar: the loader refused the whole image, because the import table named a function that machine's Windows
does not have.

**Why it was in the import table.** `read_wifi()` asks `GetNetworkConnectivityHint` for Windows' own verdict on whether a
connection actually reaches the internet (the same answer the tray icon shows: connected but no internet is not "online").
That function is Windows 10 2004 only; a static import makes every older build refuse to start the bar, not just lose the
verdict.

**The fix.** The function is resolved at run time instead: `GetModuleHandleW("iphlpapi.dll")`, `LoadLibraryW` when nothing
else has loaded it (the bar imports nothing else from it), then `GetProcAddress`. Missing entry point or a failed call
keeps the old "assume online" rule, so the icon never claims "no internet" on a guess — it only loses the refinement that
a Wi-Fi link without a route out is drawn with the exclamation mark. `dumpbin /imports` on the new `topbar.exe` no longer
lists the symbol.

**Checked at the same time.** The import tables of `plugin-launcher.exe`, `topbar.exe`, `rs-shell.exe`,
`rust-explorer.exe` and `rust-settings.exe` were walked for anything newer than Windows 10 1809: `DwmSetWindowAttribute`,
`DwmGetWindowAttribute`, `SetProcessDPIAware`, `GetDpiForSystem` (1607), `SetThreadDpiAwarenessContext` (1607),
`DisplayConfig*`, `QueryDisplayConfig`, `SHQueryUserNotificationState`, `SHQueryRecycleBinW`,
`GetPackagesByPackageFamily`, `GetPackagePathByFullName` — all present there, so this was the only entry point that could
stop the shell from loading. `rust-explorer` already looks `GetDpiForWindow` and `SetProcessDpiAwarenessContext` up at run
time for the same reason.

| File | Change |
| --- | --- |
| `plugins/topbar/src/status.rs` | `GetNetworkConnectivityHint` no longer imported statically: `GetModuleHandleW`/`LoadLibraryW` + `GetProcAddress`, a missing entry point counts as online |

## 2026-12-23 — 0.11.9: PrtSc opens a Windows 11 style snipper with a toolbar

**What PrtSc did.** It took a full-screen shot at once and said so with a tooltip: no way to pick a region first, no modes,
no delay. `clip::start()` was already there for Win+Shift+S (region only), so PrtSc now enters the same overlay and the
overlay grew the toolbar Windows 11 puts at the top of the screen.

**The toolbar.** One rounded pill with six buttons, on the monitor the pointer was on when the snip began (a snip on a
second monitor must not send the user's eyes to the first): the four modes — rectangle, window, full screen, freeform —
then the delay, then close. Icons are drawn with GDI (frame, two windows, monitor, loop), the current mode is filled with
the accent colour, hovering fills the button and, since the icons alone do not explain themselves, shows a label under
it ("窗口：点一个窗口", "延迟 3 秒 · 点击切换", or "关闭（Esc / 右键）"). The label is sized from the same font it is
drawn with, so it never runs past its own background.

**How each mode picks.** Rectangle drags a frame as before. Window follows the pointer *before* anything is pressed —
`WindowFromPoint` cannot answer, because the overlay is topmost and owns every point, so `win_under()` walks down the
z-order (`GW_HWNDNEXT`) past the shell's own surfaces (desktop, taskbar, the category boxes, anything of ours) and
brightens the first real window under the pointer with a 2 px white ring around it, so a click takes exactly what was
shown. The frame is taken down to the visible window: `GetWindowRect` also covers the resize border Windows draws
outside it, so that border is taken off (unless maximised) and the bright part, the ring and the saved picture all start
where the eye says the window starts. On the bare desktop the window mode shows no frame, as in Windows 11, and hovering
the desktop no longer brightens all 9600 x 2162 of the virtual screen. Full screen sets the
selection to the whole desktop and takes it on any click or Enter. Freeform collects the pointer's points, draws the trail
over the dimmed copy, and cuts the polygon out on release with `CreatePolygonRgn` + `ExtSelectClipRgn`.

**The delay** waits on the live desktop, not on the copy: the overlay is destroyed first, the thread sleeps 0/3/5/10 s,
then that rectangle is grabbed from the screen again, which is what makes an open menu snappable. Freeform ignores it (the
loop is already drawn by then).

**Pixels.** The desktop is copied once before the overlay shows, so the picked rectangle is taken from that copy and is
never the dimmed version; the file and the clipboard get the undimmed pixels.

| File | Change |
| --- | --- |
| `plugins/topbar/src/clip.rs` | toolbar (`tools()`, `tool_at()`, `paint_tools()`, `paint_hint()`, `hud()`), four modes, delay, freeform polygon cut, `win_under()` walking the z-order and skipping shell surfaces, window mode previewing on hover, visible-frame picking, 2 px ring |
| `plugins/topbar/src/main.rs` | the PrtSc arm now calls `clip::start()` instead of the immediate screenshot |
| `plugins/topbar/src/shot.rs` | `screenshot_notice()` kept for `topbar --shot` only |

## 2026-12-23 — 0.11.8: an installed update offers to restart the bar and the desktop

**The gap.** The updater replaces files, never processes: after `v0.11.7` had installed, the bar and the desktop kept
running the old code until the next sign-in (or until `topbar.exe` was ended and rs-shell started it again). The About
page said as much, which is correct and useless — the user has just been told an update is ready and is then asked to
log off.

**Who restarts what.** A window cannot end itself and then start itself, and `RustShell.exe` carries an admin manifest
(asking it to restart from a user session raises a UAC prompt), so the request travels through a file,
`%ProgramData%\RustShell\restart-shell.txt`, and rs-shell carries it out: it owns both surfaces, it is what revives them
when they die, and it is alive in both shell and overlay modes. `restart_shell()` posts `WM_CLOSE` to `topbar` and to
`Progman`/`rs-desktop`, waits up to 2 s each, ends the process if the window is still there, then starts whichever of the
two did not come back by itself (`find_exe("topbar.exe")`, `rust-explorer.exe --desktop`). `reshell.exe` and rs-shell
itself are not touched: neither was replaced in a way that a restart of them would improve.

**How the bar knows.** `updatecheck::installed()` (`version.txt`) is read once, before the watch thread starts, and
compared every 20 s with the value on disk; a difference means the files are newer than the code on screen. This check
makes no network call and runs before the interval test, so it also reaches users who turned the periodic look off. The
prompt is the bar's own menu — header with the refresh icon, the version, "更新已安装 · 重启后生效", and two items:
"立即重启 RustShell" (writes the request, then notes "正在重启 RustShell…") and "稍后". `%LOCALAPPDATA%\RustShell\update-restart.txt`
remembers which version was offered, so the same release is not offered again.

**Two smaller fixes found on the way.** The watch loop's first look used to `sleep(100 s)` inline, which also delayed the
restart check by that much; it is now a deadline (`next`) and the loop keeps its 20 s beat. And the About page's 版本
came from the uninstall entry's `DisplayVersion`, which the updater never rewrites — it read `0.11.3` while `v0.11.7`
was installed; `version.txt` is now preferred, with the registry as the fallback.

| File | Change |
| --- | --- |
| `common/src/updatecheck.rs` | `request_restart()` / `take_restart_request()` (the request file) |
| `plugins/rs-shell/src/main.rs` | `desk_up()`, `end_window()`, `restart_shell()`, `poll_restart()`; polled from `supervise()` and the overlay loop |
| `plugins/topbar/src/update.rs` | `RESTART` message, `started_with()` snapshot, `prompt_restart()`, deadline-based watch loop |
| `plugins/topbar/src/main.rs` | `update::RESTART` arm in the window procedure |
| `plugins/rust-settings/src/main.rs` | About › 重启 RustShell (`Cmd::RestartShell`), "点「重启 RustShell」立即生效" wording, `version.txt` first in `shell_version()` |

## 2026-12-23 — 0.11.7: an update that cannot reach GitHub takes a mirror, and a failed one says why

**What the failures were.** The signed manifest is 116 bytes and usually arrives; the exe it names is 11.9 MB, and on a
mainland-China line a direct download of it from `github.com` stalls after a couple of hundred kilobytes: measured here,
226 KB in 300 s, then `curl (28)`, then `(52) Empty reply` on the retry, and a final 0-byte file. The scheduled task
(`RustShell-update`, as SYSTEM) therefore reported failure every day — `Last Result 1`, `curl: (35) Connection was
reset` and `exit code: 28` in `install.log` — while the check itself was working: it had already read the manifest and
known that v0.11.6 existed. Nothing about this was reachable by a setting: the task runs as SYSTEM, so no user proxy
applies to it either.

**Mirrors, ordered by what worked last.** `fetch()` now walks the same URL through the sources in `MIRRORS`
(`gh-proxy.com`, `ghproxy.net`) as `<mirror><url>` and starts with whichever source delivered the previous file
(`update-source.txt`), so a daily run does not sit out the same timeout again. Each source is capped on its own —
`--connect-timeout 12`, `--speed-limit 30000 --speed-time 20` (a stalled transfer is dropped after 20 s instead of
hanging on), `--retry 1`, `--max-time 180` — and a half file is deleted before the next source starts, never left to be
mistaken for the asset. Measured: 11.9 MB in 4.5 s (2.6 MB/s) through the mirror, sha256
`7a9287e7344f6f89440d1a252cb22a2eae7efb9bd7d3364f2cc47527504cee92`, identical to the line in `manifest.txt`.

**Trust does not ride on the source.** `manifest.sig` is still checked with the owner's ed25519 key and every file with
the sha256 that signed manifest names, so a mirror that served anything else fails the check and is not installed.

**And a failed update now says what happened.** The reason goes into `update-progress.txt` (`fail <reason>`) and the
About page shows `更新失败：<reason>` instead of `更新失败：请查看更新日志`. A run where every file failed no longer
prints `已是最新`: the log line is `v0.11.7：更新文件下载失败; github.com: 超时`.

**A declared proxy is honoured.** `%ProgramData%\RustShell\update-proxy.txt` (one line, for example
`http://127.0.0.1:7897`) is passed to curl as `--proxy`, which is the only way a SYSTEM task can use one.

**Also in this release: 个性化 → Windows 字体平滑 (ClearType).** Three rows — on/off, ClearType (subpixel) or
grayscale, and 调整 ClearType 文本… (which starts `cttune.exe`) — replacing the trip through the old Control Panel for
a machine whose font smoothing had been turned off (`FontSmoothing` is a `REG_SZ` there, not a `DWORD`).

| File | Change |
|---|---|
| `src/update/mod.rs` | `MIRRORS`, `SOURCE` / `source()` / `remember()` (`update-source.txt`), `proxy()` (`update-proxy.txt`), `host_of()` / `why()` / `short()`; `fetch()` walks the sources with per-source limits and reports progress from the growing file; `check()` distinguishes "up to date" from "could not be downloaded"; `autoupdate()` writes the failure reason into the progress line. |
| `common/src/updatecheck.rs` | `MIRROR` and a second attempt for the release-API look, so the About page's "latest on Git" survives a blocked `api.github.com`. |
| `plugins/rust-settings/src/main.rs` | the update row and the bar show the reason a run failed. |
| `plugins/rust-settings/src/{main,sys,ext}.rs` | 个性化 → Windows 字体平滑: `Op::Smooth`, `Op::SmoothType`, `Cmd::CTune`, `sys::font_smoothing_changed()` / `announce_font()` with `SPIF_UPDATEINIFILE` only (a `SPIF_SENDCHANGE` broadcast blocks the caller), `ext::run()` for `cttune.exe`. |

## 2026-12-23 — 0.11.6: a rolled-up box hides its icons instead of moving them off screen

A rolled-up box used to keep its members by walking them up past the screen's top edge, one row at a time, and the
walk assumed there was something up there — a monitor above the primary, or a primary that does not start at y=0. On
a single screen with the bar at the bottom neither holds: the rows finished at the first row of the screen itself, and
every icon of the box sat on the wallpaper under the band, which is the "the icons spill out onto the desktop" that a
Win11 machine showed. It was never a Win11 trait; it was the arithmetic losing its floor.

**Hidden, not parked.** A member whose box is rolled up (or scrolled past the last row) is now marked in `FHID` and
stays a member with its old cell — the cell is only used for the file, the icon is not drawn at all: `desk_item()`
answers `CDRF_SKIPDEFAULT` before it touches a device context, so there is no pixel to leave behind and nothing on
another screen's geometry to depend on. The row is also kept out of the hit tests and out of the selection: the list
swallows left down, double click, right up and context menu on it, `drag_end()`, `icon_under_list()`, `selected()`
and the hover zoom all skip it, so a hidden file cannot be opened, dragged, magnified or deleted by a stray Ctrl+A
Delete. `save()` writes a hidden row's previous coordinates rather than the cell it is parked in, so
`desktop-icons.txt` never learns about the band.

**And the wallpaper comes back.** The list's background is a colour key, not paint: an icon that stops being drawn
leaves its pixels to the desk window, which owns the wallpaper behind it, and nothing was asking the desk to repaint.
Folding therefore also looked like the icons were still there until F5. `fence_backdrop()` invalidates the box's old
and new outline on the desk after a fold or a scroll, which is what puts the sky back.

| File | Change |
|---|---|
| `plugins/rust-explorer/src/main.rs` | `FHID` / `hidden()` / `park_hidden()` replacing `park_item()`; `fence_place()` marks rolled-up and scrolled-out rows hidden and still counts them placed; `relayout()` clears `FHID`; `desk_item()` skips hidden rows; `save()` keeps their old coordinates; `hidden_at()` / `deselect_hidden()` guard the list against clicks, double clicks, context menus and leftover selection; `fence_backdrop()` repaints the desk under a folded or scrolled box; `drag_end()`, `selected()` and `icon_under_list()` filter hidden rows. |
| `plugins/rust-explorer/src/deskmag.rs` | `start()` returns early for a hidden row, so hovering where an icon used to be magnifies nothing. |

## 2026-12-23 — 0.11.5: the desktop's names get a face, a size and a shadow that is a blur

Three things about the one piece of text the shell draws under every icon, and one about what a new machine starts in.

**The names have a face and a size of their own.** 个性化 carries a new group, 桌面图标的字体, with two rows: 字体
(跟随系统 / Microsoft YaHei / DengXian / SimSun / SimHei / KaiTi / FangSong / Segoe UI / Arial — family names in English,
which every Windows resolves whatever its display language) and 字号 (8 / 9 / 10 / 11 / 12 / 14 / 16 pt). They live in
`%ProgramData%\RustShell\desk-font.txt` and `desk-size.txt`, empty and 10 by default. The desktop keeps the font it handed
the list (`FACE_ON` / `PT_ON`), and the two second timer compares it with the setting: a change re-creates the list font
and reloads, which is the only place a font may be swapped — not in the middle of painting a name.

**The shadow is a blur, and it is measured off the glyphs.** Copies of the line, a few of them offset, were what this had
before; they read as a soft edge under a 10 pt name and as repeated letters under a 16 pt one, and they were drawn by
GDI+, which centres a line in its box while `DrawTextW` starts it at the top — so the shadow sat off the glyphs, and a
shadow that is not under its letters is why it also looked faint. The whole thing is GDI now: the line goes once into a
32 bpp `CreateDIBSection` mask with the same font, colour and flags, its coverage is read back out of the colour (GDI
never writes the alpha byte of a DIB), two box passes each axis blur it into what the eye reads as a gaussian, the peak is
brought back to 232 (less as the glyphs grow, `232/k^0.2`) and gamma-corrected to 0.75 so the part under a stroke stays
dark while the falloff stays soft, and it is `AlphaBlend`ed one pixel under the line. Both passes start from the same
rect, so the shadow tracks the glyphs exactly, and it scales: 8 pt gets a 1 px blur tight to the stroke, 16 pt a 4 px one.

**The letters are antialiased.** The list font is created with quality 5 (ClearType) instead of 4 (grayscale): the names
on the wallpaper get subpixel antialiasing, which is what makes a 10 pt white name readable, and the mask above is drawn
with ClearType too so the shadow follows the same edges. Without a graphics DLL the mask call falls back to the old hard
copy, one pixel down.

**The defaults are now this look.** A machine with no files in `%ProgramData%\RustShell` starts in macOS, at the bar's
bottom, apps and Start at the left end (Start alone in its corner), icons at 100 %, the desktop's hover zoom off, the
Dock's on, and the chosen name's plate at its deepest step. `Style::DEFAULT` is the new constant the empty case falls
back to; every other default is the fallback a missing file already had, now written down as the value this shell is
shipped with. Nothing on an existing machine moves: files still win.

| File | Change |
|---|---|
| `common/src/style.rs` | `desk_face()` / `set_desk_face()` / `desk_pt()` / `set_desk_pt()` / `FACES` / `PT_STEPS`; `Style::DEFAULT` (macOS) used when there is no `style.txt`; `align_left()` and `start_left()` on unless the file says 0; `ICON_SIZE_DEFAULT` (100); `desk_magnify()` off unless 1; `PLATE_DEFAULT` (76) with `PLATE_STEPS` = 无 / 淡 / 标准 / 深. |
| `plugins/rust-explorer/src/ui.rs` | `name_text()` rewritten: `soft_shadow()` builds the DIB mask, `blur_alpha()` blurs it, `AlphaBlend` lays it under the name; the hard copy stays as the fallback. |
| `plugins/rust-explorer/src/main.rs` | `desk_face()` / `desk_pt_px()` / `FACE_ON` / `PT_ON` / `desk_font_stale()`; `apply_icon_size()` creates the font Settings picked, quality 5; the two second timer swaps it and reflows the cells. |
| `plugins/rust-settings/src/main.rs` | `Op::DeskFace` / `Op::DeskPt` and the two rows of 桌面图标的字体, with their lists and their write-back. |

## 2026-12-22 — 0.11.4: the desktop's rename box, the boxes that roll up, and a visible update

Five things the desktop was due, all of them in the shell's own chrome rather than in a window.

**The selected name's plate is a setting.** The pale plate under a chosen desktop name was a constant; it is read now
from `%ProgramData%\RustShell\desk-plate.txt` and has its own row in 个性化 ("选中图标的底色": 无 / 淡 / 标准 / 深),
so the contrast against a light wallpaper is the user's call instead of the build's. The default is one step deeper
than before (alpha 36 → 52).

**F2 renames again.** `LVS_EDITLABELS` was on and the control had the focus, yet comctl32 answered `LVM_EDITLABEL`
with 0 on every item: it will not open its inline box on this hand-painted, non-standard parent. The desktop now draws
the box itself — a real `EDIT` child of the list, white, the stem selected and the extension left out, Enter commits,
Esc and focus loss cancel, and a name that is not there on disk is refused. The list gained `WS_CLIPCHILDREN` on the
way: without it the hand-painted name and its shadow were drawn over the box, and all the box showed was the shadow.

**A box rolls up.** A double click on a box's title collapses it to its bar, another one unrolls it; the icons it holds
are parked off the screen but stay members, so unrolling puts them back on the same cells. A rolled-up box keeps its
width, loses its corner and its scrollbar, and remembers being rolled up (`F4` lines; `F3` still reads). Renaming
moved to the box's menu, where it already was. The window class had no `CS_DBLCLKS`, so `WM_LBUTTONDBLCLK` had never
arrived at all — that is also why the old double-click rename did nothing.

**The Alt-Tab switcher closes on a click anywhere else.** The panel is `WS_EX_NOACTIVATE`, so a click outside never
reaches it; a 20 ms timer watches the mouse buttons and the pointer, and a press outside the panel cancels the switch
and takes the panel down.

**The update shows its progress.** The launcher writes `%ProgramData%\RustShell\update-progress.txt` (stage, file,
bytes, total) while it downloads and swaps, and 关于 reads it: the row says "正在下载 43 %（RustShell.exe）", the
window's footer says "4.9 MB / 11.3 MB（42 %）", then "正在替换新文件…". The row's value is read on every paint
(`Row::Now`) — the page is built once, so a snapshot would have stayed blank forever.

Also: the top bar's 帮助 menu no longer carries a "RustShell <version>" line (the version lives in 关于).

| File | Change |
|---|---|
| `common/src/style.rs` | `desk_plate()` / `set_desk_plate()` / `PLATE_STEPS` — the plate's four depths, reread every second. |
| `common/src/updatecheck.rs` | `Progress`, `progress()`, `set_progress()`, `clear_progress()` — the progress file both sides agree on. |
| `plugins/rust-explorer/src/main.rs` | the plate depth from the setting; `desk_rename()` / `desk_edit_proc()` / `edit_label()` and `WS_CLIPCHILDREN` for F2; `fence_fold()` and the `fold` column; `CS_DBLCLKS` on `rs-fences`. |
| `plugins/rust-settings/src/main.rs` | the plate row; `Row::Now`; `start_update()` and the progress text. |
| `plugins/topbar/src/main.rs` | the switcher's outside-click timer; the version line out of 帮助 (`menubar.rs`). |
| `src/update/mod.rs` | `fetch()` reports bytes while it runs, `size_of_asset()` for the total, stages in `autoupdate()`. |

## 2026-12-22 — the desktop's names get their shadow from us, not from the list-view

On a colleague's Windows 11 the white desktop names had no shadow at all, which on a light wallpaper leaves them
hard to read; Windows' own "shadow under icon labels" performance option changed nothing, because the desktop here is
not Explorer's. The names are drawn by our own list-view, and the shadow came from
`LVS_EX_TRANSPARENTSHADOWTEXT`, which that build of the control simply ignores.

So the desktop's items are painted by hand now (`NM_CUSTOMDRAW`): the icon from the control's own image list, the
name as at most two lines, each drawn twice — black one pixel down and right, then white — and the pale plate under a
chosen name. Everything is placed in the rectangles the control hands out (`LVIR_ICON`, `LVIR_LABEL`), so the cells,
the hover copy, the drag targets and renaming are untouched, and the shadow no longer depends on what a given build of
comctl32 decides to do. A long name that cannot break at a space is cut with an ellipsis on one line, as Windows'
desktop does; name that can break (spaces, CJK) get two lines.

| File | Change |
|---|---|
| `plugins/rust-explorer/src/main.rs` | `desk_item()` / `desk_draw()` / `desk_lines()`: the desktop's items painted by hand, with the shadow; `LVS_EX_TRANSPARENTSHADOWTEXT` no longer requested. |
| `plugins/rust-explorer/src/ui.rs` | `fill_alpha()` (a translucent rounded fill over the wallpaper), `text_width()`, and `ellipsized()` / `two_lines()` made visible to the desktop. |

## 2026-12-22 — 0.11.3: double-clicking the empty bar zooms and restores the window

Under a macOS theme the bar takes over a maximised window's title, its three buttons and its drag area,
so the window has no title bar of its own left to double-click — and a maximised window is otherwise
stuck that way until you aim at the green bubble. The bar's empty area now does what a title bar does:
one double-click restores the window to the size it was zoomed from, the next one zooms it again.

The window class has no `CS_DBLCLKS`, so `WM_LBUTTONDBLCLK` never arrives; the two clicks are counted in
`WM_LBUTTONDOWN` instead, against `GetDoubleClickTime()` and an 8-pixel tolerance. That also keeps every
single click working as before, on the app's own menus, the three bubbles and the tray alike.

The target is the window whose title the bar is carrying (`CUR`/`HELD`), not `GetForegroundWindow()`: on a
machine where a chat client keeps an invisible helper window in the foreground, the latter answers with
that hidden window and the double-click does nothing. With no window taken over, the double-click falls
back to zooming whatever is in front.

| File | Change |
|---|---|
| `plugins/topbar/src/appmenu.rs` | `toggle_zoom()`: a taken-over window gives its real title bar back and shrinks to `back` (the green bubble's path), then `SHUN`/`SHUN_ZOOM` stop the bar from grabbing it straight back; otherwise `ShowWindow(SW_MAXIMIZE/SW_RESTORE)` on the front window, followed by `follow()`. |
| `plugins/topbar/src/main.rs` | `static TAP` holds the last press (tick, x, y); the `WM_LBUTTONDOWN` arm calls `toggle_zoom()` when the new press lands within the double-click time and 8 pixels of it. |
| `Cargo.toml` | 0.11.3. |

## 2026-12-21 — 0.11.2: a default wallpaper, and the macOS theme brings the dock with it

Two things a new machine did not get on its own. The installer now ships a wallpaper and applies it when the account has
none of its own (a fresh Windows, or one still on Microsoft's stock picture); a wallpaper the user picked is never
touched. And choosing a macOS theme now also puts the bar at the top of the screen, which is where the dock lives — the
dock refuses to appear while the bar sits at the bottom, so before this the theme looked like a menu bar with no dock
under it.

| File | Change |
|---|---|
| `assets/wallpaper/default.jpg` | New: the picture, 2837×1280, 230 KB, shipped inside the launcher. |
| `src/install/wallpaper.rs` | New: writes `%ProgramData%\RustShell\wallpaper.jpg` and points `HKCU\Control Panel\Desktop\WallPaper` at it (`WallpaperStyle=10`, `TileWallpaper=0`, then `SystemParametersInfo(SPI_SETDESKWALLPAPER)`), unless the current value is a picture of the user's own. |
| `payload.txt`, `.gitignore` | `wallpaper.jpg = assets/wallpaper/default.jpg`: `build.rs` embeds it like a plugin, `build-plugins.ps1` copies it into `payload\` (the copy is ignored), and the zip carries it too. |
| `src/install/mod.rs` | Runs `apply_default()` after a successful install; a failure is a warning in `install.log`, not an aborted install. |
| `plugins/rust-settings/src/main.rs` | Selecting macOS or macOS dark also sets the bar side to top (`style::set_side(Side::Top)`); other themes leave the side alone. |
| `Cargo.toml` | 0.11.2. |

## 2026-12-21 — 0.11.1: the release is signed, and the public key ships with it

An unsigned RustShell.exe reads "unknown publisher" on every machine that did not build it, and SmartScreen treats a
fresh unsigned download as untrusted. A CA-issued OV certificate answers that properly, but it needs a registered
company (3,588–4,888 CNY a year at WoSign, 150–300 USD elsewhere) and, since CA/B ballot CSC-31 (2026-03), it expires
every 460 days, so nearly everything has to be re-signed and re-timestamped yearly. Azure's cheap alternative
(~9.99 USD/month) is closed to individuals outside the USA and Canada. For a personal project the honest middle step is
a self-signed key: the signature proves the file came from this machine and was not altered afterwards, and once the
public half is imported into Trusted Root + Trusted Publisher the prompt names the publisher instead of "unknown".
It does not buy SmartScreen reputation — a stranger's machine still warns until they import the .cer.

The private key never enters the repository: the build reads it from `Cert:\CurrentUser\My` (backed up as an encrypted
.pfx outside the repo), and the certificate itself is only 1.1 KB, so the public half rides with both the source and the
build.

| File | Change |
|---|---|
| `certs/RustShell-selfsigned.cer` | New: the public half (subject `CN=lijinjie2022, O=lijinjie2022, C=CN`, RSA 3072, code-signing EKU, valid to 2036-12-21). Tracked so a clone can verify a release and so the release script can find it. |
| `target/release/RustShell-selfsigned.cer` | New and tracked on purpose (`git add -f`: `target/` is ignored): the same file sitting next to the built exe, because `release.ps1` takes it from there into the zip and the asset list. `cargo clean` deletes it; `certs/` is the copy that survives. |
| `scripts/release.ps1` | After `build-all.ps1` it now signs when this account holds the key: every `payload\*.exe`, then a launcher rebuild (it embeds the signed bytes, and signing after the fact would make `from_self` put the unsigned copies back), then `plugin-launcher.exe` itself, each with an RFC 3161 timestamp. The certificate is copied into the distribution folder and uploaded as an asset. Without the key it prints that the release stays unsigned and carries on. |
| `Cargo.toml` | 0.11.1. |

## 2026-12-21 — the bar's gear menu moves into Settings (#208, #209, #210)

The small gear at the left end of the bar held the whole style menu (theme, colours, saved looks, bar size and side,
alignment, Start position, snapping, per-monitor bar, Alt+Tab scope, power buttons, reset). It is gone: every one of
those switches now lives on the Settings window's **Taskbar** page, which writes the same shared style store, and the
bar notices the file change within a second on its own. Two switches for work added earlier (Dock and desktop icon
magnification) went to the **Personalization** page, and the **About** page gained a RustShell section.

| File | Change |
|---|---|
| `common/src/style.rs` | The store now also owns the switches that used to live only in the bar's process: `dock_magnify`/`set_dock_magnify` (`%ProgramData%\RustShell\dock-magnify.txt`), `desk_magnify`/`set_desk_magnify` (`desk-magnify.txt`), `stick`/`set_stick`, `power_buttons`/`set_power_buttons`, `bar_per_monitor`/`set_bar_per_monitor`, `alttab_per_monitor`/`set_alttab_per_monitor`, plus `start_left`/`set_start_left`, `align_left`/`set_align_left`, `set_bar_opacity`. Each is read through a one-second cache, so a writer in another process takes effect without a message. |
| `plugins/topbar/src/settings.rs` | The style menu itself is deleted; the file keeps only `relook(moved)` and `apply_opacity(hwnd)`. |
| `plugins/topbar/src/main.rs` | The gear is gone from the constants, the layout, the hit test, the hover tip and the click dispatch (`GEAR`/`GEAR_X` → `EDGE = 6`, `Layout.gear_x` removed, `style_menu()` no longer reachable). `watch_style()` compares what the bar draws with once a second — style, bar and icon size, side, opacity, palette, Start position, button alignment — and redoes `reload_icons()`/`relook(true)` when it differs, so a Settings click lands without a restart. With Start pinned in the corner the left end now reads Start, Search, Task View, then the menu titles (`menu_x = x0 + LEAD * (bw + gap)`, `btn_pos` skips past the titles); `hit()` walks the painted slots instead of dividing by the slot pitch, which the two arrangements no longer share. Dead code from the menu removed (`power_shown`, `set_power_shown`, `STICK`, `set_stick`, `power_off_marker`); the power keys and the per-monitor switch are read from the shared store. |
| `plugins/topbar/src/second.rs` | `enabled()` delegates to `style::bar_per_monitor()`; the "show Explorer's own taskbar on the second monitor again" loop moved into `release()`. |
| `plugins/topbar/src/menubar.rs` | The Help menu's third item opens our own Taskbar page (`ms-settings:taskbar`). |
| `plugins/topbar/src/dockbar.rs` | `update_mag()` honours `style::dock_magnify()`: with it off the icons keep their resting size while the name tip still appears. |
| `plugins/rust-explorer/src/deskmag.rs` | `start()` returns at once while `style::desk_magnify()` is off, so the desktop falls back to the shell's own labels. |
| `common/src/settings.rs` | `own_page()` maps `ms-settings:taskbar` / `ms-settings:personalization-taskbar` to our `taskbar` page. |
| `plugins/rust-settings/src/main.rs` | **Personalization**: a 图标放大 section with two switches (`Op::DockMag`, `Op::DeskMag`). **About**: a RustShell section — version (from the uninstall entry, else `%ProgramFiles%\RustShell\version.txt`), developer, clickable GitHub repository and issues links (`Cmd::Link` through `ShellExecuteW`), the upstream project and the licence. **Taskbar**: rebuilt to take over the gear menu — appearance (theme of 16, bar opacity of 5), seven colours through `ChooseColorW` plus "back to the theme's colours", saved looks (mine / save what is on screen / delete, the destructive ones asking for a second click), bar size, icon size, side, app-button alignment, Start position, hide-until-needed, per-monitor bar, Alt+Tab scope, power buttons, snapping, the `Ctrl+Alt+T` tile shortcut, and "reset everything". The old "RustShell mark and its menu" info row is gone. A page taller than the window now shows a scrollbar in the gutter right of the column (`sbar_geom`, drawn over the rows, drag or track-click in `WM_LBUTTONDOWN`/`WM_MOUSEMOVE`/`WM_LBUTTONUP`), because the longer pages gave no sign they could be scrolled. **About moved last**, the way Windows keeps it: `pages()` order, `PAGE_KEYS` and `ICONS` moved with it. |
| `CHANGES.md` | This entry. |

## 2026-12-21 — the system's Explorer is replaced as soon as we are up (#207)

The overlay used to wait for Explorer's own autostart pass before it killed the shell: on a build that does not write
`RunStuffHasBeenRun`/`StartupHasBeenRun` that was a fixed 90 s grace, so after every logon the user sat in front of the
native desktop and taskbar (plus whatever folder windows the session had restored) for a minute and a half.

| File | Change |
|---|---|
| `plugins/rs-shell/src/main.rs` | `overlay_watch` looks once a second and ends the shell Explorer as soon as topbar and the desktop have been up for 3 s, then starts the user's Run keys and Startup folder itself (`start_autostart`, skipping programs that are already running) and calls `proc::kill_folder_windows`. It only does that when a shell Explorer is actually there: a copy restarted mid-session leaves autostart alone (the programs the user closed stay closed) and gives up looking after `ADOPT_WAIT` (60 s). Removed `may_end_explorer`, `last_start`, `AUTOSTART_GRACE`, `AUTOSTART_QUIET` and their tests; `startup_run` still serves `--dry-run`. |
| `common/src/proc.rs` | New `is_folder_cmdline` / `kill_folder_windows()`: ends only the `explorer.exe` copies started with a path argument (folders restored by the shell), never the shell itself and never the `/factory` COM host. Test `a_folder_window_is_neither_the_shell_nor_the_com_host`. |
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
## 2026-12-20 — desktop icons answer the pointer like the dock's

Hovering a desktop icon lifts a twice-size copy of it out of its cell and names it, the way the dock now does. The list
view paints every icon at the size `apply_icon_size` set, so the enlarged copy cannot come from the list itself: it is a
see-through layered window (`RxDeskMag`) owned by the desktop window, and the name above it is the bar's small popup
(`RxDeskTip`).

| File | Change |
|---|---|
| `plugins/rust-explorer/src/deskmag.rs` (new) | `attach` subclasses the desktop list. `row_at` asks the list what is under the pointer (`LVM_HITTEST`), `icon_rect` reads that row's icon box (`LVM_GETITEMRECT` with `LVIR_ICON`), and the copy is drawn at twice that height, its bottom edge on the icon's, growing upward over five steps. `artwork` takes the icon from the shell's 256 px list (`SHIL_JUMBO`) at the index the desktop already holds, so the copy is real artwork; the desktop's own image is the fallback. `copy_in` draws that frame into a cleared sheet and measures the box its pixels actually occupy, because some applications ship a 256 px frame with the drawing in one corner (an ASAP2 Editor icon is a 60 px picture in a 256 px frame; scaling the frame whole shrank the copy to a dot). `scale` then averages that box down to the size being painted, so the copy is a sharp small picture rather than a nearest-neighbour resample of a large one. Once the last step lands, the row's name (`shown_name`, so shortcuts lose `.lnk`) goes up in a rounded popup, centred on the copy and kept on screen. |
| `plugins/rust-explorer/src/deskmag.rs` | The row's own icon is put aside while the copy is up (`hold_icon` remembers the row's `LVIF_IMAGE` and sets −1, `release_icon` puts it back). An icon with a hole in it — a ring, a wheel — otherwise shows the small resting icon through the hole, which reads as two concentric rings. The label is put aside with it (its text is emptied and written back on release), because the copy is transparent around the drawing and the label underneath read as part of it; the name is in the tip meanwhile. |
| `plugins/rust-explorer/src/deskmag.rs` | An icon in the top row has no room to grow upward — the menu bar is a window above the desktop, so the copy would be half hidden behind it. `usable_top` reads the bar's bottom edge and the copy is moved down to stay under it; when the name no longer fits above the copy either, it goes under it instead. `bounds_of` remembers the whole cell (`LVIR_BOUNDS`) and the copy stays up while the pointer is anywhere in it: with the label emptied, asking the list again would answer "nothing here" halfway down the row and take the copy away under the pointer. The tip answers `WM_NCHITTEST` with `HTTRANSPARENT` for the same reason. |
| `plugins/rust-explorer/src/main.rs` | `mod deskmag`; `deskmag::attach(list)` right after `desk::hook_list` on the desk branch only, so folder windows keep their own cursor behaviour. `set_icons_hidden` and `desk::relayout` call `deskmag::cancel()` — the copy hangs over cells that are being hidden or moved. |

The window is owned by the desktop root and never topmost: it shows over the wallpaper and under every normal window, so a
window covering the icon covers the copy too. `DrawIconEx` into a cleared 32-bit DIB section (the DIB stays selected into
the memory DC — `UpdateLayeredWindow` reads whatever that DC holds, and deselecting it first makes the call fail with
`ERROR_GEN_FAILURE`) keeps the pixels around the icon transparent.
