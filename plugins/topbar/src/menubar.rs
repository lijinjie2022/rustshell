// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! topbar: the macOS menu bar (style macos / macos-dark). Right of Start the bar turns into the classic
//! File / Edit / View / Go / Window / Help row; each title opens the shared menu flyout, left-aligned under it as on a Mac, and
//! every row does something real through the bar itself (open a window, send Ctrl+C to the focused app, tile the windows, ...).
//! shortcut: one row for the whole desktop, not per-app menus (a Windows app has no menu description to show); light themes only
//! need `wanted()` to answer true, dark ones the same.
use super::*;

/// The title ids on the bar: `MENU0 + index`, between the power buttons' ids and the tray block.
pub(crate) const MENU0: i32 = -60;
pub(crate) const COUNT: usize = 6;
pub(crate) const PAD: i32 = 7; // air on each side of a title, logical px: the titles of a Mac's bar stand close together, and the
                              // row is the widest thing on a narrow bar, so it is taken as tight as it still reads

/// The row belongs to the macOS looks, on the top edge, in the horizontal bar only.
pub(crate) fn wanted() -> bool {
    style().mac_like() && at_top() && !vert()
}

fn titles() -> [&'static str; COUNT] {
    [
        t!("Файл", "File", ja: "ファイル", pt: "Arquivo", zh: "文件"),
        t!("Правка", "Edit", ja: "編集", pt: "Editar", zh: "编辑"),
        t!("Вид", "View", ja: "表示", pt: "Visualizar", zh: "显示"),
        t!("Переход", "Go", ja: "移動", pt: "Ir", zh: "前往"),
        t!("Окно", "Window", ja: "ウインドウ", pt: "Janela", zh: "窗口"),
        t!("Справка", "Help", ja: "ヘルプ", pt: "Ajuda", zh: "帮助"),
    ]
}

thread_local! {
    static CACHE: RefCell<Option<(u64, [i32; COUNT])>> = const { RefCell::new(None) }; // widths, by language and scale
    static TITLE: Cell<(HFONT, u64)> = const { Cell::new((null_mut(), 0)) }; // the face the titles are drawn with
}

/// The letters of the bar's own menu titles: this shell's UI face - not the system's menu face, so the row reads as part of the
/// bar and not as a Windows menu - at the size of the menus it opens. That size is the system's menu font's own, as Windows
/// gives it to a Mac's bar too, unless the settings pin one (Style::menu_pt, "菜单字号").
pub(crate) unsafe fn title_font() -> HFONT {
    let key = key_of((SCALE.get().to_bits(), fly::menu_px(), ui_face()));
    let (held, k) = TITLE.get();
    if k == key && !held.is_null() {
        return held;
    }
    if !held.is_null() {
        DeleteObject(held);
    }
    let face = wide(ui_face());
    let f = CreateFontW(-sc(fly::menu_px()), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
    TITLE.set((f, key));
    f
}

/// The width of every title (text + its air), measured once per language and scale.
fn measure() -> [i32; COUNT] {
    let key = key_of((i18n::lang() as u8, SCALE.get().to_bits(), fly::menu_px()));
    if let Some((k, w)) = CACHE.with(|c| *c.borrow()) {
        if k == key {
            return w;
        }
    }
    let w = unsafe {
        let f_txt = title_font();
        let dc = CreateCompatibleDC(null_mut());
        let mut a = [0; COUNT];
        for (i, title) in titles().iter().enumerate() {
            a[i] = text_size(dc, f_txt, title).0 + 2 * sc(PAD);
        }
        DeleteDC(dc);
        a
    };
    CACHE.with(|c| *c.borrow_mut() = Some((key, w)));
    w
}

/// The whole row's width, 0 when it is not shown: the layout puts it right of Start. A window that handed its bar over
/// decides the row instead: its buttons, its title and its own menus.
pub(crate) fn width() -> i32 {
    let app = appmenu::width();
    if app > 0 {
        return app;
    }
    measure().iter().sum()
}

/// The id under `rel` (x inside the row), for the bar's hit test: a window's own buttons and menus when it handed its bar
/// over, otherwise the bar's six titles.
pub(crate) fn hit_id(rel: i32) -> Option<i32> {
    if appmenu::active() {
        return appmenu::hit(rel);
    }
    hit(rel).map(|i| MENU0 + i as i32)
}

/// Whether `id` belongs to this row.
pub(crate) fn owns(id: i32) -> bool {
    (MENU0..MENU0 + COUNT as i32).contains(&id) || (appmenu::ZOOM..=appmenu::CLOSE).contains(&id)
}

/// What a click on the row does.
pub(crate) unsafe fn activate(bar: HWND, id: i32) {
    if appmenu::active() {
        appmenu::activate(id);
    } else if id >= MENU0 {
        open(bar, (id - MENU0) as usize);
    }
}

/// The title under `rel` (x inside the row), for the bar's hit test.
pub(crate) fn hit(rel: i32) -> Option<usize> {
    let mut x = 0;
    for (i, w) in measure().iter().enumerate() {
        if rel >= x && rel < x + w {
            return Some(i);
        }
        x += w;
    }
    None
}

/// Draws the row: the hovered title stands on a soft tile, as a Mac menu bar does. A window that handed its bar over is
/// drawn instead, with its buttons and its own menus.
pub(crate) unsafe fn paint(dc: HDC, left: i32, top: i32, bot: i32, hot: i32) {
    if appmenu::paint(dc, left, top, bot, hot) {
        return;
    }
    let ws = measure();
    let of = SelectObject(dc, title_font());
    let mut x = left;
    for (i, w) in ws.iter().enumerate() {
        let r = RECT { left: x, top: top + sc(2), right: x + w, bottom: bot - sc(2) };
        let on = hot == MENU0 + i as i32;
        let th = hv(MENU0 + i as i32, on);
        if th > 0.01 {
            fill(dc, r, mix(pal().bg, pal().text, 0.10 * th), lozenge(r));
        }
        text(dc, titles()[i], r, if on { pal().text } else { mix(pal().text, pal().dim, 0.12) }, DT_CENTER);
        x += w;
    }
    SelectObject(dc, of);
}

/// Opens the menu of title `i`, its left edge under that title.
pub(crate) unsafe fn open(bar: HWND, i: usize) {
    let l = bar_layout(bar);
    let x = bar_x_w().0 + l.menu.0 + measure().iter().take(i).sum::<i32>();
    match i {
        0 => file_menu(x),
        1 => edit_menu(x),
        2 => view_menu(x),
        3 => go_menu(x),
        4 => window_menu(x),
        _ => help_menu(x),
    }
}

/// "%ProgramFiles%\rust-explorer\rust-explorer.exe" when it is installed.
fn explorer_exe() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles").map(|pf| PathBuf::from(pf).join(r"rust-explorer\rust-explorer.exe")).filter(|p| p.is_file())
}

unsafe fn explorer_window() {
    match explorer_exe() {
        Some(rx) => {
            let _ = Command::new(rx).arg(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}").creation_flags(NO_WINDOW).spawn();
        }
        None => super::open(&wide("shell:MyComputerFolder")),
    }
}

unsafe fn terminal() {
    let wt = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| p.is_file());
    super::open(&wide(if wt.is_some() { "wt.exe" } else { "powershell.exe" }));
}

/// File: a new file manager window, a terminal, the run box, and closing what is in front.
unsafe fn file_menu(x: i32) {
    let items = vec![
        fly::MItem::new(t!("Новое окно Finder", "New Finder Window", ja: "新規 Finder ウインドウ", pt: "Nova janela do Finder", zh: "新建访达窗口")).hint("Ctrl+N"),
        fly::MItem::new(t!("Терминал", "Terminal", ja: "ターミナル", pt: "Terminal", zh: "终端")),
        fly::MItem::new(t!("Выполнить…", "Run…", ja: "ファイル名を指定して実行…", pt: "Executar…", zh: "运行…")).hint("Win+R"),
        fly::MItem::new(t!("Закрыть окно", "Close Window", ja: "ウインドウを閉じる", pt: "Fechar a janela", zh: "关闭窗口")).hint("Ctrl+W").sep(),
    ];
    fly::menu_at(x, None, items, move |i| unsafe {
        match i {
            0 => explorer_window(),
            1 => terminal(),
            2 => run_box(),
            _ => {
                let w = GetForegroundWindow();
                if !w.is_null() && w != BAR.load(Relaxed) as HWND {
                    close_window(w);
                }
            }
        }
    });
}

/// Edit: the four clipboard keys of the focused app. The bar never keeps the focus (WS_EX_NOACTIVATE), so the keys land in
/// whatever the user was in; they are posted a moment later so that the flyout is gone and the app has the focus back.
unsafe fn edit_menu(x: i32) {
    let items = vec![
        fly::MItem::new(t!("Отменить", "Undo", ja: "取り消す", pt: "Desfazer", zh: "撤销")).hint("Ctrl+Z"),
        fly::MItem::new(t!("Вырезать", "Cut", ja: "切り取り", pt: "Recortar", zh: "剪切")).hint("Ctrl+X").sep(),
        fly::MItem::new(t!("Копировать", "Copy", ja: "コピー", pt: "Copiar", zh: "复制")).hint("Ctrl+C"),
        fly::MItem::new(t!("Вставить", "Paste", ja: "ペースト", pt: "Colar", zh: "粘贴")).hint("Ctrl+V"),
        fly::MItem::new(t!("Выбрать всё", "Select All", ja: "すべて選択", pt: "Selecionar tudo", zh: "全选")).hint("Ctrl+A"),
    ];
    fly::menu_at(x, None, items, |i| {
        let Some(&vk) = [0x5Au16, 0x58, 0x43, 0x56, 0x41].get(i) else { return };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(160));
            unsafe { keys(&[VK_CONTROL, vk]) }
        });
    });
}

/// View: the light / dark look, the desktop, tiling, and the bar's own hiding.
unsafe fn view_menu(x: i32) {
    use i18n::style as st;
    let dark = !style().light();
    let hide = st::autohide();
    let items = vec![
        fly::MItem::new(t!("Тёмное оформление", "Dark Appearance", ja: "ダークな外観", pt: "Aparência escura", zh: "深色外观")).on(dark),
        fly::MItem::new(t!("Показать рабочий стол", "Show Desktop", ja: "デスクトップを表示", pt: "Mostrar a área de trabalho", zh: "显示桌面")).hint("Win+D"),
        fly::MItem::new(t!("Окна рядом", "Tile Windows", ja: "ウインドウを並べる", pt: "Lado a lado", zh: "并排平铺窗口")),
        fly::MItem::new(t!("Прятать панель, пока она не нужна", "Hide the bar until needed", ja: "必要なときだけバーを表示", pt: "Esconder a barra até ser necessária", zh: "不用时隐藏任务栏")).on(hide).sep(),
    ];
    fly::menu_at(x, None, items, move |i| unsafe {
        match i {
            0 => {
                let to_dark = !dark;
                st::set_style(if to_dark { Style::MacosDark } else { Style::Macos });
                st::carry_palette(to_dark); // a look's colours follow the switch: 炫彩 becomes 炫彩 浅色 and back
                st::follow_aurora(); // and the rainbow belongs to the dark one
                relook(false);
            }
            1 => rustshell_common::desktop::toggle(),
            2 => tile_windows(),
            3 => {
                st::set_autohide(!hide);
                relook(true);
            }
            _ => {}
        }
    });
}

/// Go: the folders a Mac puts there, then the app list and This PC.
unsafe fn go_menu(x: i32) {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let dirs = [home.clone(), format!(r"{home}\Desktop"), format!(r"{home}\Downloads"), format!(r"{home}\Documents")];
    let items = vec![
        fly::MItem::new(t!("Домашняя папка", "Home", ja: "ホーム", pt: "Pasta pessoal", zh: "主文件夹")).hint("Home"),
        fly::MItem::new(t!("Рабочий стол", "Desktop", ja: "デスクトップ", pt: "Área de Trabalho", zh: "桌面")),
        fly::MItem::new(t!("Загрузки", "Downloads", ja: "ダウンロード", pt: "Downloads", zh: "下载")),
        fly::MItem::new(t!("Документы", "Documents", ja: "書類", pt: "Documentos", zh: "文档")),
        fly::MItem::new(t!("Программы", "Applications", ja: "アプリケーション", pt: "Aplicativos", zh: "应用程序")).hint("⇧⌘A").sep(),
        fly::MItem::new(t!("Этот компьютер", "This PC", ja: "この PC", pt: "Este Computador", zh: "此电脑")),
    ];
    fly::menu_at(x, None, items, move |i| unsafe {
        match dirs.get(i) {
            Some(d) if !d.is_empty() => super::open(&wide(d)),
            _ if i == 4 => super::open(&wide("shell:AppsFolder")),
            _ if i == 5 => explorer_window(),
            _ => {}
        }
    });
}

/// A window's caption for the Window menu; a window without one goes by its program's name.
unsafe fn title_of(w: HWND) -> String {
    let mut b = [0u16; 320];
    let n = GetWindowTextW(w, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    let s = String::from_utf16_lossy(&b[..n.min(b.len())]);
    if !s.trim().is_empty() {
        return s;
    }
    let exe = exe_of(w);
    std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Window: every open window (the focused one marked), then tiling and minimizing them all.
unsafe fn window_menu(x: i32) {
    let mut wins: Vec<HWND> = Vec::new();
    BTNS.with_borrow(|b| b.iter().skip(1).for_each(|b| wins.extend(b.wins.iter().copied())));
    let fg = GetForegroundWindow();
    let mut items = Vec::new();
    for &w in &wins {
        let mut it = fly::MItem::new(title_of(w)).on(w == fg);
        it.icon = win_icon(w);
        items.push(it);
    }
    if items.is_empty() {
        items.push(fly::MItem::new(t!("Нет открытых окон", "No open windows", ja: "開いているウインドウはありません", pt: "Nenhuma janela aberta", zh: "没有打开的窗口")));
    }
    let n = items.len();
    items.push(fly::MItem::new(t!("Окна рядом", "Tile Windows", ja: "ウインドウを並べる", pt: "Lado a lado", zh: "并排平铺窗口")).sep());
    items.push(fly::MItem::new(t!("Свернуть все окна", "Minimize All", ja: "すべてのウインドウをしまう", pt: "Minimizar tudo", zh: "最小化所有窗口")));
    fly::menu_at(x, None, items, move |i| unsafe {
        match wins.get(i) {
            Some(&w) => bring(w),
            None if i == n => tile_windows(),
            None if i == n + 1 => wins.iter().filter(|&&w| IsIconic(w) == 0).for_each(|&w| {
                note_minimize(w);
                ShowWindow(w, SW_MINIMIZE);
            }),
            None => {}
        }
    });
}

/// Help: the machine, and the bar's own settings page. The version line that used to sit in between is gone: the
/// Settings window's About page carries the version, the developer and the repository link.
unsafe fn help_menu(x: i32) {
    let items = vec![
        fly::MItem::new(t!("Об этом компьютере", "About This PC", ja: "この PC について", pt: "Sobre este computador", zh: "关于本机")),
        fly::MItem::new(t!("Настройки панели…", "Bar Settings…", ja: "バーの設定…", pt: "Configurações da barra…", zh: "任务栏设置…")).sep(),
    ];
    fly::menu_at(x, None, items, move |i| unsafe {
        match i {
            0 => super::open(&wide("ms-settings:about")),
            // the bar's own page of the Settings window: the gear this menu used to open is gone
            _ => rustshell_common::settings::open("ms-settings:taskbar"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_title_has_room_and_they_do_not_overlap() {
        let w = measure();
        assert!(w.iter().all(|&x| x > 0));
        assert_eq!(width(), w.iter().sum::<i32>());
        let mut x = 0;
        for i in 0..COUNT {
            assert_eq!(hit(x), Some(i));
            assert_eq!(hit(x + w[i] - 1), Some(i));
            x += w[i];
        }
        assert_eq!(hit(x), None);
    }
}
