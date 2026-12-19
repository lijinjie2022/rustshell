// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! A copy or a move into a folder that already holds a name: Explorer asks instead of deciding on its own — replace it, or
//! keep both (the new one arrives as "name (2)"). The same box here: Windows' task dialog, one line per choice, shown once
//! per operation and carried out for every clashing item of it.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::w;
use std::{ffi::c_void, path::{Path, PathBuf}, ptr};
use rustshell_common::{t, tf};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    UI::WindowsAndMessaging::{MB_ICONWARNING, MessageBoxW},
};

/// What to do with the names that are already there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clash {
    /// Delete what is there, then bring the new one in.
    Replace,
    /// Bring the new one in under a free name: "name (2).ext".
    Rename,
    /// Leave what is there alone and do not bring this one.
    Skip,
    /// Do nothing at all.
    Cancel,
}

const REPLACE: i32 = 101; // clear of the dialog's own ids (IDOK, IDCANCEL...)
const RENAME: i32 = 102;
const SKIP: i32 = 103;

// TASKDIALOG_BUTTON and TASKDIALOGCONFIG (commctrl.h, byte-packed): the same shape power.rs uses.
#[repr(C, packed)]
struct Button {
    id: i32,
    text: *const u16,
}

type Callback = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, isize) -> i32;

#[repr(C, packed)]
struct Config {
    size: u32,
    parent: HWND,
    instance: *mut c_void,
    flags: i32,
    common_buttons: i32,
    title: *const u16,
    main_icon: *const u16,
    heading: *const u16,
    content: *const u16,
    button_count: u32,
    buttons: *const Button,
    default_button: i32,
    radio_count: u32,
    radios: *const Button,
    default_radio: i32,
    verification: *const u16,
    expanded: *const u16,
    expanded_control: *const u16,
    collapsed_control: *const u16,
    footer_icon: *const u16,
    footer: *const u16,
    callback: Option<Callback>,
    callback_data: isize,
    width: u32,
}

const _: () = assert!(size_of::<Config>() == if cfg!(target_pointer_width = "64") { 160 } else { 96 });

const ALLOW_CANCEL: i32 = 0x0008; // Esc, Alt+F4 and the close button
const CANCEL_BUTTON: i32 = 0x0008;

type TaskDialogIndirect = unsafe extern "system" fn(*const Config, *mut i32, *mut i32, *mut i32) -> i32;

/// The names in `from` that `to` already holds: (name, whether it is a folder). Empty: nothing to ask.
pub fn clashes(from: &[PathBuf], to: &Path) -> Vec<(String, bool)> {
    from.iter().filter_map(|p| {
        let name = p.file_name()?.to_string_lossy().into_owned();
        let md = std::fs::symlink_metadata(to.join(&name)).ok()?;
        Some((name, md.is_dir()))
    }).collect()
}

unsafe fn show(parent: HWND, to: &Path, items: &[(String, bool)]) -> Result<Clash, String> {
    // comctl32 v6 only (our manifest): looked up at run time so a build without the manifest still starts
    let lib = LoadLibraryW(w("comctl32.dll").as_ptr());
    let Some(f) = GetProcAddress(lib, c"TaskDialogIndirect".as_ptr().cast()) else { return Err("TaskDialogIndirect is missing".into()) };
    let dialog: TaskDialogIndirect = std::mem::transmute(f);
    // a folder is never replaced, so "replace" is only offered when a file would be
    let offer_replace = items.iter().any(|(_, dir)| !dir);
    let labels: [(i32, &str); 3] = [
        (REPLACE, t!("&Заменить файлы в папке", "&Replace the files in the destination", ja: "宛先のファイルを置き換える(&R)", pt: "&Substituir os arquivos no destino", zh: "替换目标中的文件(&R)")),
        (RENAME, t!("&Сохранить оба", "&Keep both", ja: "両方を保持(&K)", pt: "&Manter os dois", zh: "保留两者(&K)")),
        (SKIP, t!("&Пропустить", "&Skip", ja: "スキップ(&S)", pt: "&Ignorar", zh: "跳过(&S)")),
    ];
    let labels: Vec<(i32, &str)> = labels.into_iter().filter(|(id, _)| *id != REPLACE || offer_replace).collect();
    let texts: Vec<Vec<u16>> = labels.iter().map(|(_, s)| w(s)).collect();
    let buttons: Vec<Button> = texts.iter().zip(&labels).map(|(s, (id, _))| Button { id: *id, text: s.as_ptr() }).collect();
    let title = w(t!("Замена или пропуск файлов", "Replace or skip files", ja: "ファイルを置き換えるかスキップします", pt: "Substituir ou ignorar arquivos", zh: "替换或跳过文件"));
    let heading = w(&match items {
        [(one, false)] => tf!("Папка уже содержит файл «{}»", "The destination already has a file named \"{}\"", ja: "宛先には既に「{}」というファイルがあります", pt: "O destino já tem um arquivo chamado \"{}\"", zh: "文件夹中已有名为“{}”的文件", one),
        [(one, true)] => tf!("Папка уже содержит папку «{}»", "The destination already has a folder named \"{}\"", ja: "宛先には既に「{}」というフォルダーがあります", pt: "O destino já tem uma pasta chamada \"{}\"", zh: "文件夹中已有名为“{}”的文件夹", one),
        _ => tf!("Папка уже содержит {} таких имён", "The destination already has {} items with these names", ja: "宛先には同じ名前の項目が {} 個あります", pt: "O destino já tem {} itens com esses nomes", zh: "文件夹中已有 {} 个同名项", items.len()),
    });
    let content = w(&tf!(
        "Куда: {}\n\n«Заменить» удалит то, что там есть, и положит новое на его место; «Сохранить оба» положит новое с именем вида «имя (2)». Папки не заменяются, для них только «оба».",
        "Destination: {}\n\nReplace deletes what is there and puts the new one in its place; Keep both brings the new one in renamed, as \"name (2)\". Folders are never replaced, only kept both.",
        ja: "宛先: {}\n\n「置き換える」は既存の項目を削除して新しいものを入れます。「両方を保持」は「名前 (2)」のように改名して入れます。フォルダーは置き換えず、両方とも残します。",
        pt: "Destino: {}\n\nSubstituir apaga o que está lá e põe o novo no lugar; Manter os dois traz o novo renomeado, como \"nome (2)\". Pastas nunca são substituídas, só mantidas as duas.",
        zh: "目标：{}\n\n“替换”会删掉原有的项，把新的放进去；“保留两者”会把新的一份重命名（例如“名字 (2)”）后放入。文件夹不替换，只保留两者。",
        to.display()
    ));
    let mut c: Config = std::mem::zeroed();
    c.size = size_of::<Config>() as u32;
    c.parent = parent;
    c.flags = ALLOW_CANCEL;
    c.common_buttons = CANCEL_BUTTON;
    c.title = title.as_ptr();
    c.heading = heading.as_ptr();
    c.content = content.as_ptr();
    c.button_count = buttons.len() as u32;
    c.buttons = buttons.as_ptr();
    c.default_button = RENAME; // the one that loses nothing
    let mut picked = 0;
    let hr = dialog(&c, &mut picked, ptr::null_mut(), ptr::null_mut());
    if hr < 0 {
        return Err(format!("TaskDialogIndirect: 0x{hr:08X}"));
    }
    Ok(match picked {
        REPLACE => Clash::Replace,
        SKIP => Clash::Skip,
        RENAME => Clash::Rename,
        _ => Clash::Cancel,
    })
}

/// Asks once for every name `from` would overwrite in `to`, then carries the answer out: `Replace` deletes what is there
/// (files only: a folder stays and the new one arrives renamed), `Skip` drops those sources from `from`. None = cancelled.
pub fn settle(parent: HWND, from: Vec<PathBuf>, to: &Path) -> Option<Vec<PathBuf>> {
    let items = clashes(&from, to);
    if items.is_empty() {
        return Some(from);
    }
    // a box that cannot be shown must not lose the files: keep both, the way this worked before
    let choice = unsafe { show(parent, to, &items) }.unwrap_or(Clash::Rename);
    match choice {
        Clash::Cancel => None,
        Clash::Rename => Some(from),
        Clash::Skip => Some(from.into_iter().filter(|p| {
            p.file_name().map_or(true, |n| std::fs::symlink_metadata(to.join(n)).is_err())
        }).collect()),
        Clash::Replace => {
            for (name, is_dir) in &items {
                if *is_dir {
                    continue; // never deleted for this: the folder stays, the new one arrives beside it
                }
                if std::fs::remove_file(to.join(name)).is_err() {
                    let text = w(&tf!("«{}» удалить не удалось: возможно, занят. Останется «оба».",
                        "\"{}\" could not be deleted, it may be in use; this one will be kept both.",
                        ja: "「{}」を削除できませんでした。使用中の可能性があります。この項目は両方とも残します。",
                        pt: "\"{}\" não pôde ser apagado, talvez esteja em uso; este será mantido como os dois.",
                        zh: "“{}”删不掉，可能正被其他程序使用；这一项改为保留两者。", name));
                    unsafe { MessageBoxW(parent, text.as_ptr(), w("RustShell").as_ptr(), MB_ICONWARNING) };
                }
            }
            Some(from)
        }
    }
}
