// RustShell: modified from WinRust (https://github.com/Lemxy/WinRust). Changes: see CHANGES.md. Copyright (c) 2026 lijinjie2022 for these changes.
//! The hot-pluggable volumes — a USB stick, a memory card, a phone in file mode — that the bar's hot-plug icon and the
//! Dock's device cells stand for: which of them are there, how much room is left, and how to take one out safely.
//!
//! "Hot-pluggable" is asked of the device, not guessed from the letter: a stick reads DRIVE_REMOVABLE, while a USB hard
//! disk reads DRIVE_FIXED but still answers IOCTL_STORAGE_GET_HOTPLUG_INFO with DeviceHotplug — both can be pulled, and
//! both are what "Safely Remove Hardware" lists. A fixed system disk answers neither, so it never shows up here.
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, FlushFileBuffers, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_STORAGE_EJECT_MEDIA, IOCTL_STORAGE_GET_HOTPLUG_INFO, IOCTL_STORAGE_MEDIA_REMOVAL, PREVENT_MEDIA_REMOVAL, STORAGE_HOTPLUG_INFO,
};

/// `DRIVE_REMOVABLE` from winbase.h, which windows-sys does not export.
const DRIVE_REMOVABLE: u32 = 2;

/// One hot-pluggable volume that is there now.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Drive {
    /// 'H'.
    pub letter: char,
    /// The volume's own name ("SanDisk"), empty when it has none.
    pub label: String,
    /// Bytes the volume holds, and bytes still free on it.
    pub total: u64,
    pub free: u64,
}

impl Drive {
    /// "H:\" — what the shell opens for this volume.
    pub fn root(&self) -> String {
        format!("{}:\\", self.letter)
    }
    /// "H: SanDisk" / "H:" — the name a menu item or a tip shows.
    pub fn title(&self) -> String {
        if self.label.is_empty() {
            format!("{}:", self.letter)
        } else {
            format!("{}: {}", self.letter, self.label)
        }
    }
    /// "13.4 GB of 28.6 GB free" in the UI language.
    pub fn space(&self) -> String {
        crate::tf!("свободно {} из {}", "{} free of {}", ja: "{} / {} 空き", pt: "{} livres de {}", zh: "{} 可用，共 {}", gb(self.free), gb(self.total))
    }
    /// "15.2 GB used, 13.4 GB free of 28.6 GB" in the UI language — what the tip over a drive's cell says, where the letter
    /// alone left the user guessing how much room was left on the stick they were about to fill.
    pub fn fill(&self) -> String {
        crate::tf!(
            "занято {}, свободно {} из {}",
            "{} used, {} free of {}",
            ja: "{} 使用中、{} / {} 空き",
            pt: "{} usados, {} livres de {}",
            zh: "已用 {}，可用 {}，共 {}",
            gb(self.total.saturating_sub(self.free)), gb(self.free), gb(self.total)
        )
    }
}

/// Bytes in the unit Windows shows them in: GB from 1 GiB, MB from 1 MiB, else KB; one decimal in the language's separator.
pub fn gb(n: u64) -> String {
    let (v, unit) = if n >= 1 << 30 {
        (n as f64 / (1u64 << 30) as f64, "GB")
    } else if n >= 1 << 20 {
        (n as f64 / (1u64 << 20) as f64, "MB")
    } else {
        (n as f64 / 1024.0, "KB")
    };
    if crate::dot!() {
        format!("{v:.1} {unit}")
    } else {
        format!("{v:.1} {unit}").replace('.', ",")
    }
}

/// The hot-pluggable volumes that are there now, in drive-letter order.
pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        if !hotplug(letter) {
            continue;
        }
        let root = wide(&format!("{letter}:\\"));
        let mut name = [0u16; 261];
        let mut fs = [0u16; 261];
        let has_name = unsafe { GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), name.len() as u32, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), fs.len() as u32) } != 0;
        let label = if has_name { String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(0)]) } else { String::new() };
        // a card reader with no card in it, an empty slot: no room to report, and nothing to open
        let mut free = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut total_free) } == 0 {
            continue;
        }
        out.push(Drive { letter, label, total, free });
    }
    out
}

/// Is the volume on `letter` one that can be pulled out with the power on?
pub fn hotplug(letter: char) -> bool {
    let root = wide(&format!("{letter}:\\"));
    // a stick, a card, a floppy: the volume itself says it is removable media
    if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOVABLE {
        return true;
    }
    // a USB hard disk reads as a fixed disk; the device behind it still knows it can be unplugged
    let dev = wide(&format!("\\\\.\\{letter}:"));
    let h = unsafe { CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut info: STORAGE_HOTPLUG_INFO = unsafe { zeroed() };
    info.Size = size_of::<STORAGE_HOTPLUG_INFO>() as u32;
    let mut got = 0u32;
    let ok = unsafe { DeviceIoControl(h, IOCTL_STORAGE_GET_HOTPLUG_INFO, std::ptr::null(), 0, &mut info as *mut _ as *mut _, size_of::<STORAGE_HOTPLUG_INFO>() as u32, &mut got, std::ptr::null_mut()) };
    unsafe { CloseHandle(h) };
    ok != 0 && info.DeviceHotplug
}

/// Why a volume would not come out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EjectError {
    /// Something still has a file on it open: the system refused the lock, and taking it out anyway could lose data.
    Busy,
    /// No rights on the volume, or the volume is read-only.
    Denied,
    /// The drive was already gone.
    Gone,
    /// Anything else, as the Win32 code.
    Code(u32),
}

impl EjectError {
    /// The sentence a menu or a card shows for this failure.
    pub fn text(self) -> String {
        match self {
            EjectError::Busy => crate::t!(
                "Диск занят: закройте открытые на нём файлы и попробуйте снова",
                "The drive is in use: close the files open on it and try again",
                ja: "ドライブは使用中です。開いているファイルを閉じてから再試行してください",
                pt: "A unidade está em uso: feche os arquivos abertos nela e tente de novo",
                zh: "设备正在使用中：请关闭该设备上打开的文件后再试"
            )
            .to_string(),
            EjectError::Denied => crate::t!(
                "Нет прав на извлечение этого диска",
                "No rights to remove this drive",
                ja: "このドライブを取り出す権限がありません",
                pt: "Sem permissão para remover esta unidade",
                zh: "没有安全弹出该设备的权限"
            )
            .to_string(),
            EjectError::Gone => crate::t!("Диск уже отключён", "The drive is already gone", ja: "ドライブはすでに取り外されています", pt: "A unidade já foi removida", zh: "该设备已经不在了").to_string(),
            EjectError::Code(c) => crate::tf!("Ошибка {}", "Error {}", ja: "エラー {}", pt: "Erro {}", zh: "错误 {}", c),
        }
    }
}

/// Takes the volume on `letter` out the way "Safely Remove Hardware" does: lock it against new opens, flush it, dismount
/// it, allow the media out and ask the drive to eject. A stick leaves the list of drives a moment after this returns.
pub fn eject(letter: char) -> Result<(), EjectError> {
    let dev = wide(&format!("\\\\.\\{letter}:"));
    let mut h = unsafe { CreateFileW(dev.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        // some volumes are read-only, and several USB bridges refuse write access: ask again with no access at all
        h = unsafe { CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
    }
    if h == INVALID_HANDLE_VALUE {
        return Err(match unsafe { GetLastError() } {
            2 | 3 => EjectError::Gone, // ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND
            5 => EjectError::Denied,
            c => EjectError::Code(c),
        });
    }
    unsafe { FlushFileBuffers(h) }; // whatever the cache still holds goes to the media before it is cut loose
    let mut got = 0u32;
    if unsafe { DeviceIoControl(h, FSCTL_LOCK_VOLUME, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) } == 0 {
        unsafe { CloseHandle(h) };
        return Err(EjectError::Busy);
    }
    unsafe {
        DeviceIoControl(h, FSCTL_DISMOUNT_VOLUME, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut());
        let mut mr = PREVENT_MEDIA_REMOVAL { PreventMediaRemoval: false };
        DeviceIoControl(h, IOCTL_STORAGE_MEDIA_REMOVAL, &mut mr as *mut _ as *mut _, size_of::<PREVENT_MEDIA_REMOVAL>() as u32, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut());
    }
    let ok = unsafe { DeviceIoControl(h, IOCTL_STORAGE_EJECT_MEDIA, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) };
    let code = unsafe { GetLastError() };
    unsafe { CloseHandle(h) };
    if ok != 0 {
        return Ok(());
    }
    Err(match code {
        2 | 3 | 21 => EjectError::Gone,          // ERROR_NOT_READY: the drive pulled itself out under us
        5 => EjectError::Denied,
        32 | 33 => EjectError::Busy,             // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
        c => EjectError::Code(c),
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::gb;

    #[test]
    fn sizes_read_like_a_file_manager() {
        assert_eq!(gb(0), if crate::dot!() { "0.0 KB" } else { "0,0 KB" });
        assert_eq!(gb(13_775 * 1024 * 1024), if crate::dot!() { "13.5 GB" } else { "13,5 GB" });
    }
}
