//! Bluetooth battery: the level a paired device reports, shown on the bar next to the volume and the laptop's own battery.
//! The number comes from the device node property `DEVPKEY_Bluetooth_Battery`, which the Bluetooth stack fills from the GATT
//! battery service (BLE) or from AVRCP (headsets) and which the system's own "Bluetooth & other devices" page displays. The
//! device association (AEP) store, the obvious other candidate, answers nothing for every battery key on a real machine, so it
//! is only kept here as a diagnostic (`--bt-props`).
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering::Relaxed};
use std::sync::Mutex;
use windows::core::{IInspectable, Interface, HSTRING};
use windows::Devices::Enumeration::DeviceInformation;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_Status, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_PHANTOM,
};
use windows_sys::Win32::Foundation::DEVPROPKEY;

// cfgmgr32's property reader is not in windows-sys: one declaration is cheaper than a whole extra crate for one call.
// raw-dylib: the name resolves against cfgmgr32.dll itself, with no import library to find at link time. The exported name is
// "CM_Get_DevNode_PropertyW"; the type is an out parameter, so it is a pointer, unlike the SetupDi style that takes no type.
#[link(name = "cfgmgr32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CM_Get_DevNode_PropertyW(dn: u32, key: *const DEVPROPKEY, ty: *mut u32, buf: *mut u8, len: *mut u32, flags: u32) -> u32;
    fn CM_Get_DevNode_Property_Keys(dn: u32, keys: *mut DEVPROPKEY, len: *mut u32, flags: u32) -> u32;
}

/// What a device is, which decides the glyph the bar draws for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mouse,
    Keyboard,
    /// A headset or a speaker: anything that plays sound.
    Audio,
    Other,
}

/// One device that reports a level.
#[derive(Clone)]
pub struct Dev {
    pub name: String,
    pub pct: i32,
    pub charging: bool,
    pub kind: Kind,
}

/// What the bar draws and its tooltip lists, lowest level first. A mutex rather than a thread-local value: the worker fills
/// it and the painter reads it, and the painter uses `try_lock` so a paint never waits for a read.
static LIST: Mutex<Vec<Dev>> = Mutex::new(Vec::new());
/// The lowest level, or -1 when nothing reports one: the layout and the paint read this instead of the list, so a cell's
/// width never depends on a lock.
static LOW: AtomicI32 = AtomicI32::new(-1);
/// How many cells the bar gives to devices: the layout needs the count before it may touch the list.
static COUNT: AtomicI32 = AtomicI32::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
static STAMP: AtomicI64 = AtomicI64::new(0); // when the last read started, so a new one is not started every tick
/// (name, address, level, kind, when it was last seen): carries a level across a read that missed the device, see `read`.
static SEEN: Mutex<Vec<(String, String, i32, Kind, i64)>> = Mutex::new(Vec::new());
const KEEP_MS: i64 = 30 * 60_000; // a level outlives a missed enumeration for half an hour
/// When the system last said a device node came or went: for ten seconds after that the bar reads every second, so a device
/// that just connected shows its level as soon as the stack publishes it, without polling that fast for the rest of the day.
static CHANGE: AtomicI64 = AtomicI64::new(0);
const WATCH_MS: i64 = 10_000;
/// The Bluetooth addresses the stack calls connected, and when that was last asked: `watch` refreshes it on its own thread and
/// the reads only look, because asking costs a call per device and must never hold up a paint or a level scan.
static LIVE: Mutex<Option<(std::collections::HashSet<String>, i64)>> = Mutex::new(None);
static LIVE_BUSY: AtomicBool = AtomicBool::new(false);
static LIVE_STAMP: AtomicI64 = AtomicI64::new(0);
/// How often the connected set is re-asked. Two seconds is the shortest wait that costs nothing noticeable and still makes a
/// headset's cell appear or vanish while the user is looking at the bar.
const LIVE_MS: i64 = 2_000;

/// The one filter that asks the association store for the devices it calls connected, which is what the bar shows.
const ONLY_CONNECTED: &str = "System.Devices.Aep.IsConnected:=System.StructuredQueryType.Boolean#True";
const BT_AEP: &str = r#"System.Devices.Aep.ProtocolId:="{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}""#;
const P_PCT: &str = "System.Devices.BatteryLife";
const P_CHG: &str = "System.Devices.BatteryPlusCharging";
const P_CON: &str = "System.Devices.Aep.IsConnected";
/// DEVPKEY_Bluetooth_Battery {104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2: the per-node level the stack keeps.
const PKEY_BT: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };
/// DEVPKEY_Device_FriendlyName {A45C254E-DF1C-4EFD-8020-67D146A850E0}, 14: the node's own name ("MINISO-A18 Hands-Free AG").
const PKEY_NAME: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
/// DEVPKEY_Device_IsPresent {A45C254E-DF1C-4EFD-8020-67D146A850E0}, 17: whether the node stands for a device that is plugged in
/// (or, for Bluetooth, connected) right now — the flag that was looked for first, see `node_probe`.
const PKEY_PRESENT: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 17 };
const DEVPROP_TYPE_BYTE: u32 = 3;
const DEVPROP_TYPE_UINT16: u32 = 5;
const DEVPROP_TYPE_UINT32: u32 = 7;
const DEVPROP_TYPE_STRING: u32 = 0x12;
/// What `--bt-props` asks for and prints: every key a battery could hide behind, plus the ids that tie a node to a device.
const PROBE: &[&str] = &[
    P_PCT,
    P_CHG,
    "System.Devices.BatteryPlusChargingText",
    "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2",
    P_CON,
    "System.Devices.Connected",
    "System.Devices.Aep.DeviceAddress",
    "System.Devices.DeviceInstanceId",
    "System.Devices.ContainerId",
    "System.Devices.Aep.ContainerId",
    "System.Devices.ModelName",
    "System.Devices.Category",
];
/// The service suffixes a node's friendly name carries: "MINISO-A18 Hands-Free AG" is the headset "MINISO-A18".
const SUFFIXES: &[&str] = &[" Hands-Free", " Hands-free", " Handsfree", " Avrcp", " AVRCP", " A2DP", " AVCTP", " Headset", " 音频"];

/// The bar's list, or an empty one while a read is in flight.
pub fn list() -> Vec<Dev> {
    LIST.try_lock().map(|v| v.clone()).unwrap_or_default()
}

/// The lowest level on the bar, or -1 when no device reports one.
pub fn low() -> i32 {
    LOW.load(Relaxed)
}

/// How many device cells the bar draws.
pub fn count() -> i32 {
    COUNT.load(Relaxed)
}

/// Whether the bar has any Bluetooth cell at all.
pub fn has() -> bool {
    count() > 0
}

/// The tooltip of one device cell.
pub fn tip_of(i: usize) -> String {
    let v = list();
    match v.get(i) {
        Some(d) => format!("{} {}%{}{}", d.name, d.pct, if d.charging { " ⌁" } else { "" }, match d.kind {
            Kind::Mouse => " · 鼠标",
            Kind::Keyboard => " · 键盘",
            Kind::Audio => " · 音频",
            Kind::Other => "",
        }),
        None => String::new(),
    }
}

#[cfg(test)]
/// Lets a test pretend a device reports a level, so the group's width can be checked without Bluetooth.
pub fn set_low_for_test(p: i32, n: i32) {
    LOW.store(p, Relaxed);
    COUNT.store(n, Relaxed);
}

/// A boxed property value as an integer, whatever box it came in: the store answers u32 for the level, i32 for the flag.
fn num(v: &IInspectable) -> Option<i32> {
    if let Ok(r) = v.cast::<windows::Foundation::IReference<u32>>() {
        if let Ok(n) = r.Value() {
            return Some(n as i32);
        }
    }
    if let Ok(r) = v.cast::<windows::Foundation::IReference<i32>>() {
        if let Ok(n) = r.Value() {
            return Some(n);
        }
    }
    None
}

fn prop(info: &DeviceInformation, key: &str) -> Option<IInspectable> {
    info.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()
}

/// A UTF-16 buffer with its terminator, for the wide-string APIs.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Milliseconds since boot, the clock every wait here is measured on.
fn tick_ms() -> i64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() as i64 }
}

/// Every device instance id, wide and NUL-terminated per id: the nodes are the only place the stack keeps the level.
fn all_ids() -> Vec<Vec<u16>> {
    let mut size: u32 = 0;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut size, std::ptr::null(), 0) != 0 || size == 0 {
            return Vec::new();
        }
    }
    let mut buf = vec![0u16; size as usize + 2];
    unsafe {
        if CM_Get_Device_ID_ListW(std::ptr::null(), buf.as_mut_ptr(), size + 2, 0) != 0 {
            return Vec::new();
        }
    }
    // a REG_MULTI_SZ: ids back to back, the list ends at an empty one
    buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(|s| s.to_vec()).collect()
}

/// The Bluetooth nodes only ("BTHLE\...", "BTHENUM\..."): a full enumeration costs a lookup per device, so the rest is skipped
/// before any property is read.
fn bt_ids() -> Vec<Vec<u16>> {
    all_ids()
        .into_iter()
        .filter(|id| {
            let s = String::from_utf16_lossy(id);
            s.starts_with("BTHLE\\") || s.starts_with("BTHENUM\\")
        })
        .collect()
}

/// A device instance id with the terminator cfgmgr32 wants. The id list hands the ids out back to back in one buffer, so a
/// slice of it is not a string yet: without a NUL after it, `CM_Locate_DevNodeW` reads on into the next id and answers
/// `CR_INVALID_DEVNODE`, which is why the same node located fine in one pass and not in the next.
fn z(id: &[u16]) -> Vec<u16> {
    let mut v = Vec::with_capacity(id.len() + 1);
    v.extend_from_slice(id);
    v.push(0);
    v
}

/// Whether the node is in the machine's device tree *right now*. A paired device that is switched off keeps a phantom node
/// that still carries the level it had when it went away — that is the row Windows' own page shows — and precisely that row
/// must leave the bar the moment the device disconnects. Locating without `CM_LOCATE_DEVNODE_PHANTOM` is the test: it answers
/// success only for a node that is present, and fails with `CR_NO_SUCH_DEVNODE` for the phantom one.
fn present(id: &[u16]) -> bool {
    let mut inst: u32 = 0;
    let id = z(id);
    unsafe { CM_Locate_DevNodeW(&mut inst, id.as_ptr(), 0) == 0 }
}

/// A numeric device node property, whatever width the stack reported it in (a byte, a word, a dword).
fn node_u32(id: &[u16], key: &DEVPROPKEY) -> Option<u32> {
    let (v, _) = node_num(id, key)?;
    Some(v)
}

/// The value and the property type, for the probe and for the width the value came in.
fn node_num(id: &[u16], key: &DEVPROPKEY) -> Option<(u32, u32)> {
    let mut inst: u32 = 0;
    let id = z(id);
    unsafe {
        if CM_Locate_DevNodeW(&mut inst, id.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM) != 0 {
            return None;
        }
        // one call with room for any integer width: the size query pass alone answers CR_BUFFER_SMALL, not a value
        let (mut ty, mut n) = (0u32, 16u32);
        let mut buf = [0u8; 16];
        if CM_Get_DevNode_PropertyW(inst, key, &mut ty, buf.as_mut_ptr(), &mut n, 0) != 0 || n == 0 {
            return None;
        }
        let v = match ty {
            DEVPROP_TYPE_BYTE => buf[0] as u32,
            DEVPROP_TYPE_UINT16 => u16::from_le_bytes([buf[0], buf[1]]) as u32,
            _ => u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]),
        };
        Some((v, ty))
    }
}

/// A string device node property.
fn node_str(id: &[u16], key: &DEVPROPKEY) -> Option<String> {
    let mut inst: u32 = 0;
    let id = z(id);
    unsafe {
        if CM_Locate_DevNodeW(&mut inst, id.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM) != 0 {
            return None;
        }
        let mut buf = vec![0u16; 260];
        let (mut ty, mut n) = (0u32, (buf.len() * 2) as u32);
        if CM_Get_DevNode_PropertyW(inst, key, &mut ty, buf.as_mut_ptr() as *mut u8, &mut n, 0) != 0 || ty != DEVPROP_TYPE_STRING {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// The name without the service suffix the node adds.
fn tidy(name: &str) -> String {
    let mut s = name;
    for suf in SUFFIXES {
        if let Some(i) = s.find(suf) {
            s = &s[..i];
        }
    }
    s.trim().to_string()
}

/// The Bluetooth address (12 hex digits) inside an instance id, uppercase: "BTHLE\Dev_e4002d3d6868\..." -> "E4002D3D6868".
/// The address is the *last* hex run of that length: a service node's GUID can hold a twelve digit run of its own
/// ("{...-a1b0-13162b15c892}"), and the address always ends the id, right before the "_C00000000" of the device interface.
fn address(id: &[u16]) -> Option<String> {
    hex_run_last(&String::from_utf16_lossy(id).to_uppercase())
}

/// The same for any string, uppercase or not.
fn hex_addr(s: &str) -> Option<String> {
    let up = s.to_uppercase();
    // an id built from a service GUID ("BTHENUM\{0000110b-...}_VID&..&FC58FAC8402A") carries the address after "DEV_" and the
    // GUID's own tail looks like a twelve digit run, so the marked position wins and the plain scan is only the fallback
    let at = up.find("DEV_").map(|i| i + 4).unwrap_or(0);
    hex_run(&up[at..]).or_else(|| hex_run_last(&up))
}

/// The first bounded run of twelve hex digits in `s`.
fn hex_run(s: &str) -> Option<String> {
    hex_runs(s).into_iter().next()
}

/// The last one: a service node ends in the address ("...\7&20fb3ca5&0&B8D43EC47228_C00000000") while the service GUID in
/// front of it ends in "0000-1000-8000-00805f9b34fb", a twelve digit run of its own.
fn hex_run_last(s: &str) -> Option<String> {
    hex_runs(s).into_iter().next_back()
}

fn hex_runs(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let hex = |c: u8| c.is_ascii_hexdigit();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 12 <= b.len() {
        let bounded = (i == 0 || !hex(b[i - 1])) && (i + 12 == b.len() || !hex(b[i + 12]));
        if bounded && b[i..i + 12].iter().all(|&c| hex(c)) {
            out.push(String::from_utf8_lossy(&b[i..i + 12]).into_owned());
            i += 12;
            continue;
        }
        i += 1;
    }
    out
}

/// The service class the device offers, from the service GUID in a node's id: sound (that is a headset or a speaker) or not.
fn plays_sound(id: &[u16]) -> bool {
    // A2DP source/sink, AVRCP control/target, hands-free and headset: every audio profile the stack registers a node for
    let s = String::from_utf16_lossy(id).to_lowercase();
    ["00001108", "0000110a", "0000110b", "0000110c", "0000110e", "0000111e", "0000111f"].iter().any(|g| s.contains(g))
}

/// The class of every HID collection that belongs to a Bluetooth address, from the device tree: "HID\..." instance names carry
/// the address ("..._DEV_VID&0232c2_PID&6621_REV&0001_e4002d3d6868&Col01"), which is how a mouse and a keyboard are told apart
/// even when the device is switched off and its nodes are phantom (a devnode walk cannot reach those).
fn hid_classes() -> std::collections::HashMap<String, Kind> {
    use std::collections::HashMap;
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ};
    let mut map: HashMap<String, Kind> = HashMap::new();
    let path = wide(r"SYSTEM\CurrentControlSet\Enum\HID");
    unsafe {
        let (mut root, mut vid): (HKEY, HKEY) = (std::ptr::null_mut(), std::ptr::null_mut());
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut root) != 0 {
            return map;
        }
        for i in 0.. {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, name.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            let sub = wide(&String::from_utf16_lossy(&name[..len as usize]));
            if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut vid) != 0 {
                continue;
            }
            // the address and the collection number live in the parent key's name ("..._Dev_VID&0232c2_..._e4002d3d6868&Col01"),
            // the instance below it is only a location ("9&af38037&0&0000")
            let parent = &String::from_utf16_lossy(&name[..len as usize]);
            let addr = hex_addr(parent);
            if addr.is_none() {
                RegCloseKey(vid);
                continue;
            }
            for j in 0.. {
                let mut inst = [0u16; 512];
                let mut ilen = inst.len() as u32;
                if RegEnumKeyExW(vid, j, inst.as_mut_ptr(), &mut ilen, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                    break;
                }
                // the collection's class: a keyboard or a mouse, the class GUIDs Windows uses for both
                let mut buf = [0u16; 64];
                let mut n = (buf.len() * 2) as u32;
                let key = wide("ClassGUID");
                if RegGetValueW(vid, inst.as_ptr(), key.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut n) != 0 {
                    continue;
                }
                let class = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]).to_lowercase();
                let kind = if class.contains("4d36e96b") {
                    Kind::Keyboard // keyboard
                } else if class.contains("4d36e96f") {
                    Kind::Mouse // mouse
                } else {
                    continue;
                };
                // a combo device reports both: the keyboard is what the user thinks of it as
                match map.get(addr.as_ref().unwrap()) {
                    Some(Kind::Keyboard) => {}
                    _ => {
                        map.insert(addr.clone().unwrap(), kind);
                    }
                }
            }
            RegCloseKey(vid);
        }
        RegCloseKey(root);
    }
    map
}

/// What a node is: sound first (a node's own service says so), then the HID collections of its address, then the name, which
/// is all that is left for a BLE keyboard whose HID collections the tree keeps without an address ("ConvertedDevice").
fn kind_of(id: &[u16], name: &str, hid: &std::collections::HashMap<String, Kind>) -> Kind {
    if plays_sound(id) {
        return Kind::Audio;
    }
    if let Some(k) = address(id).and_then(|a| hid.get(&a)) {
        return *k;
    }
    let l = name.to_lowercase();
    if l.contains("keyboard") || l.contains("kb") || l.contains('键') {
        return Kind::Keyboard;
    }
    if l.contains("mouse") || l.contains("触控") || l.contains('鼠') {
        return Kind::Mouse;
    }
    if l.contains("headset") || l.contains("buds") || l.contains("speaker") || l.contains("audio") || l.contains('耳') || l.contains('音') {
        return Kind::Audio;
    }
    Kind::Other
}

/// Every paired address the machine knows, and whether its nodes say it speaks Bluetooth Low Energy: the list the connection
/// question is asked for, one entry per device however many service nodes it has.
fn address_list() -> Vec<(String, bool)> {
    let mut seen: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    for id in bt_ids() {
        let s = String::from_utf16_lossy(&id);
        // the address is the last hex run of the id: a service GUID in the middle of it can hold a twelve digit run of its own
        // ("...-bd1f-596c-a1b0-13162b15c892}"), and asking the stack about a GUID tail would be a call about nothing
        let Some(a) = hex_run_last(&s.to_uppercase()) else { continue };
        // "BTHLE\Dev_..." is the low-energy enumerator: those addresses have to be asked as a BLE device, the rest as classic
        let le = s.starts_with("BTHLE\\");
        let e = seen.entry(a).or_insert(false);
        *e = *e || le;
    }
    let mut v: Vec<(String, bool)> = seen.into_iter().collect();
    v.sort();
    v
}

/// The addresses the Bluetooth stack itself calls connected: `BluetoothDevice` and `BluetoothLEDevice` per paired address, one
/// call each, and `ConnectionStatus` — the very answer Settings prints as "Connected" instead of "Paired".
///
/// The other candidate, the association store's `System.Devices.Aep.IsConnected`, says the same thing and is what Windows'
/// own page reads, but its query stalls for tens of seconds at a time on this machine (the store ends up blocked behind an
/// earlier query), and a bar cannot hang behind that. Asking the device objects directly costs a few milliseconds per device
/// and does not touch the store at all. `None` only when there is nothing to ask (no Bluetooth radio, no paired device).
fn connected() -> Option<std::collections::HashSet<String>> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
    unsafe {
        // WinRT on a plain worker thread has no apartment of its own; the stack also wants one to answer at all
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let list = address_list();
    if list.is_empty() {
        return None;
    }
    let mut set: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut answered = 0usize;
    for (addr, le) in list {
        let Ok(v) = u64::from_str_radix(&addr, 16) else { continue };
        // the 48-bit address as the number WinRT wants: "3015F500025E" is 0x3015F500025E
        let status = if le {
            BluetoothLEDevice::FromBluetoothAddressAsync(v)
                .and_then(|op| op.join())
                .and_then(|d| d.ConnectionStatus())
        } else {
            BluetoothDevice::FromBluetoothAddressAsync(v)
                .and_then(|op| op.join())
                .and_then(|d| d.ConnectionStatus())
        };
        match status {
            Ok(s) => {
                answered += 1;
                if s == BluetoothConnectionStatus::Connected {
                    set.insert(addr);
                }
            }
            // an address the stack will not even describe is not connected: it is a stale pair, and showing it would be the ghost
            // cell this whole path exists to keep off the bar
            Err(_) => answered += 1,
        }
    }
    if answered == 0 {
        None
    } else {
        Some(set)
    }
}

/// One address at a time, with what the stack answers: `--bt-live`, the way to see which call says what.
pub fn live_probe() -> Vec<(String, bool, String)> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let mut out = Vec::new();
    for (addr, le) in address_list() {
        let v = u64::from_str_radix(&addr, 16).unwrap_or(0);
        let r = if le {
            BluetoothLEDevice::FromBluetoothAddressAsync(v).and_then(|op| op.join()).and_then(|d| d.ConnectionStatus())
        } else {
            BluetoothDevice::FromBluetoothAddressAsync(v).and_then(|op| op.join()).and_then(|d| d.ConnectionStatus())
        };
        out.push((
            addr,
            le,
            match r {
                Ok(s) => format!("{}", if s == BluetoothConnectionStatus::Connected { "connected" } else { "paired" }),
                Err(e) => format!("error {e:?}"),
            },
        ));
    }
    out
}

/// The connected set the last refresh found, without asking again: `read` gates its rows on this.
fn live_snapshot() -> Option<std::collections::HashSet<String>> {
    LIVE.lock().ok().and_then(|g| g.as_ref().map(|(s, _)| s.clone()))
}

/// Remembers an answer and says whether the set of connected devices moved, which is what makes the bar re-read the levels.
fn live_store(set: std::collections::HashSet<String>) -> bool {
    let mut moved = true;
    if let Ok(mut g) = LIVE.lock() {
        moved = g.as_ref().map(|(was, _)| was != &set).unwrap_or(true);
        *g = Some((set, tick_ms()));
    }
    moved
}

/// Every device that reports a level, lowest first. Only the devices Windows says are connected: a device that is merely paired
/// keeps its nodes, and its last level, in the tree — Windows shows that row on its own page, and the bar must not.
fn read() -> Vec<Dev> {
    let mut out: Vec<Dev> = Vec::new();
    let hid = hid_classes();
    // what counts as connected this time: the set `watch` last refreshed, or a direct answer when this is the session's first
    // read (a launch, or `--bt-battery`), since the bar must not start out with the ghosts of every paired device
    let conn = match live_snapshot() {
        Some(set) => Some(set),
        None => connected().inspect(|set| {
            live_store(set.clone());
        }),
    };
    // the addresses the bar may show, seen in any pass: a device that is no longer connected has none, so it cannot survive the
    // merge below, while one that is connected but missed by a pass is still carried
    let mut live: std::collections::HashSet<String> = std::collections::HashSet::new();
    // the address of every device read this time, by name: the memory below is keyed by address, the bar by name
    let mut addr_of: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    // three passes: cfgmgr32 drops a node from the id list now and then (the same pass answered 3 devices, then 1, then 2), so
    // one pass would make the bar flicker between levels
    for _ in 0..3 {
        for id in bt_ids() {
            let addr = address(&id);
            let here = match (&conn, addr.as_deref()) {
                // the store answers for the address, which is what a node of a merely paired device lacks
                (Some(set), Some(a)) => set.contains(a),
                // no address to match on: nothing can be said about it, and a guess would be a ghost cell
                (Some(_), None) => false,
                (None, _) => present(&id),
            };
            if !here {
                continue;
            }
            if let Some(a) = &addr {
                live.insert(a.clone());
            }
            // the level key is what the system's own page shows; a node without it is a service, not a battery
            let Some(pct) = node_u32(&id, &PKEY_BT).filter(|p| *p <= 100) else { continue };
            let name = tidy(&node_str(&id, &PKEY_NAME).unwrap_or_default());
            if name.is_empty() {
                continue;
            }
            let kind = kind_of(&id, &name, &hid);
            // the address is what the merge below asks about: a node whose address does not parse has only its name to go by
            let key = match &addr {
                Some(a) => a.clone(),
                None => format!("name:{name}"),
            };
            live.insert(key.clone());
            addr_of.insert(name.clone(), key);
            // a headset answers on its hands-free node and its audio node: keep one row per name, the lower level (the one
            // worth showing)
            match out.iter_mut().find(|d| d.name == name) {
                Some(d) if d.pct as u32 > pct => {
                    d.pct = pct as i32;
                    d.kind = kind;
                }
                Some(_) => {}
                None => out.push(Dev { name, pct: pct as i32, charging: false, kind }),
            }
        }
    }
    // fold this pass' devices into the memory the bar draws from
    let now = tick_ms();
    if let Ok(mut seen) = SEEN.lock() {
        return fold(&mut seen, &out, &addr_of, &live, now);
    }
    out.sort_by_key(|d| d.pct);
    out
}

/// One remembered device: (name, address, level, kind, when it was last read).
type Seen = (String, String, i32, Kind, i64);

/// Folds one read's devices into the memory the bar draws from. A device whose address no longer has a node in the tree is
/// dropped in this very read — switched off, out of range, gone — while one that is still in the tree and was merely missed by
/// this pass keeps the level it had, so a cell does not blink. The time limit is the outer bound for an address that never
/// comes back at all.
fn fold(
    seen: &mut Vec<Seen>,
    out: &[Dev],
    addr_of: &std::collections::HashMap<String, String>,
    live: &std::collections::HashSet<String>,
    now: i64,
) -> Vec<Dev> {
    for d in out {
        let addr = addr_of.get(&d.name).cloned().unwrap_or_else(|| format!("name:{}", d.name));
        match seen.iter_mut().find(|s| s.0 == d.name) {
            Some(s) => {
                s.1 = addr;
                s.2 = d.pct;
                s.3 = d.kind;
                s.4 = now;
            }
            None => seen.push((d.name.clone(), addr, d.pct, d.kind, now)),
        }
    }
    seen.retain(|s| live.contains(&s.1) && now - s.4 < KEEP_MS);
    let mut v: Vec<Dev> = seen.iter().map(|s| Dev { name: s.0.clone(), pct: s.2, charging: false, kind: s.3 }).collect();
    v.sort_by_key(|d| d.pct);
    v
}

/// What the HID tree says a Bluetooth address is, plus the address each node carries: `--bt-hid`, the way to see why a device
/// got a plain Bluetooth glyph instead of a mouse or a keyboard.
pub fn hid_probe() -> (Vec<(String, Kind)>, Vec<(String, String)>) {
    let m = hid_classes();
    let mut v: Vec<(String, Kind)> = m.into_iter().collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    let nodes = bt_ids().into_iter().map(|id| (hex_addr(&String::from_utf16_lossy(&id)).unwrap_or_default(), String::from_utf16_lossy(&id))).collect();
    (v, nodes)
}

/// Every HID instance key and the class its own key names: `--bt-hid` prints this raw, so a tree that answers nothing can be
/// told from a class that is read wrong.
pub fn hid_raw() -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ};
    let mut out = Vec::new();
    let path = wide(r"SYSTEM\CurrentControlSet\Enum\HID");
    unsafe {
        let (mut root, mut vid): (HKEY, HKEY) = (std::ptr::null_mut(), std::ptr::null_mut());
        let rc = RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut root);
        if rc != 0 {
            out.push((format!("open rc={rc}"), String::new()));
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, name.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            let sub = wide(&String::from_utf16_lossy(&name[..len as usize]));
            if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut vid) != 0 {
                continue;
            }
            for j in 0.. {
                let mut inst = [0u16; 512];
                let mut ilen = inst.len() as u32;
                if RegEnumKeyExW(vid, j, inst.as_mut_ptr(), &mut ilen, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                    break;
                }
                let mut buf = [0u16; 64];
                let mut n = (buf.len() * 2) as u32;
                let key = wide("ClassGUID");
                let rc = RegGetValueW(vid, inst.as_ptr(), key.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut n);
                let class = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1).min(64)]);
                out.push((String::from_utf16_lossy(&inst[..ilen as usize]), format!("rc={rc} n={n} {class}")));
            }
            RegCloseKey(vid);
        }
        RegCloseKey(root);
    }
    out
}

/// Every Bluetooth node with what it says, for `--bt-nodes`: the way to see whether enumeration or the property read is the
/// part that answers nothing on a machine.
pub fn nodes_probe() -> Vec<(String, Option<u32>, String)> {
    bt_ids()
        .into_iter()
        .map(|id| {
            let s = String::from_utf16_lossy(&id);
            // the codes, not the values: a locate that fails and a property that is missing look the same from outside
            let mut inst: u32 = 0;
            let zid = z(&id);
            let cr = unsafe { CM_Locate_DevNodeW(&mut inst, zid.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM) };
            let (mut status, mut problem) = (0u32, 0u32);
            let st = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, inst, 0) };
            let num = node_num(&id, &PKEY_BT);
            let named = node_str(&id, &PKEY_NAME).unwrap_or_default();
            let tag = format!(
                "locate={cr:#x} here={} st={st:#x}/{status:#x} prop={} name={named:?}",
                present(&id),
                num.map(|(v, t)| format!("{v} type={t}")).unwrap_or_else(|| "-".into())
            );
            (tag, num.map(|(v, _)| v), s)
        })
        .collect()
}

/// A fresh read, for `--bt-battery`.
pub fn read_once() -> Vec<Dev> {
    read()
}

/// Every property key a node carries, with its value as text: `--bt-keys <id>`, the way to find a flag that says whether a
/// paired device is connected (compare the node of a device that is on with one that is off).
pub fn node_keys(id: &str) -> Vec<(String, String)> {
    const CR_BUFFER_SMALL: u32 = 0x1a;
    let w = z(&id.encode_utf16().collect::<Vec<u16>>());
    let mut inst: u32 = 0;
    let mut out = Vec::new();
    unsafe {
        let lrc = CM_Locate_DevNodeW(&mut inst, w.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM);
        if lrc != 0 {
            return out;
        }
        let mut n: u32 = 0;
        // A null array is answered with CR_BUFFER_SMALL plus how many keys there are, counted in keys rather than bytes
        // (65 bytes would not hold a whole DEVPROPKEY), so the buffer below is sized and reported the same way.
        if CM_Get_DevNode_Property_Keys(inst, std::ptr::null_mut(), &mut n, 0) != CR_BUFFER_SMALL || n == 0 {
            return out;
        }
        let mut keys = vec![DEVPROPKEY { fmtid: GUID::from_u128(0), pid: 0 }; n as usize + 8];
        let mut got = keys.len() as u32;
        if CM_Get_DevNode_Property_Keys(inst, keys.as_mut_ptr(), &mut got, 0) != 0 {
            return out;
        }
        let count = (got as usize).min(keys.len());
        for k in &keys[..count] {
            let k = *k;
            let mut ty = 0u32;
            let mut len: u32 = 512;
            let mut buf = [0u8; 512];
            if CM_Get_DevNode_PropertyW(inst, &k, &mut ty, buf.as_mut_ptr(), &mut len, 0) != 0 {
                continue;
            }
            let value = match ty {
                1 => format!("{} (empty)", buf[0]),
                2 => format!("{}", buf[0]),
                3 => format!("{}", buf[0]),
                5 => format!("{}", u16::from_le_bytes([buf[0], buf[1]])),
                7 => format!("{}", u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
                0x10 => format!("{}", i64::from_le_bytes(buf[..8].try_into().unwrap_or([0; 8]))),
                0x11 => format!("{}", i64::from_le_bytes(buf[..8].try_into().unwrap_or([0; 8]))),
                0x12 => {
                    let u: Vec<u16> = (0..len as usize / 2).map(|i| u16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]])).collect();
                    let end = u.iter().position(|&c| c == 0).unwrap_or(u.len());
                    String::from_utf16_lossy(&u[..end])
                }
                _ => format!("<type {ty}, {len} bytes>"),
            };
            let g = k.fmtid;
            out.push((format!("{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}} {}",
                g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7], k.pid), value));
        }
    }
    out
}

/// What cfgmgr32 says about one instance id, for `--bt-node <id>`: the way to see a present node from a phantom one, which is
/// what decides whether a device still has a cell.
pub fn node_probe(id: &str) -> String {
    let w = z(&id.encode_utf16().collect::<Vec<u16>>());
    let (mut plain_i, mut ph_i) = (0u32, 0u32);
    let plain = unsafe { CM_Locate_DevNodeW(&mut plain_i, w.as_ptr(), 0) };
    let ph = unsafe { CM_Locate_DevNodeW(&mut ph_i, w.as_ptr(), CM_LOCATE_DEVNODE_PHANTOM) };
    let (mut st, mut pb) = (0u32, 0u32);
    let rc = unsafe { CM_Get_DevNode_Status(&mut st, &mut pb, ph_i, 0) };
    // DEVPKEY_Device_IsPresent {a45c254e-df1c-4efd-8020-67d146a850e0}, 17 and DEVPKEY_Device_LastRemovalDate 18? printed raw
    let mut present = String::from("-");
    let mut ty = 0u32;
    let mut n = 8u32;
    let mut buf = [0u8; 8];
    unsafe {
        if CM_Get_DevNode_PropertyW(ph_i, &PKEY_PRESENT, &mut ty, buf.as_mut_ptr(), &mut n, 0) == 0 {
            present = format!("ty={ty} v={}", buf[0]);
        }
    }
    format!("locate(0)={plain:#x} locate(phantom)={ph:#x} status={rc:#x} flags={st:#x} problem={pb:#x} ispresent={present}")
}

/// Appends a line to the file `RUSTSHELL_BT_LOG` names, and does nothing when it is unset: the way to watch the bar react to
/// a device connecting or going away without a debugger on a shell process.
fn log(line: &str) {
    let Ok(path) = std::env::var("RUSTSHELL_BT_LOG") else { return };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Once a second, from the bar's timer: re-ask the stack which devices are connected, on a thread of its own, and start a level
/// read the moment that set moves. This is what makes a headset's cell appear or vanish within a couple of seconds of it
/// connecting or going away, without polling the levels themselves that often.
///
/// The asking is a handful of calls and takes a few milliseconds, but it is still not done on the window's thread: a stack
/// that stalls must never freeze the bar, it may only delay the next answer, and the last one stays on screen meanwhile.
pub fn watch() {
    let now = tick_ms();
    if LIVE_BUSY.load(Relaxed) || now - LIVE_STAMP.load(Relaxed) < LIVE_MS {
        return;
    }
    LIVE_STAMP.store(now, Relaxed);
    LIVE_BUSY.store(true, Relaxed);
    let _ = std::thread::Builder::new().name("bt-live".into()).spawn(|| {
        let asked = connected();
        LIVE_BUSY.store(false, Relaxed);
        let Some(set) = asked else { return };
        if live_store(set) {
            log("connected set moved");
            changed();
            tick(0);
        }
    });
}

/// The system said a device node came or went: the bar reads at once instead of waiting out its fifteen seconds, and keeps
/// reading every second for the next ten, because a headset publishes its level a moment after it connects. Called from the
/// bar's `WM_DEVICECHANGE`.
pub fn changed() {
    CHANGE.store(tick_ms(), Relaxed);
    log("device change");
}

/// One `WM_DEVICECHANGE` as the bar got it, with its event code: logged when `RUSTSHELL_BT_LOG` is set, so the trace shows
/// which of the events the system sends and which only a registered window would get.
pub fn device_event(wp: u32) {
    log(&format!("device event {wp:#x}"));
    changed();
}

/// Re-reads on a worker thread when the last read is older than `every_ms`; returns at once. The bar's second timer calls it.
pub fn tick(every_ms: i64) {
    let now = tick_ms();
    // a device just came or went: read every second for a while, and never more often than a third of a second, since the
    // notification arrives in bursts while the stack re-enumerates
    let every_ms = if now - CHANGE.load(Relaxed) < WATCH_MS { every_ms.clamp(300, 1_000) } else { every_ms };
    if BUSY.load(Relaxed) || now - STAMP.load(Relaxed) < every_ms {
        return;
    }
    STAMP.store(now, Relaxed);
    BUSY.store(true, Relaxed);
    log(&format!("read every={every_ms}"));
    let _ = std::thread::Builder::new().name("bt-battery".into()).spawn(|| {
        let v = read();
        LOW.store(v.first().map(|d| d.pct).unwrap_or(-1), Relaxed);
        // a cell per device, but a bar cannot give away its whole width: the four lowest levels, which are the ones that need
        // watching (Windows shows every device; the tooltip and the settings page are where the rest stays visible)
        COUNT.store(v.len().min(4) as i32, Relaxed);
        *LIST.lock().unwrap() = v;
        BUSY.store(false, Relaxed);
        // the worker has no window: ask the bar to repaint (InvalidateRect is fine from another thread)
        unsafe {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(crate::BAR.load(Relaxed) as _, std::ptr::null(), 0);
        }
    });
}

/// Every Bluetooth device the store knows, with what it says about itself: for `--bt-battery --all`, which is how to tell "no
/// device reports a level" from "the query itself returns nothing".
pub fn dump() -> Vec<(String, Option<bool>, Option<i32>, bool)> {
    let mut out: Vec<(String, Option<bool>, Option<i32>, bool)> = Vec::new();
    let found = match query_filter(BT_AEP) {
        Ok(v) => v,
        Err(e) => {
            println!("query failed: {e:?}");
            return out;
        }
    };
    println!("query returned {} devices", found.len());
    for info in found {
        let on = prop(&info, P_CON).and_then(|v| v.cast::<windows::Foundation::IReference<bool>>().ok()).and_then(|r| r.Value().ok());
        let pct = prop(&info, P_PCT).and_then(|v| num(&v));
        let chg = prop(&info, P_CHG).and_then(|v| num(&v)).is_some_and(|c| c != 0);
        out.push((info.Name().map(|n| n.to_string()).unwrap_or_default(), on, pct, chg));
    }
    out
}

/// Every property key and value of the first endpoints a filter returns, for `--bt-props <filter>`: the way to find which key
/// a machine actually fills in for a battery.
pub fn dump_props(filter: &str, limit: usize) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    // a "container:" prefix asks the container view instead of the endpoint view, to see where a machine keeps the level
    let (kind, filter) = match filter.strip_prefix("container:") {
        Some(f) => (windows::Devices::Enumeration::DeviceInformationKind::AssociationEndpointContainer, f),
        None => (windows::Devices::Enumeration::DeviceInformationKind::AssociationEndpoint, filter),
    };
    let found = match query_raw(filter, kind, PROBE) {
        Ok(v) => v,
        Err(e) => {
            println!("query failed: {e:?}");
            return out;
        }
    };
    println!("props: {} devices", found.len());
    for info in found.into_iter().take(limit) {
        let mut rows = Vec::new();
        if let Ok(props) = info.Properties() {
            if let Ok(it) = props.First() {
                while it.HasCurrent().unwrap_or(false) {
                    if let Ok(kv) = it.Current() {
                        let k = kv.Key().map(|k| k.to_string()).unwrap_or_default();
                        let v = kv.Value().map(|v| describe(&v)).unwrap_or_default();
                        rows.push((k, v));
                    }
                    if it.MoveNext().is_err() {
                        break;
                    }
                }
            }
        }
        out.push((info.Name().map(|n| n.to_string()).unwrap_or_default(), rows));
    }
    out
}

/// A property value as text: the boxes the store uses for numbers, flags and strings.
fn describe(v: &IInspectable) -> String {
    if let Ok(r) = v.cast::<windows::Foundation::IReference<u32>>() {
        if let Ok(n) = r.Value() {
            return format!("u32 {n}");
        }
    }
    if let Ok(r) = v.cast::<windows::Foundation::IReference<i32>>() {
        if let Ok(n) = r.Value() {
            return format!("i32 {n}");
        }
    }
    if let Ok(r) = v.cast::<windows::Foundation::IReference<bool>>() {
        if let Ok(b) = r.Value() {
            return format!("bool {b}");
        }
    }
    if let Ok(r) = v.cast::<windows::Foundation::IReference<HSTRING>>() {
        if let Ok(s) = r.Value() {
            return format!("str {}", s.to_string());
        }
    }
    "<other>".into()
}

/// The store's answer for an AQS filter and a view, unfiltered.
fn query_raw(
    filter: &str,
    kind: windows::Devices::Enumeration::DeviceInformationKind,
    keys: &[&str],
) -> windows::core::Result<Vec<DeviceInformation>> {
    unsafe {
        // WinRT on a plain worker thread has no apartment of its own; the Bluetooth stack also wants one to answer at all
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    // only these are fetched: the default property set carries no battery, and every extra one costs a round trip
    let keys: Vec<HSTRING> = keys.iter().map(|k| HSTRING::from(*k)).collect();
    let keys: windows_collections::IIterable<HSTRING> = keys.into();
    // AssociationEndpoint, not the default DeviceInterface: the Aep.* properties only exist on the endpoints, which is what
    // Settings lists (the plain query answers 0 devices for a Bluetooth filter)
    let op = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&HSTRING::from(filter), &keys, kind)?;
    Ok(op.join()?.into_iter().collect())
}

fn query_filter(filter: &str) -> windows::core::Result<Vec<DeviceInformation>> {
    query_raw(filter, windows::Devices::Enumeration::DeviceInformationKind::AssociationEndpoint, &[P_PCT, P_CHG, P_CON])
}

/// No filter at all, for `--bt-aqs none`: tells "the store has nothing" from "the query is wrong".
pub fn query_none() -> windows::core::Result<usize> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let v: Vec<DeviceInformation> = DeviceInformation::FindAllAsync()?.join()?.into_iter().collect();
    println!("first: {:?}", v.first().map(|d| d.Name().map(|n| n.to_string())).and_then(|r| r.ok()));
    Ok(v.len())
}

/// What a filter returns, for `--bt-aqs <filter>`: how the right one is found, and what a machine without a Bluetooth radio
/// answers.
pub fn try_filter(filter: &str) -> windows::core::Result<Vec<(String, Option<bool>, Option<i32>, bool, Option<String>)>> {
    let found = query_filter(filter)?;
    Ok(found
        .into_iter()
        .map(|info| {
            let on = prop(&info, P_CON).and_then(|v| v.cast::<windows::Foundation::IReference<bool>>().ok()).and_then(|r| r.Value().ok());
            let pct = prop(&info, P_PCT).and_then(|v| num(&v));
            let chg = prop(&info, P_CHG).and_then(|v| num(&v)).is_some_and(|c| c != 0);
            let id = info.Id().map(|i| i.to_string()).ok();
            (info.Name().map(|n| n.to_string()).unwrap_or_default(), on, pct, chg, id)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn dev(name: &str, pct: i32) -> Dev {
        Dev { name: name.into(), pct, charging: false, kind: Kind::Keyboard }
    }

    fn addrs(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_device_that_left_loses_its_cell_in_the_same_read() {
        // two devices on the bar, one of them switched off: its address no longer has a node in the tree, so only the other stays
        let mut seen: Vec<Seen> = vec![("KB".into(), "AAA".into(), 51, Kind::Keyboard, 1_000), ("Buds".into(), "BBB".into(), 70, Kind::Audio, 1_000)];
        let mut addr_of = HashMap::new();
        addr_of.insert("KB".to_string(), "AAA".to_string());
        let v = fold(&mut seen, &[dev("KB", 51)], &addr_of, &addrs(&["AAA"]), 1_000);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "KB");
    }

    #[test]
    fn a_device_missed_by_one_pass_keeps_its_level() {
        // the node that carries the number dropped out of this pass while the device still has nodes in the tree: the cell stays
        let mut seen: Vec<Seen> = vec![("Buds".into(), "BBB".into(), 70, Kind::Audio, 1_000)];
        let v = fold(&mut seen, &[], &HashMap::new(), &addrs(&["BBB"]), 2_000);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].pct, 70);
        assert_eq!(v[0].kind, Kind::Audio);
    }

    #[test]
    fn a_level_nobody_refreshed_does_not_last_forever() {
        let mut seen: Vec<Seen> = vec![("Buds".into(), "BBB".into(), 70, Kind::Audio, 0)];
        assert!(fold(&mut seen, &[], &HashMap::new(), &addrs(&["BBB"]), KEEP_MS + 1).is_empty());
    }

    #[test]
    fn a_new_device_takes_its_place_by_level() {
        let mut seen: Vec<Seen> = vec![("KB".into(), "AAA".into(), 51, Kind::Keyboard, 1_000)];
        let mut addr_of = HashMap::new();
        addr_of.insert("Buds".to_string(), "BBB".to_string());
        let v = fold(&mut seen, &[dev("Buds", 70)], &addr_of, &addrs(&["AAA", "BBB"]), 1_000);
        assert_eq!(v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["KB", "Buds"]);
    }
}
