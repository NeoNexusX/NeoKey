//! Windows native Bluetooth keyboard discovery (CfgMgr32 PnP + hidapi),
//! live BLE/BT battery telemetry, and real-time key remapping / repeat tuning
//! (`WH_KEYBOARD_LL` + `SendInput` + `SystemParametersInfoW`), with zero extra crates.
#[cfg(any(target_os = "windows", test))]
use crate::bluetooth::{
    canonical_device, is_atk_v75x_name, is_filco_minila_meta, is_logi_k380,
    is_ms_designer_compact, BluetoothDevice, KeyMapState, DEFAULT_BT_CONFIG,
};
#[cfg(any(target_os = "windows", test))]
use crate::keyboard::BluetoothConfig;
#[cfg(any(target_os = "windows", test))]
use std::collections::HashMap;

#[cfg(target_os = "windows")]
use crate::keyboard::DeviceChoice;
#[cfg(target_os = "windows")]
use hidapi::{BusType, HidApi};
#[cfg(target_os = "windows")]
use std::{
    ffi::OsStr,
    fs,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(any(target_os = "windows", test))]
pub const VK_BACK: u16 = 0x08;
#[cfg(any(target_os = "windows", test))]
pub const VK_CAPITAL: u16 = 0x14;
#[cfg(any(target_os = "windows", test))]
pub const VK_ESCAPE: u16 = 0x1B;
#[cfg(any(target_os = "windows", test))]
pub const VK_LEFT: u16 = 0x25;
#[cfg(any(target_os = "windows", test))]
pub const VK_UP: u16 = 0x26;
#[cfg(any(target_os = "windows", test))]
pub const VK_RIGHT: u16 = 0x27;
#[cfg(any(target_os = "windows", test))]
pub const VK_DOWN: u16 = 0x28;
#[cfg(any(target_os = "windows", test))]
pub const VK_A: u16 = 0x41;
#[cfg(any(target_os = "windows", test))]
pub const VK_D: u16 = 0x44;
#[cfg(any(target_os = "windows", test))]
pub const VK_S: u16 = 0x53;
#[cfg(any(target_os = "windows", test))]
pub const VK_W: u16 = 0x57;
#[cfg(any(target_os = "windows", test))]
pub const VK_LWIN: u16 = 0x5B;
#[cfg(any(target_os = "windows", test))]
pub const VK_RWIN: u16 = 0x5C;
#[cfg(any(target_os = "windows", test))]
pub const VK_LCONTROL: u16 = 0xA2;
#[cfg(any(target_os = "windows", test))]
pub const VK_RCONTROL: u16 = 0xA3;
#[cfg(any(target_os = "windows", test))]
pub const VK_LMENU: u16 = 0xA4;
#[cfg(any(target_os = "windows", test))]
pub const VK_RMENU: u16 = 0xA5;
#[cfg(any(target_os = "windows", test))]
pub const VK_OEM_3: u16 = 0xC0; // `~
#[cfg(any(target_os = "windows", test))]
pub const VK_OEM_5: u16 = 0xDC; // \|

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemapAction {
    PassThrough,
    Suppress,
    MapTo(u16),
}

/// Translates a physical Windows virtual-key code according to `KeyMapState`.
/// Single-pass lookup matching macOS `hidutil` UserKeyMapping semantics.
#[cfg(any(target_os = "windows", test))]
pub fn translate_vk(state: KeyMapState, vk: u32) -> RemapAction {
    let Ok(vk16) = u16::try_from(vk) else {
        return RemapAction::PassThrough;
    };
    match vk16 {
        VK_LMENU if state.mac => RemapAction::MapTo(VK_LWIN),
        VK_RMENU if state.mac => RemapAction::MapTo(VK_RWIN),
        VK_LWIN if state.win_lock => RemapAction::Suppress,
        VK_LWIN if state.mac => RemapAction::MapTo(VK_LMENU),
        VK_RWIN if state.win_lock => RemapAction::Suppress,
        VK_RWIN if state.mac => RemapAction::MapTo(VK_RMENU),
        VK_CAPITAL => match state.caps_mode {
            1 => RemapAction::MapTo(VK_LCONTROL),
            2 => RemapAction::MapTo(VK_ESCAPE),
            3 => RemapAction::Suppress,
            _ => RemapAction::PassThrough,
        },
        VK_ESCAPE if state.esc_tilde => RemapAction::MapTo(VK_OEM_3),
        VK_OEM_3 if state.esc_tilde => RemapAction::MapTo(VK_ESCAPE),
        VK_BACK if state.bs_backslash => RemapAction::MapTo(VK_OEM_5),
        VK_OEM_5 if state.bs_backslash => RemapAction::MapTo(VK_BACK),
        VK_W if state.swapped => RemapAction::MapTo(VK_UP),
        VK_UP if state.swapped => RemapAction::MapTo(VK_W),
        VK_A if state.swapped => RemapAction::MapTo(VK_LEFT),
        VK_LEFT if state.swapped => RemapAction::MapTo(VK_A),
        VK_S if state.swapped => RemapAction::MapTo(VK_DOWN),
        VK_DOWN if state.swapped => RemapAction::MapTo(VK_S),
        VK_D if state.swapped => RemapAction::MapTo(VK_RIGHT),
        VK_RIGHT if state.swapped => RemapAction::MapTo(VK_D),
        _ => RemapAction::PassThrough,
    }
}

#[cfg(any(target_os = "windows", test))]
pub fn is_extended_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_LWIN
            | VK_RWIN
            | VK_RMENU
            | VK_RCONTROL
            | VK_LEFT
            | VK_UP
            | VK_RIGHT
            | VK_DOWN
    )
}

#[cfg(any(target_os = "windows", test))]
pub fn needs_key_hook(cfg: BluetoothConfig) -> bool {
    cfg.mac
        || cfg.win_lock
        || cfg.swapped
        || cfg.caps_mode != 0
        || cfg.esc_tilde
        || cfg.bs_backslash
        || (cfg.caps_mode == 0 && cfg.caps_delay_ms > 0)
}

#[cfg(any(target_os = "windows", test))]
pub fn needs_custom_repeat(cfg: BluetoothConfig) -> bool {
    cfg.key_repeat_ms != DEFAULT_BT_CONFIG.key_repeat_ms
        || cfg.initial_repeat_ms != DEFAULT_BT_CONFIG.initial_repeat_ms
}

#[cfg(any(target_os = "windows", test))]
pub fn pack_hook_config(cfg: BluetoothConfig) -> u64 {
    let mut bits = 0u64;
    if cfg.mac {
        bits |= 1 << 0;
    }
    if cfg.win_lock {
        bits |= 1 << 1;
    }
    if cfg.swapped {
        bits |= 1 << 2;
    }
    if cfg.esc_tilde {
        bits |= 1 << 3;
    }
    if cfg.bs_backslash {
        bits |= 1 << 4;
    }
    bits |= u64::from(cfg.caps_mode & 0x0F) << 8;
    bits |= u64::from(cfg.caps_delay_ms) << 16;
    bits
}

#[cfg(any(target_os = "windows", test))]
pub fn unpack_hook_config(bits: u64) -> (KeyMapState, u16) {
    let state = KeyMapState {
        mac: (bits & (1 << 0)) != 0,
        win_lock: (bits & (1 << 1)) != 0,
        swapped: (bits & (1 << 2)) != 0,
        esc_tilde: (bits & (1 << 3)) != 0,
        bs_backslash: (bits & (1 << 4)) != 0,
        caps_mode: ((bits >> 8) & 0x0F) as u8,
    };
    let caps_delay_ms = ((bits >> 16) & 0xFFFF) as u16;
    (state, caps_delay_ms)
}

/// Formats a 12-hex-digit Bluetooth MAC address into canonical `AA:BB:CC:DD:EE:FF`.
#[cfg(any(target_os = "windows", test))]
pub fn format_bt_mac(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len() != 12 || hex.bytes().all(|b| b == b'0') {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}:{}",
        &hex[0..2],
        &hex[2..4],
        &hex[4..6],
        &hex[6..8],
        &hex[8..10],
        &hex[10..12]
    ))
}

/// Extracts Bluetooth MAC from Windows instance IDs like `BTHENUM\DEV_2073100105CB\...`
/// or `BTHLE\DEV_D102775A34A5\...` or `_2073100105CB\...`.
#[cfg(any(target_os = "windows", test))]
pub fn extract_mac_from_instance_id(id: &str) -> Option<String> {
    let upper = id.to_ascii_uppercase();
    for needle in ["DEV_", "_"] {
        let mut search = upper.as_str();
        while let Some(pos) = search.find(needle) {
            let tail = &search[pos + needle.len()..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            if digits.len() == 12 {
                if let Some(mac) = format_bt_mac(&digits) {
                    return Some(mac);
                }
            }
            search = tail;
        }
    }
    None
}

/// Parses VID and PID from Windows PnP hardware IDs or HID paths:
/// supports `VID&00020A5C_PID&8502` (Classic BT), `VID&02245A_PID&8276` (BLE),
/// and `VID_04D9&PID_1818` (USB/HID). Takes the last 4 hex digits for Bluetooth's
/// vendor-source-prefixed VID fields.
#[cfg(any(target_os = "windows", test))]
pub fn parse_pnp_vid_pid(text: &str) -> (Option<u16>, Option<u16>) {
    let upper = text.to_ascii_uppercase();
    let parse_tag = |tags: &[&str]| -> Option<u16> {
        for tag in tags {
            if let Some(pos) = upper.find(tag) {
                let digits: String = upper[pos + tag.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                if digits.len() >= 4 {
                    let tail = &digits[digits.len() - 4..];
                    if let Ok(v) = u16::from_str_radix(tail, 16) {
                        if v != 0 {
                            return Some(v);
                        }
                    }
                }
            }
        }
        None
    };
    let vid = parse_tag(&["VID&", "VID_"]);
    let pid = parse_tag(&["PID&", "PID_"]);
    (vid, pid)
}

/// Parses BCD revision from Windows PnP instance/hardware IDs like `REV&0138` or `REV_0138`.
#[cfg(any(target_os = "windows", test))]
pub fn parse_pnp_rev(text: &str) -> Option<u16> {
    let upper = text.to_ascii_uppercase();
    for tag in ["REV&", "REV_"] {
        if let Some(pos) = upper.find(tag) {
            let digits: String = upper[pos + tag.len()..]
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if digits.len() >= 4 {
                if let Ok(v) = u16::from_str_radix(&digits[..4], 16) {
                    if v != 0 {
                        return Some(v);
                    }
                }
            }
        }
    }
    None
}

/// Converts a Windows HID interface path (`\\?\hid#...#...#{guid}`) into its PnP Device Instance ID.
#[cfg(any(target_os = "windows", test))]
pub fn hid_path_to_instance_id(path: &str) -> Option<String> {
    let trimmed = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix(r"\\.\"))
        .unwrap_or(path);
    let mut parts = trimmed.split('#');
    let bus = parts.next()?;
    let dev = parts.next()?;
    let inst = parts.next()?;
    if bus.is_empty() || dev.is_empty() || inst.is_empty() {
        return None;
    }
    Some(format!("{bus}\\{dev}\\{inst}"))
}

#[cfg(any(target_os = "windows", test))]
pub fn is_bt_hid_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("bthle")
        || lower.contains("bthenum")
        || lower.contains("00001812-0000-1000-8000-00805f9b34fb")
        || lower.contains("00001124-0000-1000-8000-00805f9b34fb")
}

/// Bluetooth Class of Device (CoD): Major Device Class = Peripheral (0x05), Minor bit 0x40 = Keyboard.
#[cfg(any(target_os = "windows", test))]
pub fn is_bt_keyboard_cod(cod: u32) -> bool {
    let major = (cod >> 8) & 0x1F;
    let minor_keyboard = (cod & 0x40) != 0;
    major == 0x05 && minor_keyboard
}

/// True when CoD explicitly classifies the device as a Peripheral pointing device (mouse) without keyboard bits.
#[cfg(any(target_os = "windows", test))]
pub fn is_bt_mouse_only_cod(cod: u32) -> bool {
    let major = (cod >> 8) & 0x1F;
    let minor_keyboard = (cod & 0x40) != 0;
    let minor_pointing = (cod & 0x80) != 0;
    major == 0x05 && minor_pointing && !minor_keyboard
}

#[cfg(any(target_os = "windows", test))]
pub fn is_generic_windows_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    [
        "hid keyboard",
        "hid-compliant",
        "bluetooth hid",
        "bluetooth low energy gatt",
        "bluetooth peripheral",
        "bluetooth device",
        "microsoft bluetooth",
        "generic access",
        "generic attribute",
        "device information service",
        "battery service",
        "human interface device",
        "scan parameters",
        "hid 键盘",
        "符合 hid",
        "蓝牙低功耗",
        "蓝牙 hid",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(any(target_os = "windows", test))]
pub fn format_bcd_version(bcd: u16) -> Option<String> {
    if bcd == 0 {
        return None;
    }
    let major = (bcd >> 8) & 0xFF;
    let minor_hi = (bcd >> 4) & 0x0F;
    let minor_lo = bcd & 0x0F;
    if major <= 99 && minor_hi <= 9 && minor_lo <= 9 {
        let major_dec = ((major >> 4) * 10) + (major & 0x0F);
        Some(format!("{major_dec}.{minor_hi}{minor_lo}"))
    } else {
        Some(format!("{:X}.{:02X}", bcd >> 8, bcd & 0xFF))
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Default)]
pub struct WinPnpNode {
    pub instance_id: String,
    pub container_id: Option<String>,
    pub friendly_name: Option<String>,
    pub device_desc: Option<String>,
    pub manufacturer: Option<String>,
    pub device_class: Option<String>,
    pub hardware_ids: Vec<String>,
    pub firmware_version: Option<String>,
    pub bt_address: Option<String>,
    pub bt_vid: Option<u16>,
    pub bt_pid: Option<u16>,
    pub bt_product_version: Option<u16>,
    pub bt_cod: Option<u32>,
    pub is_connected: Option<bool>,
    pub battery_level: Option<u8>,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone)]
pub struct WinHidKeyboard {
    pub container_id: Option<String>,
    pub vid: u16,
    pub pid: u16,
    pub release_number: u16,
    pub product: String,
    pub manufacturer: String,
    pub is_ble: bool,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Default)]
struct ContainerAcc {
    name: Option<String>,
    fallback_name: Option<String>,
    manufacturer: Option<String>,
    vid: u16,
    pid: u16,
    address: Option<String>,
    firmware: Option<String>,
    product_version: u16,
    is_ble: bool,
    is_classic: bool,
    is_connected: Option<bool>,
    has_keyboard_class: bool,
    has_keyboard_cod: bool,
    has_mouse_only_cod: bool,
    has_live_hid_kb: bool,
    battery_level: Option<u8>,
}

#[cfg(any(target_os = "windows", test))]
pub fn assemble_windows_bt_devices(
    nodes: &[WinPnpNode],
    hid_keyboards: &[WinHidKeyboard],
) -> Vec<BluetoothDevice> {
    let mut containers: HashMap<String, ContainerAcc> = HashMap::new();

    for node in nodes {
        let upper_id = node.instance_id.to_ascii_uppercase();
        let node_mac = node
            .bt_address
            .as_deref()
            .and_then(format_bt_mac)
            .or_else(|| extract_mac_from_instance_id(&upper_id));

        let key = if let Some(ref cid) = node.container_id {
            cid.clone()
        } else if let Some(ref mac) = node_mac {
            format!("mac:{mac}")
        } else {
            continue;
        };

        let acc = containers.entry(key).or_default();

        if upper_id.starts_with("BTHLE\\")
            || upper_id.starts_with("BTHLEDEVICE\\")
            || upper_id.contains("00001812-0000-1000-8000-00805F9B34FB")
        {
            acc.is_ble = true;
        }
        if upper_id.starts_with("BTHENUM\\")
            || upper_id.contains("00001124-0000-1000-8000-00805F9B34FB")
        {
            acc.is_classic = true;
        }

        if let Some(mac) = node_mac {
            acc.address.get_or_insert(mac);
        }

        if let Some(vid) = node.bt_vid.filter(|&v| v != 0) {
            acc.vid = vid;
        }
        if let Some(pid) = node.bt_pid.filter(|&p| p != 0) {
            acc.pid = pid;
        }
        if acc.vid == 0 || acc.pid == 0 {
            let (id_vid, id_pid) = parse_pnp_vid_pid(&upper_id);
            if acc.vid == 0 {
                if let Some(v) = id_vid {
                    acc.vid = v;
                }
            }
            if acc.pid == 0 {
                if let Some(p) = id_pid {
                    acc.pid = p;
                }
            }
            for hwid in &node.hardware_ids {
                if acc.vid != 0 && acc.pid != 0 {
                    break;
                }
                let (hv, hp) = parse_pnp_vid_pid(hwid);
                if acc.vid == 0 {
                    if let Some(v) = hv {
                        acc.vid = v;
                    }
                }
                if acc.pid == 0 {
                    if let Some(p) = hp {
                        acc.pid = p;
                    }
                }
            }
        }

        if let Some(ver) = node.bt_product_version.filter(|&v| v != 0) {
            if acc.product_version == 0 {
                acc.product_version = ver;
            }
        }
        if acc.product_version == 0 {
            if let Some(rev) = parse_pnp_rev(&upper_id)
                .or_else(|| node.hardware_ids.iter().find_map(|h| parse_pnp_rev(h)))
            {
                acc.product_version = rev;
            }
        }
        if let Some(ref fw) = node.firmware_version {
            let trimmed = fw.trim();
            if !trimmed.is_empty() && acc.firmware.is_none() {
                acc.firmware = Some(trimmed.to_owned());
            }
        }

        for candidate in [node.friendly_name.as_deref(), node.device_desc.as_deref()]
            .into_iter()
            .flatten()
        {
            let trimmed = candidate.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !is_generic_windows_name(trimmed) {
                // Prefer names from BTHLE\ / BTHENUM\ parent nodes over GATT sub-services.
                let is_root_bt =
                    upper_id.starts_with("BTHLE\\") || upper_id.starts_with("BTHENUM\\DEV_");
                if acc.name.is_none() || is_root_bt {
                    acc.name = Some(trimmed.to_owned());
                }
            } else if acc.fallback_name.is_none() {
                acc.fallback_name = Some(trimmed.to_owned());
            }
        }

        if let Some(ref mfr) = node.manufacturer {
            let trimmed = mfr.trim();
            if !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("microsoft")
                && !trimmed.eq_ignore_ascii_case("(standard keyboards)")
                && acc.manufacturer.is_none()
            {
                acc.manufacturer = Some(trimmed.to_owned());
            }
        }

        if node
            .device_class
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("keyboard"))
        {
            acc.has_keyboard_class = true;
        }
        if node.bt_cod.is_some_and(is_bt_keyboard_cod) {
            acc.has_keyboard_cod = true;
        }
        if node.bt_cod.is_some_and(is_bt_mouse_only_cod) {
            acc.has_mouse_only_cod = true;
        }
        if let Some(conn) = node.is_connected {
            acc.is_connected = Some(acc.is_connected.unwrap_or(false) || conn);
        }
        if let Some(lvl) = node.battery_level.filter(|&l| l <= 100) {
            acc.battery_level = Some(lvl);
        }
    }

    // Correlate live HID Bluetooth keyboards into existing PnP containers, or add standalone entries.
    let mut unmatched_hids = Vec::new();
    for hid in hid_keyboards {
        let matched_key = hid
            .container_id
            .as_ref()
            .filter(|cid| containers.contains_key(*cid))
            .cloned()
            .or_else(|| {
                if hid.vid != 0 && hid.pid != 0 {
                    containers
                        .iter()
                        .find(|(_, acc)| acc.vid == hid.vid && acc.pid == hid.pid)
                        .map(|(k, _)| k.clone())
                } else {
                    None
                }
            });

        if let Some(key) = matched_key {
            if let Some(acc) = containers.get_mut(&key) {
                acc.has_live_hid_kb = true;
                if hid.is_ble {
                    acc.is_ble = true;
                } else {
                    acc.is_classic = true;
                }
                if acc.vid == 0 && hid.vid != 0 {
                    acc.vid = hid.vid;
                }
                if acc.pid == 0 && hid.pid != 0 {
                    acc.pid = hid.pid;
                }
                if acc.product_version == 0 && hid.release_number != 0 {
                    acc.product_version = hid.release_number;
                }
                if acc.name.is_none() && !is_generic_windows_name(&hid.product) {
                    acc.name = Some(hid.product.trim().to_owned());
                }
                if acc.manufacturer.is_none() && !hid.manufacturer.trim().is_empty() {
                    acc.manufacturer = Some(hid.manufacturer.trim().to_owned());
                }
            }
        } else {
            unmatched_hids.push(hid);
        }
    }

    let mut devices = Vec::new();

    for acc in containers.into_values() {
        let raw_name = acc
            .name
            .as_deref()
            .or(acc.fallback_name.as_deref())
            .unwrap_or("");
        let mfr = acc.manufacturer.as_deref().unwrap_or("");
        let known_kb = is_atk_v75x_name(raw_name)
            || (acc.vid == 0x245a && acc.pid == 0x8276)
            || is_filco_minila_meta(acc.vid, acc.pid, raw_name, mfr)
            || is_logi_k380(acc.vid, acc.pid, raw_name)
            || is_ms_designer_compact(acc.vid, acc.pid, raw_name);

        let is_keyboard = known_kb
            || (!acc.has_mouse_only_cod
                && (acc.has_live_hid_kb || acc.has_keyboard_class || acc.has_keyboard_cod));

        // Respect explicit Windows PnP IsConnected (BLE keeps persistent HID nodes even while asleep/off).
        let is_connected = match acc.is_connected {
            Some(true) => true,
            Some(false) => false,
            None => acc.has_live_hid_kb,
        };

        if !is_keyboard || !is_connected {
            continue;
        }

        let (id, name, profile) = canonical_device(acc.vid, acc.pid, raw_name);
        if devices.iter().any(|d: &BluetoothDevice| d.id == id) {
            continue;
        }

        let is_ble = acc.is_ble || (!acc.is_classic && id == "atk-v75x");
        let transport_detail = if is_ble { "BLE" } else { "BT ACL" }.to_owned();
        let firmware = acc
            .firmware
            .or_else(|| format_bcd_version(acc.product_version))
            .unwrap_or_else(|| if is_ble { "BLE" } else { "BT" }.to_owned());
        let nkro = match id.as_str() {
            "atk-v75x" => Some(true),
            "filco-minila-r" | "logi-k380" | "ms-designer-compact" => Some(false),
            _ => None,
        };
        let product = if !raw_name.trim().is_empty() {
            raw_name.trim().to_owned()
        } else {
            name.clone()
        };

        devices.push(BluetoothDevice {
            id,
            name,
            profile,
            product,
            vid: acc.vid,
            pid: acc.pid,
            address: acc.address,
            firmware,
            transport: "蓝牙".into(),
            wireless: true,
            transport_detail,
            nkro,
            rate: Some(125),
            level: acc.battery_level,
            charging: false,
            fn_lock: None,
            host_channel: None,
            host_count: None,
        });
    }

    for hid in unmatched_hids {
        let raw_name = if !is_generic_windows_name(&hid.product) {
            hid.product.trim()
        } else {
            ""
        };
        let (id, name, profile) = canonical_device(hid.vid, hid.pid, raw_name);
        if devices.iter().any(|d: &BluetoothDevice| d.id == id) {
            continue;
        }
        let transport_detail = if hid.is_ble { "BLE" } else { "BT ACL" }.to_owned();
        let firmware = format_bcd_version(hid.release_number)
            .unwrap_or_else(|| if hid.is_ble { "BLE" } else { "BT" }.to_owned());
        let nkro = match id.as_str() {
            "atk-v75x" => Some(true),
            "filco-minila-r" | "logi-k380" | "ms-designer-compact" => Some(false),
            _ => None,
        };
        let product = if !raw_name.is_empty() {
            raw_name.to_owned()
        } else {
            name.clone()
        };
        devices.push(BluetoothDevice {
            id,
            name,
            profile,
            product,
            vid: hid.vid,
            pid: hid.pid,
            address: None,
            firmware,
            transport: "蓝牙".into(),
            wireless: true,
            transport_detail,
            nkro,
            rate: Some(125),
            level: None,
            charging: false,
            fn_lock: None,
            host_channel: None,
            host_count: None,
        });
    }

    // Deterministic ordering: known profiles first, then alphabetical.
    devices.sort_by(|a, b| {
        let rank = |id: &str| match id {
            "atk-v75x" => 0,
            "filco-minila-r" => 1,
            "logi-k380" => 2,
            "ms-designer-compact" => 3,
            _ => 4,
        };
        rank(&a.id).cmp(&rank(&b.id)).then_with(|| a.name.cmp(&b.name))
    });
    devices
}

// ============================================================================
// Windows-only native FFI implementation (CfgMgr32 + User32 WH_KEYBOARD_LL)
// ============================================================================

#[cfg(target_os = "windows")]
mod native {
    use super::*;

    type ConfigRet = u32;
    type DevInst = u32;
    type Bool = i32;
    type HHook = *mut core::ffi::c_void;
    type HWnd = *mut core::ffi::c_void;
    type HInstance = *mut core::ffi::c_void;

    const CR_SUCCESS: ConfigRet = 0x0000_0000;
    const CR_BUFFER_SMALL: ConfigRet = 0x0000_001A;
    const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
    const CM_LOCATE_DEVNODE_NORMAL: u32 = 0x0000_0000;

    const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
    const DEVPROP_TYPE_UINT16: u32 = 0x0000_0005;
    const DEVPROP_TYPE_UINT32: u32 = 0x0000_0007;
    const DEVPROP_TYPE_GUID: u32 = 0x0000_000D;
    const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
    const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;
    const DEVPROP_TYPE_STRING_LIST: u32 = 0x0000_2012;

    const WH_KEYBOARD_LL: i32 = 13;
    const LLKHF_INJECTED: u32 = 0x0000_0010;
    const WM_QUIT: u32 = 0x0012;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_KEYUP: usize = 0x0101;
    const WM_SYSKEYDOWN: usize = 0x0104;
    const WM_SYSKEYUP: usize = 0x0105;
    const PM_NOREMOVE: u32 = 0x0000;

    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const MAPVK_VK_TO_VSC: u32 = 0;

    const SPI_GETFILTERKEYS: u32 = 0x0032;
    const SPI_SETFILTERKEYS: u32 = 0x0033;
    const SPIF_SENDCHANGE: u32 = 0x0002;
    const FKF_FILTERKEYSON: u32 = 0x0000_0001;
    const FKF_AVAILABLE: u32 = 0x0000_0002;

    const NEOKEY_INJECTED_TAG: usize = 0x4E4B_524D; // "NKRM"
    const REMAP_SUPPRESSED: u16 = 0xFFFF;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    impl Guid {
        fn format_braced(&self) -> String {
            format!(
                "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
                self.data1,
                self.data2,
                self.data3,
                self.data4[0],
                self.data4[1],
                self.data4[2],
                self.data4[3],
                self.data4[4],
                self.data4[5],
                self.data4[6],
                self.data4[7]
            )
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevPropKey {
        fmtid: Guid,
        pid: u32,
    }

    const GUID_DEV_BASE: Guid = Guid {
        data1: 0xa45c_254e,
        data2: 0xdf1c,
        data3: 0x4efd,
        data4: [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
    };
    const GUID_BT_BASE: Guid = Guid {
        data1: 0x2bd6_7d8b,
        data2: 0x8beb,
        data3: 0x48d5,
        data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a],
    };

    const DEVPKEY_DEVICE_DESC: DevPropKey = DevPropKey { fmtid: GUID_DEV_BASE, pid: 2 };
    const DEVPKEY_DEVICE_HARDWARE_IDS: DevPropKey = DevPropKey { fmtid: GUID_DEV_BASE, pid: 3 };
    const DEVPKEY_DEVICE_CLASS: DevPropKey = DevPropKey { fmtid: GUID_DEV_BASE, pid: 9 };
    const DEVPKEY_DEVICE_MANUFACTURER: DevPropKey = DevPropKey { fmtid: GUID_DEV_BASE, pid: 13 };
    const DEVPKEY_DEVICE_FRIENDLY_NAME: DevPropKey = DevPropKey { fmtid: GUID_DEV_BASE, pid: 14 };
    const DEVPKEY_DEVICE_CONTAINER_ID: DevPropKey = DevPropKey {
        fmtid: Guid {
            data1: 0x8c7e_d206,
            data2: 0x3f8a,
            data3: 0x4827,
            data4: [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c],
        },
        pid: 2,
    };
    const DEVPKEY_DEVICE_FIRMWARE_VERSION: DevPropKey = DevPropKey {
        fmtid: Guid {
            data1: 0x540b_947e,
            data2: 0x8b40,
            data3: 0x45bc,
            data4: [0xa8, 0xa2, 0x6a, 0x0b, 0x89, 0x4c, 0xbd, 0xa2],
        },
        pid: 18,
    };
    const DEVPKEY_DEVICE_IS_CONNECTED: DevPropKey = DevPropKey {
        fmtid: Guid {
            data1: 0x83da_6326,
            data2: 0x97a6,
            data3: 0x4088,
            data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
        },
        pid: 15,
    };
    const DEVPKEY_BT_ADDRESS: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 1 };
    const DEVPKEY_BT_COD_ALT: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 4 };
    const DEVPKEY_BT_VID: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 7 };
    const DEVPKEY_BT_PID: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 8 };
    const DEVPKEY_BT_PRODUCT_VERSION: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 9 };
    const DEVPKEY_BT_COD: DevPropKey = DevPropKey { fmtid: GUID_BT_BASE, pid: 10 };
    const DEVPKEY_BT_BATTERY: DevPropKey = DevPropKey {
        fmtid: Guid {
            data1: 0x104e_a319,
            data2: 0x6ee2,
            data3: 0x4701,
            data4: [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5],
        },
        pid: 2,
    };

    #[repr(C)]
    pub struct KbdLlHookStruct {
        pub vk_code: u32,
        pub scan_code: u32,
        pub flags: u32,
        pub time: u32,
        pub dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    union InputUnion {
        mi: MouseInput,
        ki: KeybdInput,
    }

    #[repr(C)]
    pub struct Input {
        r#type: u32,
        u: InputUnion,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct FilterKeys {
        pub cb_size: u32,
        pub dw_flags: u32,
        pub i_wait_msec: u32,
        pub i_delay_msec: u32,
        pub i_repeat_msec: u32,
        pub i_bounce_msec: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Msg {
        hwnd: usize,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    type HookProc = unsafe extern "system" fn(code: i32, w_param: usize, l_param: isize) -> isize;

    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Get_Device_ID_List_SizeW(pul_len: *mut u32, psz_filter: *const u16, ul_flags: u32) -> ConfigRet;
        fn CM_Get_Device_ID_ListW(psz_filter: *const u16, buffer: *mut u16, buffer_len: u32, ul_flags: u32) -> ConfigRet;
        fn CM_Locate_DevNodeW(pdn_dev_inst: *mut DevInst, p_device_id: *const u16, ul_flags: u32) -> ConfigRet;
        fn CM_Get_DevNode_PropertyW(
            dn_dev_inst: DevInst,
            property_key: *const DevPropKey,
            property_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: *mut u32,
            ul_flags: u32,
        ) -> ConfigRet;
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowsHookExW(id_hook: i32, lpfn: Option<HookProc>, hmod: HInstance, dw_thread_id: u32) -> HHook;
        fn UnhookWindowsHookEx(hhk: HHook) -> Bool;
        fn CallNextHookEx(hhk: HHook, n_code: i32, w_param: usize, l_param: isize) -> isize;
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
        fn MapVirtualKeyW(u_code: u32, u_map_type: u32) -> u32;
        fn GetMessageW(lp_msg: *mut Msg, h_wnd: HWnd, w_msg_filter_min: u32, w_msg_filter_max: u32) -> Bool;
        fn PeekMessageW(lp_msg: *mut Msg, h_wnd: HWnd, w_msg_filter_min: u32, w_msg_filter_max: u32, w_remove_msg: u32) -> Bool;
        fn TranslateMessage(lp_msg: *const Msg) -> Bool;
        fn DispatchMessageW(lp_msg: *const Msg) -> isize;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> Bool;
        fn SystemParametersInfoW(ui_action: u32, ui_param: u32, pv_param: *mut core::ffi::c_void, f_win_ini: u32) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn read_devnode_prop_raw(devinst: DevInst, key: &DevPropKey) -> Option<(u32, Vec<u8>)> {
        let mut prop_type = 0u32;
        let mut size = 0u32;
        let ret = unsafe {
            CM_Get_DevNode_PropertyW(devinst, key, &mut prop_type, null_mut(), &mut size, 0)
        };
        if (ret != CR_BUFFER_SMALL && ret != CR_SUCCESS) || size == 0 || size > 65_536 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let ret = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                key,
                &mut prop_type,
                buf.as_mut_ptr(),
                &mut size,
                0,
            )
        };
        if ret != CR_SUCCESS {
            return None;
        }
        buf.truncate(size as usize);
        Some((prop_type, buf))
    }

    fn read_prop_string(devinst: DevInst, key: &DevPropKey) -> Option<String> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        if pt != DEVPROP_TYPE_STRING || bytes.len() < 2 {
            return None;
        }
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        let s = String::from_utf16_lossy(&u16s).trim().to_owned();
        if s.is_empty() { None } else { Some(s) }
    }

    fn read_prop_string_list(devinst: DevInst, key: &DevPropKey) -> Vec<String> {
        let Some((pt, bytes)) = read_devnode_prop_raw(devinst, key) else {
            return Vec::new();
        };
        if pt != DEVPROP_TYPE_STRING_LIST || bytes.len() < 2 {
            return Vec::new();
        }
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        u16s.split(|&w| w == 0)
            .filter(|slice| !slice.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    fn read_prop_guid(devinst: DevInst, key: &DevPropKey) -> Option<String> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        if pt != DEVPROP_TYPE_GUID || bytes.len() < 16 {
            return None;
        }
        let guid = Guid {
            data1: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            data2: u16::from_le_bytes([bytes[4], bytes[5]]),
            data3: u16::from_le_bytes([bytes[6], bytes[7]]),
            data4: [
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14],
                bytes[15],
            ],
        };
        Some(guid.format_braced())
    }

    fn read_prop_bool(devinst: DevInst, key: &DevPropKey) -> Option<bool> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        if pt != DEVPROP_TYPE_BOOLEAN || bytes.is_empty() {
            return None;
        }
        Some(bytes[0] != 0)
    }

    fn read_prop_battery(devinst: DevInst, key: &DevPropKey) -> Option<u8> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        match pt {
            DEVPROP_TYPE_BYTE if !bytes.is_empty() => Some(bytes[0]).filter(|&v| v <= 100),
            DEVPROP_TYPE_UINT32 if bytes.len() >= 4 => {
                let v = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                u8::try_from(v).ok().filter(|&v| v <= 100)
            }
            _ => None,
        }
    }

    fn read_prop_u16(devinst: DevInst, key: &DevPropKey) -> Option<u16> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        if pt != DEVPROP_TYPE_UINT16 || bytes.len() < 2 {
            return None;
        }
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn read_prop_u32(devinst: DevInst, key: &DevPropKey) -> Option<u32> {
        let (pt, bytes) = read_devnode_prop_raw(devinst, key)?;
        if pt != DEVPROP_TYPE_UINT32 || bytes.len() < 4 {
            return None;
        }
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn locate_devnode(instance_id: &str) -> Option<DevInst> {
        let wide = to_wide_null(instance_id);
        let mut devinst: DevInst = 0;
        let ret = unsafe { CM_Locate_DevNodeW(&mut devinst, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
        if ret == CR_SUCCESS { Some(devinst) } else { None }
    }

    fn list_present_bt_pnp_nodes() -> Vec<WinPnpNode> {
        let mut len = 0u32;
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, null(), CM_GETIDLIST_FILTER_PRESENT) }
            != CR_SUCCESS
            || len < 2
        {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if unsafe {
            CM_Get_Device_ID_ListW(null(), buf.as_mut_ptr(), len, CM_GETIDLIST_FILTER_PRESENT)
        } != CR_SUCCESS
        {
            return Vec::new();
        }

        let mut nodes = Vec::new();
        for slice in buf.split(|&w| w == 0) {
            if slice.is_empty() {
                break;
            }
            let instance_id = String::from_utf16_lossy(slice);
            let upper = instance_id.to_ascii_uppercase();
            let relevant = upper.starts_with("BTHENUM\\")
                || upper.starts_with("BTHLE\\")
                || upper.starts_with("BTHLEDEVICE\\")
                || (upper.starts_with("HID\\") && is_bt_hid_path(&upper));
            if !relevant {
                continue;
            }
            let Some(devinst) = locate_devnode(&instance_id) else {
                continue;
            };
            nodes.push(WinPnpNode {
                instance_id,
                container_id: read_prop_guid(devinst, &DEVPKEY_DEVICE_CONTAINER_ID),
                friendly_name: read_prop_string(devinst, &DEVPKEY_DEVICE_FRIENDLY_NAME),
                device_desc: read_prop_string(devinst, &DEVPKEY_DEVICE_DESC),
                manufacturer: read_prop_string(devinst, &DEVPKEY_DEVICE_MANUFACTURER),
                device_class: read_prop_string(devinst, &DEVPKEY_DEVICE_CLASS),
                hardware_ids: read_prop_string_list(devinst, &DEVPKEY_DEVICE_HARDWARE_IDS),
                firmware_version: read_prop_string(devinst, &DEVPKEY_DEVICE_FIRMWARE_VERSION),
                bt_address: read_prop_string(devinst, &DEVPKEY_BT_ADDRESS),
                bt_vid: read_prop_u16(devinst, &DEVPKEY_BT_VID),
                bt_pid: read_prop_u16(devinst, &DEVPKEY_BT_PID),
                bt_product_version: read_prop_u16(devinst, &DEVPKEY_BT_PRODUCT_VERSION),
                bt_cod: read_prop_u32(devinst, &DEVPKEY_BT_COD)
                    .or_else(|| read_prop_u32(devinst, &DEVPKEY_BT_COD_ALT)),
                is_connected: read_prop_bool(devinst, &DEVPKEY_DEVICE_IS_CONNECTED),
                battery_level: read_prop_battery(devinst, &DEVPKEY_BT_BATTERY),
            });
        }
        nodes
    }

    fn enumerate_bt_hid_keyboards(api: Option<&HidApi>) -> Vec<WinHidKeyboard> {
        let owned;
        let api = match api {
            Some(a) => a,
            None => match HidApi::new() {
                Ok(a) => {
                    owned = a;
                    &owned
                }
                Err(_) => return Vec::new(),
            },
        };

        let mut seen = Vec::new();
        for info in api.device_list() {
            let path = info.path().to_string_lossy();
            let is_bt = matches!(info.bus_type(), BusType::Bluetooth) || is_bt_hid_path(&path);
            if !is_bt {
                continue;
            }
            let product = info.product_string().unwrap_or("").trim().to_owned();
            let manufacturer = info.manufacturer_string().unwrap_or("").trim().to_owned();
            let is_kb_usage = info.usage_page() == 0x0001 && info.usage() == 0x0006;
            let known = is_atk_v75x_name(&product)
                || (info.vendor_id() == 0x245a && info.product_id() == 0x8276)
                || is_filco_minila_meta(info.vendor_id(), info.product_id(), &product, &manufacturer)
                || is_logi_k380(info.vendor_id(), info.product_id(), &product)
                || is_ms_designer_compact(info.vendor_id(), info.product_id(), &product);
            if !is_kb_usage && !known {
                continue;
            }
            let container_id = hid_path_to_instance_id(&path)
                .and_then(|inst| locate_devnode(&inst))
                .and_then(|dn| read_prop_guid(dn, &DEVPKEY_DEVICE_CONTAINER_ID));
            let lower_path = path.to_ascii_lowercase();
            let is_ble = lower_path.contains("bthle")
                || lower_path.contains("00001812-0000-1000-8000-00805f9b34fb");

            seen.push(WinHidKeyboard {
                container_id,
                vid: info.vendor_id(),
                pid: info.product_id(),
                release_number: info.release_number(),
                product,
                manufacturer,
                is_ble,
            });
        }
        seen
    }

    static CACHED_BT_CHOICES: Mutex<Vec<DeviceChoice>> = Mutex::new(Vec::new());

    pub fn cached_choices() -> Vec<DeviceChoice> {
        CACHED_BT_CHOICES
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn discover(api: Option<&HidApi>) -> Vec<BluetoothDevice> {
        let nodes = list_present_bt_pnp_nodes();
        let hid_kbs = enumerate_bt_hid_keyboards(api);
        let devices = assemble_windows_bt_devices(&nodes, &hid_kbs);
        if let Ok(mut guard) = CACHED_BT_CHOICES.lock() {
            *guard = devices.iter().map(BluetoothDevice::choice).collect();
        }
        devices
    }

    // ------------------------------------------------------------------------
    // Windows Live Key Remapping (WH_KEYBOARD_LL) + Exact Repeat (FilterKeys)
    // ------------------------------------------------------------------------

    static STORAGE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
    static SAVED_CONFIGS: Mutex<Option<HashMap<String, BluetoothConfig>>> = Mutex::new(None);
    static ACTIVE_DEVICE_ID: Mutex<Option<String>> = Mutex::new(None);

    static HOOK_CONFIG_BITS: AtomicU64 = AtomicU64::new(0);
    static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);

    struct HookHandle {
        thread_id: u32,
        join: JoinHandle<()>,
    }

    static HOOK_HANDLE: Mutex<Option<HookHandle>> = Mutex::new(None);
    static ORIG_FILTERKEYS: Mutex<Option<FilterKeys>> = Mutex::new(None);

    // State exclusively accessed from the single WH_KEYBOARD_LL thread.
    struct HookRuntimeState {
        active_remaps: [u16; 256],
        caps_down_at: Option<Instant>,
        caps_triggered: bool,
    }

    impl HookRuntimeState {
        const fn new() -> Self {
            Self {
                active_remaps: [0; 256],
                caps_down_at: None,
                caps_triggered: false,
            }
        }
    }

    static HOOK_STATE: Mutex<HookRuntimeState> = Mutex::new(HookRuntimeState::new());

    fn load_configs_locked(guard: &mut Option<HashMap<String, BluetoothConfig>>) {
        if guard.is_some() {
            return;
        }
        let mut map = HashMap::new();
        if let Ok(path_guard) = STORAGE_PATH.lock() {
            if let Some(ref path) = *path_guard {
                if let Ok(text) = fs::read_to_string(path) {
                    if let Ok(parsed) = serde_json::from_str::<HashMap<String, BluetoothConfig>>(&text) {
                        map = parsed;
                    }
                }
            }
        }
        *guard = Some(map);
    }

    fn save_configs(map: &HashMap<String, BluetoothConfig>) {
        if let Ok(path_guard) = STORAGE_PATH.lock() {
            if let Some(ref path) = *path_guard {
                if let Some(parent) = path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Ok(data) = serde_json::to_vec_pretty(map) {
                    let _ = fs::write(path, data);
                }
            }
        }
    }

    pub fn init_storage(dir: Option<PathBuf>) {
        if let Some(folder) = dir {
            if let Ok(mut guard) = STORAGE_PATH.lock() {
                *guard = Some(folder.join("device_tuning.json"));
            }
            if let Ok(mut guard) = SAVED_CONFIGS.lock() {
                *guard = None;
                load_configs_locked(&mut guard);
            }
        }
    }

    fn send_vk(vk: u16, key_up: bool) {
        let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16 };
        let mut flags = 0u32;
        if is_extended_vk(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if key_up {
            flags |= KEYEVENTF_KEYUP;
        }
        let input = Input {
            r#type: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: vk,
                    w_scan: scan,
                    dw_flags: flags,
                    time: 0,
                    dw_extra_info: NEOKEY_INJECTED_TAG,
                },
            },
        };
        unsafe {
            SendInput(1, &input, core::mem::size_of::<Input>() as i32);
        }
    }

    unsafe extern "system" fn ll_keyboard_proc(code: i32, w_param: usize, l_param: isize) -> isize {
        if code < 0 || l_param == 0 {
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        }
        let kb = &*(l_param as *const KbdLlHookStruct);
        if (kb.flags & LLKHF_INJECTED) != 0 || kb.dw_extra_info == NEOKEY_INJECTED_TAG {
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        }

        let is_down = matches!(w_param, WM_KEYDOWN | WM_SYSKEYDOWN);
        let is_up = matches!(w_param, WM_KEYUP | WM_SYSKEYUP);
        if !is_down && !is_up {
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        }

        let vk = kb.vk_code;
        if vk >= 256 {
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        }
        let vk_idx = vk as usize;

        let (state, caps_delay_ms) = unpack_hook_config(HOOK_CONFIG_BITS.load(Ordering::Relaxed));

        let Ok(mut rt) = HOOK_STATE.try_lock() else {
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        };

        // Handle CapsLock anti-accidental delay when caps_mode == 0 and caps_delay_ms > 0.
        if vk == u32::from(VK_CAPITAL) && state.caps_mode == 0 && (caps_delay_ms > 0 || rt.caps_down_at.is_some()) {
            if is_down {
                let start = *rt.caps_down_at.get_or_insert_with(Instant::now);
                if !rt.caps_triggered && start.elapsed() >= Duration::from_millis(u64::from(caps_delay_ms)) {
                    rt.caps_triggered = true;
                    drop(rt);
                    send_vk(VK_CAPITAL, false);
                }
                return 1;
            }
            if is_up {
                let start = rt.caps_down_at.take();
                let was_triggered = rt.caps_triggered;
                rt.caps_triggered = false;
                drop(rt);
                if was_triggered {
                    send_vk(VK_CAPITAL, true);
                } else if start.is_some_and(|s| s.elapsed() >= Duration::from_millis(u64::from(caps_delay_ms))) {
                    send_vk(VK_CAPITAL, false);
                    send_vk(VK_CAPITAL, true);
                }
                return 1;
            }
        }

        // Always release whatever key was originally emitted on KeyDown to prevent stuck modifiers.
        if is_up {
            let active = rt.active_remaps[vk_idx];
            if active != 0 {
                rt.active_remaps[vk_idx] = 0;
                drop(rt);
                if active != REMAP_SUPPRESSED {
                    send_vk(active, true);
                }
                return 1;
            }
            return CallNextHookEx(null_mut(), code, w_param, l_param);
        }

        // KeyDown (initial or auto-repeat)
        let active = rt.active_remaps[vk_idx];
        if active != 0 {
            drop(rt);
            if active != REMAP_SUPPRESSED {
                send_vk(active, false);
            }
            return 1;
        }

        match translate_vk(state, vk) {
            RemapAction::PassThrough => CallNextHookEx(null_mut(), code, w_param, l_param),
            RemapAction::Suppress => {
                rt.active_remaps[vk_idx] = REMAP_SUPPRESSED;
                1
            }
            RemapAction::MapTo(target) => {
                rt.active_remaps[vk_idx] = target;
                drop(rt);
                send_vk(target, false);
                1
            }
        }
    }

    fn ensure_hook_running() -> Result<(), String> {
        let mut guard = HOOK_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() && HOOK_RUNNING.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(old) = guard.take() {
            unsafe {
                PostThreadMessageW(old.thread_id, WM_QUIT, 0, 0);
            }
            let _ = old.join.join();
        }
        if let Ok(mut rt) = HOOK_STATE.lock() {
            *rt = HookRuntimeState::new();
        }
        let (tx, rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let join = thread::Builder::new()
            .name("neokey-win-remap".into())
            .spawn(move || {
                let mut msg = Msg::default();
                unsafe {
                    // Force message queue creation before exposing thread_id.
                    PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                }
                let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), null_mut(), 0) };
                if hook.is_null() {
                    let _ = tx.send(Err("无法注册 Windows 实时键位映射钩子。".into()));
                    return;
                }
                HOOK_RUNNING.store(true, Ordering::SeqCst);
                let tid = unsafe { GetCurrentThreadId() };
                let _ = tx.send(Ok(tid));

                while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                unsafe {
                    UnhookWindowsHookEx(hook);
                }
                HOOK_RUNNING.store(false, Ordering::SeqCst);
            })
            .map_err(|e| format!("无法启动键位映射线程 · {e}"))?;

        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(thread_id)) => {
                *guard = Some(HookHandle { thread_id, join });
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err("Windows 键位映射线程初始化超时。".into())
            }
        }
    }

    fn stop_hook() {
        HOOK_CONFIG_BITS.store(0, Ordering::SeqCst);
        let handle = HOOK_HANDLE.lock().ok().and_then(|mut g| g.take());
        if let Some(h) = handle {
            unsafe {
                PostThreadMessageW(h.thread_id, WM_QUIT, 0, 0);
            }
            let _ = h.join.join();
        }
        // Release any remapped key that was still physically held when the hook stopped.
        let mut to_release = Vec::new();
        if let Ok(mut rt) = HOOK_STATE.lock() {
            for &mapped in &rt.active_remaps {
                if mapped != 0 && mapped != REMAP_SUPPRESSED {
                    to_release.push(mapped);
                }
            }
            *rt = HookRuntimeState::new();
        }
        for vk in to_release {
            send_vk(vk, true);
        }
    }

    fn get_filter_keys() -> Option<FilterKeys> {
        let mut fk = FilterKeys {
            cb_size: core::mem::size_of::<FilterKeys>() as u32,
            dw_flags: 0,
            i_wait_msec: 0,
            i_delay_msec: 0,
            i_repeat_msec: 0,
            i_bounce_msec: 0,
        };
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETFILTERKEYS,
                fk.cb_size,
                (&mut fk as *mut FilterKeys).cast(),
                0,
            )
        };
        if ok != 0 { Some(fk) } else { None }
    }

    fn apply_repeat_settings(cfg: BluetoothConfig) -> Result<(), String> {
        if needs_custom_repeat(cfg) {
            if let Ok(mut orig) = ORIG_FILTERKEYS.lock() {
                if orig.is_none() {
                    *orig = get_filter_keys();
                }
            }
            let mut fk = FilterKeys {
                cb_size: core::mem::size_of::<FilterKeys>() as u32,
                // Silent and invisible: no click, no beep, no tray indicator.
                dw_flags: FKF_FILTERKEYSON | FKF_AVAILABLE,
                i_wait_msec: 0,
                i_delay_msec: u32::from(cfg.initial_repeat_ms),
                i_repeat_msec: u32::from(cfg.key_repeat_ms),
                i_bounce_msec: 0,
            };
            let ok = unsafe {
                SystemParametersInfoW(
                    SPI_SETFILTERKEYS,
                    fk.cb_size,
                    (&mut fk as *mut FilterKeys).cast(),
                    SPIF_SENDCHANGE,
                )
            };
            if ok == 0 {
                return Err("Windows 按键重复速率写入失败。".into());
            }
        } else {
            restore_repeat_settings();
        }
        Ok(())
    }

    fn restore_repeat_settings() {
        let saved = ORIG_FILTERKEYS.lock().ok().and_then(|mut g| g.take());
        if let Some(mut fk) = saved {
            fk.cb_size = core::mem::size_of::<FilterKeys>() as u32;
            unsafe {
                SystemParametersInfoW(
                    SPI_SETFILTERKEYS,
                    fk.cb_size,
                    (&mut fk as *mut FilterKeys).cast(),
                    SPIF_SENDCHANGE,
                );
            }
        }
    }

    fn apply_live_config(cfg: BluetoothConfig) -> Result<(), String> {
        apply_repeat_settings(cfg)?;
        if needs_key_hook(cfg) {
            HOOK_CONFIG_BITS.store(pack_hook_config(cfg), Ordering::SeqCst);
            ensure_hook_running()?;
        } else {
            stop_hook();
        }
        Ok(())
    }

    pub fn read_bt_config(device_id: &str) -> Option<BluetoothConfig> {
        let mut guard = SAVED_CONFIGS.lock().ok()?;
        load_configs_locked(&mut guard);
        let cfg = guard
            .as_ref()
            .and_then(|m| m.get(device_id).copied())
            .unwrap_or(DEFAULT_BT_CONFIG);
        Some(cfg)
    }

    pub fn write_bt_config(device_id: &str, cfg: BluetoothConfig) -> Result<BluetoothConfig, String> {
        apply_live_config(cfg)?;
        if let Ok(mut guard) = SAVED_CONFIGS.lock() {
            load_configs_locked(&mut guard);
            let map = guard.get_or_insert_with(HashMap::new);
            if cfg == DEFAULT_BT_CONFIG {
                map.remove(device_id);
            } else {
                map.insert(device_id.to_owned(), cfg);
            }
            save_configs(map);
        }
        if let Ok(mut active) = ACTIVE_DEVICE_ID.lock() {
            *active = if cfg == DEFAULT_BT_CONFIG {
                None
            } else {
                Some(device_id.to_owned())
            };
        }
        Ok(cfg)
    }

    /// Synchronizes the Windows live engine with the currently connected devices:
    /// - If the active tuned device disconnected, deactivates the hook/repeat unless another
    ///   connected device has a saved non-default config.
    /// - If a connected device has a saved non-default config and none is active yet (e.g. startup
    ///   or reconnect), activates it automatically.
    pub fn sync_connected_devices(devices: &[BluetoothDevice]) {
        let configs = {
            let Ok(mut guard) = SAVED_CONFIGS.lock() else {
                return;
            };
            load_configs_locked(&mut guard);
            guard.clone().unwrap_or_default()
        };

        let current_active = ACTIVE_DEVICE_ID.lock().ok().and_then(|g| g.clone());
        if let Some(ref active_id) = current_active {
            if devices.iter().any(|d| d.id == *active_id) {
                if let Some(&cfg) = configs.get(active_id) {
                    if cfg != DEFAULT_BT_CONFIG {
                        return;
                    }
                }
            }
        }

        // Look for any connected device with a saved non-default config.
        if let Some((dev_id, cfg)) = devices
            .iter()
            .find_map(|d| configs.get(&d.id).copied().filter(|&c| c != DEFAULT_BT_CONFIG).map(|c| (d.id.clone(), c)))
        {
            if apply_live_config(cfg).is_ok() {
                if let Ok(mut active) = ACTIVE_DEVICE_ID.lock() {
                    *active = Some(dev_id);
                }
            }
        } else if current_active.is_some() || HOOK_RUNNING.load(Ordering::SeqCst) {
            stop_hook();
            restore_repeat_settings();
            if let Ok(mut active) = ACTIVE_DEVICE_ID.lock() {
                *active = None;
            }
        }
    }

    /// Immediately activates the selected device's saved tuning profile on Windows
    /// when switching between multiple connected Bluetooth / managed keyboards in the UI.
    pub fn activate_device(device_id: &str) {
        let already_active = ACTIVE_DEVICE_ID
            .lock()
            .ok()
            .is_some_and(|g| g.as_deref() == Some(device_id));
        if already_active {
            return;
        }
        let Some(cfg) = read_bt_config(device_id) else {
            return;
        };
        if apply_live_config(cfg).is_ok() {
            if let Ok(mut active) = ACTIVE_DEVICE_ID.lock() {
                *active = Some(device_id.to_owned());
            }
        }
    }

    pub fn shutdown() {
        stop_hook();
        restore_repeat_settings();
        if let Ok(mut active) = ACTIVE_DEVICE_ID.lock() {
            *active = None;
        }
    }

    #[cfg(test)]
    pub fn assert_abi_sizes() {
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(core::mem::size_of::<Input>(), 40);
            assert_eq!(core::mem::size_of::<KbdLlHookStruct>(), 24);
            assert_eq!(core::mem::size_of::<FilterKeys>(), 24);
        }
    }
}

#[cfg(target_os = "windows")]
pub use native::{
    activate_device, cached_choices, discover, init_storage, read_bt_config, shutdown,
    sync_connected_devices, write_bt_config,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_bluetooth_and_usb_vid_pid_and_mac_formats() {
        // Classic BT HID (8-digit vendor-source + VID)
        assert_eq!(
            parse_pnp_vid_pid(
                r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&00020A5C_PID&8502\7&1234&0&2073100105CB_C00000000"
            ),
            (Some(0x0A5C), Some(0x8502))
        );
        // BLE HOGP (6-digit vendor-source + VID)
        assert_eq!(
            parse_pnp_vid_pid(
                r"BTHLEDevice\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&02245a_PID&8276_REV&0001\8&abcd&0&0012"
            ),
            (Some(0x245A), Some(0x8276))
        );
        // Standard USB HID
        assert_eq!(
            parse_pnp_vid_pid(r"HID\VID_04D9&PID_1818&MI_00\7&1A2B3C&0&0000"),
            (Some(0x04D9), Some(0x1818))
        );
        assert_eq!(
            format_bt_mac("2073100105cb"),
            Some("20:73:10:01:05:CB".into())
        );
        assert_eq!(format_bt_mac("000000000000"), None);
        assert_eq!(
            extract_mac_from_instance_id(r"BTHENUM\DEV_2073100105CB\7&1A2B&0&BLUETOOTHDEVICE_2073100105CB"),
            Some("20:73:10:01:05:CB".into())
        );
        assert_eq!(
            hid_path_to_instance_id(
                r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02245a_pid&8276&col01#9&2a3b4c5d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
            ),
            Some(r"hid\{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02245a_pid&8276&col01\9&2a3b4c5d&0&0000".into())
        );
        assert!(is_bt_hid_path(
            r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02245a_pid&8276&col01#9&2a3b4c5d&0&0000"
        ));
        assert!(is_bt_hid_path(
            r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&00020A5C_PID&8502"
        ));
        assert!(!is_bt_hid_path(r"\\?\hid#vid_320f&pid_5055#7&1234"));
        assert!(is_bt_keyboard_cod(0x0000_2540));
        assert!(!is_bt_keyboard_cod(0x0000_2580)); // Mouse only
        assert!(is_bt_mouse_only_cod(0x0000_2580));
        assert!(!is_bt_mouse_only_cod(0x0000_25C0)); // Keyboard + Trackpad combo
        assert_eq!(format_bcd_version(0x0111), Some("1.11".into()));
        assert_eq!(format_bcd_version(0), None);
        assert_eq!(
            parse_pnp_rev(
                r"BTHLEDevice\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&02045e_PID&0832_REV&0138_ed9541e75b57"
            ),
            Some(0x0138)
        );
        assert_eq!(format_bcd_version(0x0138), Some("1.38".into()));
    }

    #[test]
    fn assembles_connected_atk_filco_and_generic_bt_while_filtering_disconnected_and_mice() {
        let nodes = vec![
            // Connected Filco MINILA-R (Classic BT, no battery)
            WinPnpNode {
                instance_id: r"BTHENUM\DEV_2073100105CB\7&1111&0&BLUETOOTHDEVICE_2073100105CB".into(),
                container_id: Some("{FILCO-CID}".into()),
                friendly_name: Some("MINILA-R Convertible".into()),
                device_class: Some("Bluetooth".into()),
                bt_address: Some("2073100105cb".into()),
                bt_cod: Some(0x0000_2540),
                is_connected: Some(true),
                firmware_version: Some("1.1.11".into()),
                ..Default::default()
            },
            WinPnpNode {
                instance_id: r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&00020A5C_PID&8502\7&2222&0&2073100105CB".into(),
                container_id: Some("{FILCO-CID}".into()),
                device_desc: Some("Bluetooth HID Device".into()),
                device_class: Some("HIDClass".into()),
                ..Default::default()
            },
            // Connected ATK V75X (BLE, battery 64% on GATT Battery Service sibling node)
            WinPnpNode {
                instance_id: r"BTHLE\DEV_D102775A34A5\7&3333&0&D102775A34A5".into(),
                container_id: Some("{ATK-CID}".into()),
                friendly_name: Some("ATK V75X-1".into()),
                device_class: Some("Bluetooth".into()),
                bt_address: Some("d102775a34a5".into()),
                is_connected: Some(true),
                ..Default::default()
            },
            WinPnpNode {
                instance_id: r"BTHLEDevice\{0000180f-0000-1000-8000-00805f9b34fb}_Dev_VID&02245a_PID&8276\8&4444".into(),
                container_id: Some("{ATK-CID}".into()),
                device_desc: Some("Battery Service".into()),
                battery_level: Some(64),
                ..Default::default()
            },
            // Paired but DISCONNECTED BLE keyboard that still keeps a persistent HID node (must be excluded!)
            WinPnpNode {
                instance_id: r"BTHLE\DEV_AABBCCDDEEFF\7&5555&0&AABBCCDDEEFF".into(),
                container_id: Some("{OFFLINE-KB}".into()),
                friendly_name: Some("Keychron K2".into()),
                bt_vid: Some(0x05AC),
                bt_pid: Some(0x024F),
                bt_cod: Some(0x0000_2540),
                is_connected: Some(false),
                ..Default::default()
            },
            // Connected Microsoft Designer Compact Keyboard (BLE, 100% battery, REV 0138)
            WinPnpNode {
                instance_id: r"BTHLE\Dev_ed9541e75b57\b&1ebf6de0&0&ed9541e75b57".into(),
                container_id: Some("{MS-DESIGNER-CID}".into()),
                friendly_name: Some("Designer Compact Keyboard".into()),
                device_class: Some("Bluetooth".into()),
                is_connected: Some(true),
                battery_level: Some(100),
                ..Default::default()
            },
            WinPnpNode {
                instance_id: r"BTHLEDevice\{0000180f-0000-1000-8000-00805f9b34fb}_Dev_VID&02045e_PID&0832_REV&0138_ed9541e75b57\c&25e4&0&000b".into(),
                container_id: Some("{MS-DESIGNER-CID}".into()),
                is_connected: Some(false),
                ..Default::default()
            },
            // Connected Logitech K380 (Classic BT)
            WinPnpNode {
                instance_id: r"BTHENUM\Dev_F473350BA3C6\b&62612bf&0&BluetoothDevice_F473350BA3C6".into(),
                container_id: Some("{K380-CID}".into()),
                friendly_name: Some("Keyboard K380".into()),
                device_class: Some("Bluetooth".into()),
                bt_address: Some("F473350BA3C6".into()),
                bt_vid: Some(0x046D),
                bt_pid: Some(0xB342),
                bt_cod: Some(0x0000_2540),
                is_connected: Some(true),
                ..Default::default()
            },
            // Connected Bluetooth mouse (must be excluded!)
            WinPnpNode {
                instance_id: r"BTHLE\DEV_112233445566\7&6666&0&112233445566".into(),
                container_id: Some("{MOUSE-CID}".into()),
                friendly_name: Some("MX Master 3S".into()),
                device_class: Some("Mouse".into()),
                bt_cod: Some(0x0000_2580),
                is_connected: Some(true),
                battery_level: Some(90),
                ..Default::default()
            },
        ];

        let hids = vec![
            WinHidKeyboard {
                container_id: Some("{FILCO-CID}".into()),
                vid: 0x0A5C,
                pid: 0x8502,
                release_number: 0,
                product: "HID Keyboard Device".into(),
                manufacturer: String::new(),
                is_ble: false,
            },
            WinHidKeyboard {
                container_id: Some("{ATK-CID}".into()),
                vid: 0x245A,
                pid: 0x8276,
                release_number: 0,
                product: String::new(),
                manufacturer: String::new(),
                is_ble: true,
            },
            // Persistent Windows BLE HID interface for a disconnected keyboard -> must NOT be shown online
            WinHidKeyboard {
                container_id: Some("{OFFLINE-KB}".into()),
                vid: 0x05AC,
                pid: 0x024F,
                release_number: 0,
                product: "Keychron K2".into(),
                manufacturer: String::new(),
                is_ble: true,
            },
        ];

        let devices = assemble_windows_bt_devices(&nodes, &hids);
        assert_eq!(devices.len(), 4);

        assert_eq!(devices[0].id, "atk-v75x");
        assert_eq!(devices[0].profile, "v75x-bt");
        assert_eq!(devices[0].transport, "蓝牙");
        assert_eq!(devices[0].transport_detail, "BLE");
        assert_eq!(devices[0].level, Some(64));
        assert_eq!(devices[0].address.as_deref(), Some("D1:02:77:5A:34:A5"));

        assert_eq!(devices[1].id, "filco-minila-r");
        assert_eq!(devices[1].name, "Filco MINILA-R");
        assert_eq!(devices[1].profile, "filco-minila");
        assert_eq!(devices[1].transport, "蓝牙");
        assert_eq!(devices[1].transport_detail, "BT ACL");
        assert_eq!(devices[1].firmware, "1.1.11");
        assert_eq!(devices[1].level, None);
        assert_eq!(devices[1].address.as_deref(), Some("20:73:10:01:05:CB"));

        assert_eq!(devices[2].id, "logi-k380");
        assert_eq!(devices[2].name, "Logitech K380");
        assert_eq!(devices[2].profile, "logi-k380");
        assert_eq!(devices[2].transport_detail, "BT ACL");
        assert_eq!(devices[2].address.as_deref(), Some("F4:73:35:0B:A3:C6"));

        assert_eq!(devices[3].id, "ms-designer-compact");
        assert_eq!(devices[3].name, "Microsoft Designer Compact");
        assert_eq!(devices[3].profile, "ms-designer-compact");
        assert_eq!(devices[3].transport_detail, "BLE");
        assert_eq!(devices[3].firmware, "1.38");
        assert_eq!(devices[3].level, Some(100));
        assert_eq!(devices[3].address.as_deref(), Some("ED:95:41:E7:5B:57"));
    }

    #[test]
    fn windows_key_remap_matches_all_profiles_and_presets() {
        // Default: everything passes through, hook not needed.
        assert!(!needs_key_hook(DEFAULT_BT_CONFIG));
        assert!(!needs_custom_repeat(DEFAULT_BT_CONFIG));
        let default_km = KeyMapState {
            mac: false,
            win_lock: false,
            swapped: false,
            caps_mode: 0,
            esc_tilde: false,
            bs_backslash: false,
        };
        assert_eq!(translate_vk(default_km, u32::from(VK_LWIN)), RemapAction::PassThrough);

        // HHKB preset: mac + Caps->LCtrl + BS<->\
        let hhkb = KeyMapState {
            mac: true,
            win_lock: false,
            swapped: false,
            caps_mode: 1,
            esc_tilde: false,
            bs_backslash: true,
        };
        assert_eq!(translate_vk(hhkb, u32::from(VK_LMENU)), RemapAction::MapTo(VK_LWIN));
        assert_eq!(translate_vk(hhkb, u32::from(VK_LWIN)), RemapAction::MapTo(VK_LMENU));
        assert_eq!(translate_vk(hhkb, u32::from(VK_CAPITAL)), RemapAction::MapTo(VK_LCONTROL));
        assert_eq!(translate_vk(hhkb, u32::from(VK_BACK)), RemapAction::MapTo(VK_OEM_5));
        assert_eq!(translate_vk(hhkb, u32::from(VK_OEM_5)), RemapAction::MapTo(VK_BACK));

        // Vim preset: mac + Caps->Esc + Esc<->~
        let vim = KeyMapState {
            mac: true,
            win_lock: false,
            swapped: false,
            caps_mode: 2,
            esc_tilde: true,
            bs_backslash: false,
        };
        assert_eq!(translate_vk(vim, u32::from(VK_CAPITAL)), RemapAction::MapTo(VK_ESCAPE));
        assert_eq!(translate_vk(vim, u32::from(VK_ESCAPE)), RemapAction::MapTo(VK_OEM_3));
        assert_eq!(translate_vk(vim, u32::from(VK_OEM_3)), RemapAction::MapTo(VK_ESCAPE));

        // Gaming + mac + win_lock + WASD swap
        let gaming = KeyMapState {
            mac: true,
            win_lock: true,
            swapped: true,
            caps_mode: 3,
            esc_tilde: false,
            bs_backslash: false,
        };
        assert_eq!(translate_vk(gaming, u32::from(VK_LMENU)), RemapAction::MapTo(VK_LWIN));
        assert_eq!(translate_vk(gaming, u32::from(VK_LWIN)), RemapAction::Suppress);
        assert_eq!(translate_vk(gaming, u32::from(VK_RWIN)), RemapAction::Suppress);
        assert_eq!(translate_vk(gaming, u32::from(VK_CAPITAL)), RemapAction::Suppress);
        assert_eq!(translate_vk(gaming, u32::from(VK_W)), RemapAction::MapTo(VK_UP));
        assert_eq!(translate_vk(gaming, u32::from(VK_UP)), RemapAction::MapTo(VK_W));
        assert!(is_extended_vk(VK_UP));
        assert!(is_extended_vk(VK_LWIN));
        assert!(is_extended_vk(VK_RMENU));
        assert!(is_extended_vk(VK_RCONTROL));
        assert!(!is_extended_vk(VK_W));
        assert!(!is_extended_vk(VK_LMENU));
        assert!(!is_extended_vk(VK_LCONTROL));

        // Atomic pack/unpack round-trip
        let cfg = BluetoothConfig {
            mac: true,
            win_lock: true,
            swapped: true,
            caps_mode: 2,
            esc_tilde: true,
            bs_backslash: true,
            key_repeat_ms: 33,
            initial_repeat_ms: 225,
            caps_delay_ms: 150,
        };
        let (unpacked, delay) = unpack_hook_config(pack_hook_config(cfg));
        assert_eq!(unpacked.mac, cfg.mac);
        assert_eq!(unpacked.win_lock, cfg.win_lock);
        assert_eq!(unpacked.swapped, cfg.swapped);
        assert_eq!(unpacked.caps_mode, cfg.caps_mode);
        assert_eq!(unpacked.esc_tilde, cfg.esc_tilde);
        assert_eq!(unpacked.bs_backslash, cfg.bs_backslash);
        assert_eq!(delay, 150);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_ffi_struct_sizes_match_win32_abi() {
        native::assert_abi_sizes();
    }
}
