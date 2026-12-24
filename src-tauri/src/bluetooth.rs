//! Cross-platform Bluetooth & managed-HID keyboard discovery, live battery telemetry,
//! and real-time per-device tuning / key remapping (macOS `hidutil` and Windows native
//! `WH_KEYBOARD_LL` + `FilterKeys`) for ATK V75X (BLE), Filco MINILA-R (Bluetooth & USB),
//! and other Bluetooth keyboards.
use crate::keyboard::{
    BluetoothConfig, Capabilities, Change, DeviceChoice, Request, Setting, Snapshot,
};
use crate::logitech;
use hidapi::{BusType, HidApi};
#[cfg(any(target_os = "macos", test))]
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Mutex;

#[cfg(target_os = "macos")]
use std::{
    collections::{HashMap, HashSet},
    fs,
    process::Command,
    time::{Duration, Instant},
};

pub const DEFAULT_BT_CONFIG: BluetoothConfig = BluetoothConfig {
    mac: false,
    win_lock: false,
    swapped: false,
    caps_mode: 0,
    esc_tilde: false,
    bs_backslash: false,
    key_repeat_ms: 83,
    initial_repeat_ms: 500,
    caps_delay_ms: 0,
};

#[derive(Debug, Clone)]
pub struct BluetoothDevice {
    pub id: String,
    pub name: String,
    pub profile: String,
    pub product: String,
    pub vid: u16,
    pub pid: u16,
    pub address: Option<String>,
    pub firmware: String,
    pub transport: String,
    pub wireless: bool,
    pub transport_detail: String,
    pub nkro: Option<bool>,
    pub rate: Option<u16>,
    pub level: Option<u8>,
    pub charging: bool,
    pub fn_lock: Option<bool>,
    pub host_channel: Option<u8>,
    pub host_count: Option<u8>,
}

#[cfg(any(target_os = "macos", test))]
const USAGE_NONE: u64 = 0x7_0000_0000;
#[cfg(any(target_os = "macos", test))]
const USAGE_LCTRL: u64 = 0x7_0000_00E0;
#[cfg(any(target_os = "macos", test))]
const USAGE_LALT: u64 = 0x7_0000_00E2;
#[cfg(any(target_os = "macos", test))]
const USAGE_LGUI: u64 = 0x7_0000_00E3;
#[cfg(any(target_os = "macos", test))]
const USAGE_RALT: u64 = 0x7_0000_00E6;
#[cfg(any(target_os = "macos", test))]
const USAGE_RGUI: u64 = 0x7_0000_00E7;
#[cfg(any(target_os = "macos", test))]
const USAGE_CAPS: u64 = 0x7_0000_0039;
#[cfg(any(target_os = "macos", test))]
const USAGE_ESC: u64 = 0x7_0000_0029;
#[cfg(any(target_os = "macos", test))]
const USAGE_GRAVE: u64 = 0x7_0000_0035;
#[cfg(any(target_os = "macos", test))]
const USAGE_BACKSPACE: u64 = 0x7_0000_002A;
#[cfg(any(target_os = "macos", test))]
const USAGE_BACKSLASH: u64 = 0x7_0000_0031;
#[cfg(any(target_os = "macos", test))]
const USAGE_W: u64 = 0x7_0000_001A;
#[cfg(any(target_os = "macos", test))]
const USAGE_A: u64 = 0x7_0000_0004;
#[cfg(any(target_os = "macos", test))]
const USAGE_S: u64 = 0x7_0000_0016;
#[cfg(any(target_os = "macos", test))]
const USAGE_D: u64 = 0x7_0000_0007;
#[cfg(any(target_os = "macos", test))]
const USAGE_UP: u64 = 0x7_0000_0052;
#[cfg(any(target_os = "macos", test))]
const USAGE_LEFT: u64 = 0x7_0000_0050;
#[cfg(any(target_os = "macos", test))]
const USAGE_DOWN: u64 = 0x7_0000_0051;
#[cfg(any(target_os = "macos", test))]
const USAGE_RIGHT: u64 = 0x7_0000_004F;

#[cfg(target_os = "macos")]
const BT_CACHE_FG_TTL_SECS: u64 = 60;
#[cfg(target_os = "macos")]
const BT_CACHE_BG_TTL_SECS: u64 = 600;

pub fn is_atk_v75x_name(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    ["v75x", "vxe75", "atkv75", "vgnvxe"]
        .iter()
        .any(|needle| normalized.contains(needle))
}

pub fn is_filco_minila(vid: u16, pid: u16, name: &str) -> bool {
    is_filco_minila_meta(vid, pid, name, "")
}

pub fn is_filco_minila_meta(vid: u16, pid: u16, name: &str, manufacturer: &str) -> bool {
    let lower_name = name.to_ascii_lowercase();
    let lower_mfr = manufacturer.to_ascii_lowercase();
    (vid == 0x0a5c && pid == 0x8502)
        || lower_name.contains("minila")
        || lower_name.contains("filco")
        || lower_mfr.contains("diatec")
        || lower_mfr.contains("filco")
}

pub fn is_logi_k380(vid: u16, pid: u16, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (vid == logitech::LOGI_VID && pid == logitech::K380_PID) || lower.contains("k380")
}

pub fn is_ms_designer_compact(vid: u16, pid: u16, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (vid == 0x045e && pid == 0x0832) || lower.contains("designer compact")
}

pub fn canonical_device(vid: u16, pid: u16, raw_name: &str) -> (String, String, String) {
    let trimmed = raw_name.trim();
    if is_atk_v75x_name(trimmed) || (vid == 0x245a && pid == 0x8276) {
        return ("atk-v75x".into(), "ATK V75X".into(), "v75x-bt".into());
    }
    if is_filco_minila(vid, pid, trimmed) {
        return (
            "filco-minila-r".into(),
            "Filco MINILA-R".into(),
            "filco-minila".into(),
        );
    }
    if is_logi_k380(vid, pid, trimmed) {
        return (
            "logi-k380".into(),
            "Logitech K380".into(),
            "logi-k380".into(),
        );
    }
    if is_ms_designer_compact(vid, pid, trimmed) {
        return (
            "ms-designer-compact".into(),
            "Microsoft Designer Compact".into(),
            "ms-designer-compact".into(),
        );
    }
    let slug: String = trimmed
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.trim_matches('-');
    let id = if slug.is_empty() {
        format!("bt-{vid:04x}-{pid:04x}")
    } else {
        format!("bt-{slug}")
    };
    let name = if trimmed.is_empty() {
        format!("Bluetooth ({vid:04X}:{pid:04X})")
    } else {
        trimmed.to_owned()
    };
    (id, name, "generic-bt".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMapState {
    pub mac: bool,
    pub win_lock: bool,
    pub swapped: bool,
    pub caps_mode: u8,
    pub esc_tilde: bool,
    pub bs_backslash: bool,
}

#[cfg(any(target_os = "macos", test))]
pub fn build_user_key_mapping(state: KeyMapState) -> Vec<(u64, u64)> {
    let mut pairs = Vec::new();
    match (state.mac, state.win_lock) {
        (true, false) => {
            pairs.extend_from_slice(&[
                (USAGE_LALT, USAGE_LGUI),
                (USAGE_LGUI, USAGE_LALT),
                (USAGE_RALT, USAGE_RGUI),
                (USAGE_RGUI, USAGE_RALT),
            ]);
        }
        (false, true) => {
            pairs.extend_from_slice(&[(USAGE_LGUI, USAGE_NONE), (USAGE_RGUI, USAGE_NONE)]);
        }
        (true, true) => {
            pairs.extend_from_slice(&[
                (USAGE_LALT, USAGE_LGUI),
                (USAGE_LGUI, USAGE_NONE),
                (USAGE_RALT, USAGE_RGUI),
                (USAGE_RGUI, USAGE_NONE),
            ]);
        }
        (false, false) => {}
    }
    match state.caps_mode {
        1 => pairs.push((USAGE_CAPS, USAGE_LCTRL)),
        2 => pairs.push((USAGE_CAPS, USAGE_ESC)),
        3 => pairs.push((USAGE_CAPS, USAGE_NONE)),
        _ => {}
    }
    if state.esc_tilde {
        pairs.extend_from_slice(&[(USAGE_ESC, USAGE_GRAVE), (USAGE_GRAVE, USAGE_ESC)]);
    }
    if state.bs_backslash {
        pairs.extend_from_slice(&[
            (USAGE_BACKSPACE, USAGE_BACKSLASH),
            (USAGE_BACKSLASH, USAGE_BACKSPACE),
        ]);
    }
    if state.swapped {
        pairs.extend_from_slice(&[
            (USAGE_W, USAGE_UP),
            (USAGE_UP, USAGE_W),
            (USAGE_A, USAGE_LEFT),
            (USAGE_LEFT, USAGE_A),
            (USAGE_S, USAGE_DOWN),
            (USAGE_DOWN, USAGE_S),
            (USAGE_D, USAGE_RIGHT),
            (USAGE_RIGHT, USAGE_D),
        ]);
    }
    pairs
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_user_key_mapping(output: &str) -> KeyMapState {
    let mut pairs = Vec::new();
    let mut current_src: Option<u64> = None;
    let mut current_dst: Option<u64> = None;

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.contains("HIDKeyboardModifierMappingSrc") {
            current_src = parse_u64_value(trimmed);
        } else if trimmed.contains("HIDKeyboardModifierMappingDst") {
            current_dst = parse_u64_value(trimmed);
        } else if trimmed.starts_with('}') {
            if let (Some(src), Some(dst)) = (current_src.take(), current_dst.take()) {
                pairs.push((src, dst));
            }
        }
    }
    if let (Some(src), Some(dst)) = (current_src, current_dst) {
        pairs.push((src, dst));
    }

    let has = |src, dst| pairs.iter().any(|&(s, d)| s == src && d == dst);
    let caps_mode = if has(USAGE_CAPS, USAGE_LCTRL) {
        1
    } else if has(USAGE_CAPS, USAGE_ESC) {
        2
    } else if has(USAGE_CAPS, USAGE_NONE) || has(USAGE_CAPS, 0) {
        3
    } else {
        0
    };
    KeyMapState {
        mac: has(USAGE_LALT, USAGE_LGUI),
        win_lock: has(USAGE_LGUI, USAGE_NONE) || has(USAGE_LGUI, 0),
        swapped: has(USAGE_W, USAGE_UP) && has(USAGE_A, USAGE_LEFT),
        caps_mode,
        esc_tilde: has(USAGE_ESC, USAGE_GRAVE) && has(USAGE_GRAVE, USAGE_ESC),
        bs_backslash: has(USAGE_BACKSPACE, USAGE_BACKSLASH)
            && has(USAGE_BACKSLASH, USAGE_BACKSPACE),
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_u64_value(line: &str) -> Option<u64> {
    let rhs = line.split('=').nth(1)?.trim().trim_end_matches(';').trim();
    if let Some(hex) = rhs.strip_prefix("0x").or_else(|| rhs.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        rhs.parse::<u64>().ok()
    }
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_hidutil_scalar(output: &str, key: &str) -> Option<u64> {
    for line in output.lines() {
        if let Some(pos) = line.find(key) {
            let val = line[pos + key.len()..].trim();
            if val.is_empty() || val == "(null)" {
                return None;
            }
            return val.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn ns_to_ms(ns: u64) -> u16 {
    ((ns + 500_000) / 1_000_000).min(u64::from(u16::MAX)) as u16
}

/// Parses `pmset -g accps` for a matching accessory line, returning `(percent, is_charging)`.
#[cfg(any(target_os = "macos", test))]
pub fn parse_pmset_battery(output: &str, product: &str) -> Option<(u8, bool)> {
    let target = product.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    for line in output.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('-') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if !lower.contains(&target) {
            continue;
        }
        if let Some(percent_pos) = trimmed.find('%') {
            let digits: String = trimmed[..percent_pos]
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            if let Ok(level) = digits.parse::<u8>() {
                if level <= 100 {
                    let tail = &lower[percent_pos..];
                    let charging = tail.contains("charging")
                        && !tail.contains("discharging")
                        && !tail.contains("not charging");
                    return Some((level, charging));
                }
            }
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn parse_hex_u16(raw: Option<&str>) -> Option<u16> {
    let s = raw?.trim();
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    u16::from_str_radix(hex.split_whitespace().next()?, 16).ok()
}

#[cfg(any(target_os = "macos", test))]
fn parse_sp_battery(info: &Value) -> Option<u8> {
    for key in ["device_batteryLevelMain", "device_batteryLevelCombined"] {
        if let Some(raw) = info.get(key).and_then(Value::as_str) {
            let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(level) = digits.parse::<u8>() {
                if level <= 100 {
                    return Some(level);
                }
            }
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_sp_bluetooth_json(json_str: &str, pmset_output: &str) -> Vec<BluetoothDevice> {
    let Ok(root) = serde_json::from_str::<Value>(json_str) else {
        return Vec::new();
    };
    let Some(controllers) = root.get("SPBluetoothDataType").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for controller in controllers {
        let Some(connected) = controller.get("device_connected").and_then(Value::as_array) else {
            continue;
        };
        for entry in connected {
            let Some(map) = entry.as_object() else {
                continue;
            };
            for (product_name, info) in map {
                let minor = info
                    .get("device_minorType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let vid = parse_hex_u16(info.get("device_vendorID").and_then(Value::as_str))
                    .unwrap_or(0);
                let pid = parse_hex_u16(info.get("device_productID").and_then(Value::as_str))
                    .unwrap_or(0);

                if !minor.eq_ignore_ascii_case("keyboard")
                    && !is_atk_v75x_name(product_name)
                    && !is_filco_minila(vid, pid, product_name)
                    && !is_logi_k380(vid, pid, product_name)
                    && !is_ms_designer_compact(vid, pid, product_name)
                {
                    continue;
                }

                let (id, name, profile) = canonical_device(vid, pid, product_name);
                if devices.iter().any(|d: &BluetoothDevice| d.id == id) {
                    continue;
                }

                let services = info
                    .get("device_services")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_ble = services.contains("BLE") || id == "ms-designer-compact";
                let transport_detail = if is_ble { "BLE" } else { "BT ACL" }.to_owned();

                let raw_fw = info
                    .get("device_firmwareVersion")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let firmware = match raw_fw {
                    Some(fw) => fw.to_owned(),
                    None if is_ble => "BLE".to_owned(),
                    None => "BT".to_owned(),
                };

                let address = info
                    .get("device_address")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());

                let nkro = match id.as_str() {
                    "atk-v75x" => Some(true),
                    "filco-minila-r" | "logi-k380" | "ms-designer-compact" => Some(false),
                    _ => None,
                };
                let (level, charging) = parse_pmset_battery(pmset_output, product_name)
                    .map(|(lvl, chg)| (Some(lvl), chg))
                    .unwrap_or_else(|| (parse_sp_battery(info), false));

                devices.push(BluetoothDevice {
                    id,
                    name,
                    profile,
                    product: product_name.trim().to_owned(),
                    vid,
                    pid,
                    address,
                    firmware,
                    transport: "蓝牙".into(),
                    wireless: true,
                    transport_detail,
                    nkro,
                    rate: Some(125),
                    level,
                    charging,
                    fn_lock: None,
                    host_channel: None,
                    host_count: None,
                });
            }
        }
    }
    devices
}

#[cfg(target_os = "macos")]
fn read_pmset_accps() -> String {
    Command::new("pmset")
        .args(["-g", "accps"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
struct BtMetaCache {
    fetched_at: Instant,
    sp_json: String,
    last_pmset: String,
    choices: Vec<DeviceChoice>,
}

#[cfg(target_os = "macos")]
static BT_META_CACHE: Mutex<Option<BtMetaCache>> = Mutex::new(None);

#[cfg(target_os = "macos")]
static BT_CONFIG_CACHE: Mutex<Option<HashMap<(u16, u16), BluetoothConfig>>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static MACOS_STORAGE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static MACOS_SAVED_CONFIGS: Mutex<Option<HashMap<String, BluetoothConfig>>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static MACOS_LAST_SEEN_IDS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

static MERGED_CHOICES_CACHE: Mutex<Option<Vec<DeviceChoice>>> = Mutex::new(None);

#[cfg(target_os = "macos")]
fn macos_load_configs_locked(guard: &mut Option<HashMap<String, BluetoothConfig>>) {
    if guard.is_some() {
        return;
    }
    let mut map = HashMap::new();
    if let Ok(path_guard) = MACOS_STORAGE_PATH.lock() {
        if let Some(ref path) = *path_guard {
            if let Ok(text) = fs::read_to_string(path) {
                if let Ok(parsed) = serde_json::from_str::<HashMap<String, BluetoothConfig>>(&text)
                {
                    map = parsed;
                }
            }
        }
    }
    *guard = Some(map);
}

#[cfg(target_os = "macos")]
fn macos_save_config(device_id: &str, cfg: BluetoothConfig) {
    let Ok(mut guard) = MACOS_SAVED_CONFIGS.lock() else {
        return;
    };
    macos_load_configs_locked(&mut guard);
    let map = guard.get_or_insert_with(HashMap::new);
    if cfg == DEFAULT_BT_CONFIG {
        map.remove(device_id);
    } else {
        map.insert(device_id.to_owned(), cfg);
    }
    if let Ok(path_guard) = MACOS_STORAGE_PATH.lock() {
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

/// Restores saved macOS `hidutil` presets when a Bluetooth/USB keyboard newly connects or
/// reconnects after sleep/reboot, without overriding non-default manual OS settings.
#[cfg(target_os = "macos")]
fn macos_restore_reconnected(devices: &[BluetoothDevice]) {
    let saved_map = {
        let Ok(mut guard) = MACOS_SAVED_CONFIGS.lock() else {
            return;
        };
        macos_load_configs_locked(&mut guard);
        guard.clone().unwrap_or_default()
    };
    let current_ids: HashSet<String> = devices.iter().map(|d| d.id.clone()).collect();
    let newly_connected: Vec<&BluetoothDevice> = {
        let Ok(mut prev_guard) = MACOS_LAST_SEEN_IDS.lock() else {
            return;
        };
        let fresh: Vec<&BluetoothDevice> = match prev_guard.as_ref() {
            Some(prev) => devices.iter().filter(|d| !prev.contains(&d.id)).collect(),
            None => devices.iter().collect(),
        };
        *prev_guard = Some(current_ids);
        fresh
    };
    for dev in newly_connected {
        let Some(&saved_cfg) = saved_map.get(&dev.id) else {
            continue;
        };
        if saved_cfg == DEFAULT_BT_CONFIG || dev.vid == 0 || dev.pid == 0 {
            continue;
        }
        if read_bt_config(&dev.id, dev.vid, dev.pid, false) == Some(DEFAULT_BT_CONFIG) {
            let _ = write_bt_config_raw(&dev.id, dev.vid, dev.pid, saved_cfg);
        }
    }
}

pub fn init_storage(dir: Option<PathBuf>) {
    #[cfg(target_os = "windows")]
    crate::win_bt::init_storage(dir);
    #[cfg(target_os = "macos")]
    if let Some(folder) = dir {
        if let Ok(mut guard) = MACOS_STORAGE_PATH.lock() {
            *guard = Some(folder.join("device_tuning.json"));
        }
        if let Ok(mut guard) = MACOS_SAVED_CONFIGS.lock() {
            *guard = None;
            macos_load_configs_locked(&mut guard);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = dir;
}

pub fn shutdown() {
    #[cfg(target_os = "windows")]
    crate::win_bt::shutdown();
}

pub fn has_cached_discovery() -> bool {
    MERGED_CHOICES_CACHE
        .lock()
        .ok()
        .is_some_and(|g| g.is_some())
}

/// Returns last discovered Bluetooth & USB-managed choices without spawning any subprocesses.
pub fn cached_choices() -> Vec<DeviceChoice> {
    if let Ok(guard) = MERGED_CHOICES_CACHE.lock() {
        if let Some(ref choices) = *guard {
            return choices.clone();
        }
    }
    #[cfg(target_os = "macos")]
    {
        return BT_META_CACHE
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|c| c.choices.clone()))
            .unwrap_or_default();
    }
    #[cfg(target_os = "windows")]
    {
        return crate::win_bt::cached_choices();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Vec::new()
    }
}

fn format_hid_release(bcd: u16) -> String {
    if bcd == 0 {
        return "USB".into();
    }
    let major = (bcd >> 8) & 0xFF;
    let minor_hi = (bcd >> 4) & 0x0F;
    let minor_lo = bcd & 0x0F;
    if major <= 99 && minor_hi <= 9 && minor_lo <= 9 {
        let major_dec = ((major >> 4) * 10) + (major & 0x0F);
        format!("{major_dec}.{minor_hi}{minor_lo}")
    } else {
        format!("{:X}.{:02X}", bcd >> 8, bcd & 0xFF)
    }
}

/// Cross-platform read-only discovery of USB-wired Filco MINILA-R Convertible keyboards.
/// Inspects `HidApi` enumeration metadata only and never opens typing collections.
fn discover_usb_managed(api: Option<&HidApi>) -> Vec<BluetoothDevice> {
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

    let mut found = Vec::new();
    for info in api.device_list() {
        if matches!(info.bus_type(), BusType::Bluetooth) {
            continue;
        }
        #[cfg(target_os = "windows")]
        if crate::win_bt::is_bt_hid_path(&info.path().to_string_lossy()) {
            continue;
        }
        let product = info.product_string().unwrap_or("").trim();
        let manufacturer = info.manufacturer_string().unwrap_or("").trim();
        let vid = info.vendor_id();
        let pid = info.product_id();
        if !is_filco_minila_meta(vid, pid, product, manufacturer) {
            continue;
        }
        if found.iter().any(|d: &BluetoothDevice| d.id == "filco-minila-r") {
            continue;
        }
        let product_label = if product.is_empty() {
            "Filco MINILA-R".to_owned()
        } else {
            product.to_owned()
        };
        found.push(BluetoothDevice {
            id: "filco-minila-r".into(),
            name: "Filco MINILA-R".into(),
            profile: "filco-minila".into(),
            product: product_label,
            vid,
            pid,
            address: None,
            firmware: format_hid_release(info.release_number()),
            transport: "USB".into(),
            wireless: false,
            transport_detail: "USB HID".into(),
            nkro: Some(true),
            rate: Some(125),
            level: None,
            charging: false,
            fn_lock: None,
            host_channel: None,
            host_count: None,
        });
    }
    found
}

/// Merges USB-wired managed keyboards ahead of Bluetooth entries for the same device ID (`USB > 蓝牙`).
pub fn merge_managed_devices(
    usb_devices: Vec<BluetoothDevice>,
    bt_devices: Vec<BluetoothDevice>,
) -> Vec<BluetoothDevice> {
    let mut merged = usb_devices;
    for bt in bt_devices {
        if !merged.iter().any(|d| d.id == bt.id) {
            merged.push(bt);
        }
    }
    merged
}

/// Discovers connected macOS Bluetooth keyboards.
/// Reuses cached `system_profiler` metadata aggressively (60s foreground, 10 min background)
/// so background CPU stays near 0%, while reading fast `pmset -g accps` (~2ms) for live battery.
#[cfg(target_os = "macos")]
fn discover_bt_platform(
    api: Option<&HidApi>,
    force_refresh: bool,
    background: bool,
) -> Vec<BluetoothDevice> {
    let pmset = read_pmset_accps();
    let ttl = Duration::from_secs(if background {
        BT_CACHE_BG_TTL_SECS
    } else {
        BT_CACHE_FG_TTL_SECS
    });

    let (sp, refreshed) = {
        let guard = BT_META_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let pmset_changed = guard.as_ref().is_some_and(|c| c.last_pmset != pmset);
        let cache_usable = !force_refresh
            && !pmset_changed
            && guard
                .as_ref()
                .is_some_and(|c| c.fetched_at.elapsed() < ttl);

        if cache_usable {
            (
                guard
                    .as_ref()
                    .map(|c| c.sp_json.clone())
                    .unwrap_or_default(),
                false,
            )
        } else {
            drop(guard);
            let fresh = Command::new("system_profiler")
                .args(["SPBluetoothDataType", "-json"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            (fresh, true)
        }
    };
    if sp.is_empty() {
        return Vec::new();
    }
    let mut parsed = parse_sp_bluetooth_json(&sp, &pmset);
    // Enrich missing VID/PID (if any) from hidapi so macOS `hidutil` can match generic BT keyboards.
    if parsed.iter().any(|d| d.vid == 0 || d.pid == 0) {
        let owned;
        let api_opt = match api {
            Some(a) => Some(a),
            None => {
                owned = HidApi::new().ok();
                owned.as_ref()
            }
        };
        if let Some(api) = api_opt {
            for dev in &mut parsed {
                if dev.vid != 0 && dev.pid != 0 {
                    continue;
                }
                let target = dev.product.to_ascii_lowercase();
                if let Some(info) = api.device_list().find(|i| {
                    matches!(i.bus_type(), BusType::Bluetooth)
                        && i.vendor_id() != 0
                        && i.product_id() != 0
                        && i.product_string()
                            .is_some_and(|p| p.trim().to_ascii_lowercase() == target)
                }) {
                    dev.vid = info.vendor_id();
                    dev.pid = info.product_id();
                }
            }
        }
    }
    let choices: Vec<DeviceChoice> = parsed.iter().map(BluetoothDevice::choice).collect();
    if let Ok(mut guard) = BT_META_CACHE.lock() {
        if refreshed {
            *guard = Some(BtMetaCache {
                fetched_at: Instant::now(),
                sp_json: sp,
                last_pmset: pmset,
                choices,
            });
        } else if let Some(cache) = guard.as_mut() {
            cache.last_pmset = pmset;
            cache.choices = choices;
        }
    }
    parsed
}

#[cfg(target_os = "windows")]
fn discover_bt_platform(
    api: Option<&HidApi>,
    _force_refresh: bool,
    _background: bool,
) -> Vec<BluetoothDevice> {
    crate::win_bt::discover(api)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn discover_bt_platform(
    _api: Option<&HidApi>,
    _force_refresh: bool,
    _background: bool,
) -> Vec<BluetoothDevice> {
    Vec::new()
}

pub fn discover_with_api(
    api: Option<&HidApi>,
    force_refresh: bool,
    background: bool,
) -> Vec<BluetoothDevice> {
    let usb = discover_usb_managed(api);
    let bt = discover_bt_platform(api, force_refresh, background);
    let mut merged = merge_managed_devices(usb, bt);

    // Enrich Logitech K380 with cross-platform HID++ 2.0 hardware state (battery, firmware, Fn-Lock, Easy-Switch).
    for dev in &mut merged {
        if dev.profile == "logi-k380" {
            let vid = if dev.vid != 0 { dev.vid } else { logitech::LOGI_VID };
            let pid = if dev.pid != 0 { dev.pid } else { logitech::K380_PID };
            if let Some(hw) = logitech::query_hardware(api, vid, pid) {
                dev.vid = vid;
                dev.pid = pid;
                if let Some(fw) = hw.firmware {
                    dev.firmware = fw;
                }
                if hw.level.is_some() {
                    dev.level = hw.level;
                    dev.charging = hw.charging;
                }
                dev.fn_lock = hw.fn_lock;
                dev.host_channel = hw.host_channel;
                dev.host_count = hw.host_count;
            }
        }
    }

    if let Ok(mut cache) = MERGED_CHOICES_CACHE.lock() {
        *cache = Some(merged.iter().map(BluetoothDevice::choice).collect());
    }
    #[cfg(target_os = "windows")]
    crate::win_bt::sync_connected_devices(&merged);
    #[cfg(target_os = "macos")]
    macos_restore_reconnected(&merged);

    merged
}

#[cfg(test)]
#[allow(dead_code)]
pub fn discover(force_refresh: bool, background: bool) -> Vec<BluetoothDevice> {
    discover_with_api(None, force_refresh, background)
}

#[cfg(target_os = "macos")]
fn matching_json(vid: u16, pid: u16) -> String {
    format!(r#"{{"VendorID":{vid},"ProductID":{pid}}}"#)
}

#[cfg(target_os = "macos")]
fn hidutil_get(matching: &str, key: &str) -> Option<String> {
    let output = Command::new("hidutil")
        .args(["property", "--matching", matching, "--get", key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if stdout.lines().count() <= 1 {
        return None;
    }
    Some(stdout)
}

#[cfg(target_os = "macos")]
fn read_bt_config(
    _device_id: &str,
    vid: u16,
    pid: u16,
    background_only: bool,
) -> Option<BluetoothConfig> {
    if vid == 0 || pid == 0 {
        return None;
    }
    // Silent background battery polls skip spawning 4× `hidutil` subprocesses and reuse last known state.
    if background_only {
        return BT_CONFIG_CACHE
            .lock()
            .ok()
            .and_then(|g| g.as_ref()?.get(&(vid, pid)).copied());
    }
    let matching = matching_json(vid, pid);
    let map_out = hidutil_get(&matching, "UserKeyMapping")?;
    let km = parse_user_key_mapping(&map_out);
    let key_repeat_ms = hidutil_get(&matching, "HIDKeyRepeat")
        .and_then(|s| parse_hidutil_scalar(&s, "HIDKeyRepeat"))
        .map(ns_to_ms)
        .unwrap_or(83);
    let initial_repeat_ms = hidutil_get(&matching, "HIDInitialKeyRepeat")
        .and_then(|s| parse_hidutil_scalar(&s, "HIDInitialKeyRepeat"))
        .map(ns_to_ms)
        .unwrap_or(500);
    let caps_delay_ms = hidutil_get(&matching, "CapsLockDelayOverride")
        .and_then(|s| parse_hidutil_scalar(&s, "CapsLockDelayOverride"))
        .map(|v| v.min(500) as u16)
        .unwrap_or(0);

    let cfg = BluetoothConfig {
        mac: km.mac,
        win_lock: km.win_lock,
        swapped: km.swapped,
        caps_mode: km.caps_mode,
        esc_tilde: km.esc_tilde,
        bs_backslash: km.bs_backslash,
        key_repeat_ms,
        initial_repeat_ms,
        caps_delay_ms,
    };
    if let Ok(mut guard) = BT_CONFIG_CACHE.lock() {
        guard.get_or_insert_with(HashMap::new).insert((vid, pid), cfg);
    }
    Some(cfg)
}

#[cfg(target_os = "macos")]
fn write_bt_config_raw(
    device_id: &str,
    vid: u16,
    pid: u16,
    cfg: BluetoothConfig,
) -> Result<BluetoothConfig, String> {
    if vid == 0 || pid == 0 {
        return Err("无法定位此键盘的 VID/PID，不支持键位与手感配置。".into());
    }
    let km = KeyMapState {
        mac: cfg.mac,
        win_lock: cfg.win_lock,
        swapped: cfg.swapped,
        caps_mode: cfg.caps_mode,
        esc_tilde: cfg.esc_tilde,
        bs_backslash: cfg.bs_backslash,
    };
    let mapping: Vec<Value> = build_user_key_mapping(km)
        .into_iter()
        .map(|(src, dst)| {
            serde_json::json!({
                "HIDKeyboardModifierMappingSrc": src,
                "HIDKeyboardModifierMappingDst": dst,
            })
        })
        .collect();
    let payload = serde_json::json!({
        "UserKeyMapping": mapping,
        "HIDKeyRepeat": u64::from(cfg.key_repeat_ms) * 1_000_000,
        "HIDInitialKeyRepeat": u64::from(cfg.initial_repeat_ms) * 1_000_000,
        "CapsLockDelayOverride": u64::from(cfg.caps_delay_ms),
    })
    .to_string();
    let matching = matching_json(vid, pid);
    let output = Command::new("hidutil")
        .args(["property", "--matching", &matching, "--set", &payload])
        .output()
        .map_err(|e| format!("无法调用 macOS hidutil · {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("macOS 键盘配置写入失败 · {}", stderr.trim()));
    }
    read_bt_config(device_id, vid, pid, false)
        .ok_or_else(|| "配置已发送但未能回读确认，请检查键盘连接。".to_owned())
}

#[cfg(target_os = "macos")]
fn write_bt_config(
    device_id: &str,
    vid: u16,
    pid: u16,
    cfg: BluetoothConfig,
) -> Result<BluetoothConfig, String> {
    let applied = write_bt_config_raw(device_id, vid, pid, cfg)?;
    macos_save_config(device_id, applied);
    Ok(applied)
}

#[cfg(target_os = "windows")]
fn read_bt_config(
    device_id: &str,
    _vid: u16,
    _pid: u16,
    _background_only: bool,
) -> Option<BluetoothConfig> {
    crate::win_bt::read_bt_config(device_id)
}

#[cfg(target_os = "windows")]
fn write_bt_config(
    device_id: &str,
    _vid: u16,
    _pid: u16,
    cfg: BluetoothConfig,
) -> Result<BluetoothConfig, String> {
    crate::win_bt::write_bt_config(device_id, cfg)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn read_bt_config(
    _device_id: &str,
    _vid: u16,
    _pid: u16,
    _background_only: bool,
) -> Option<BluetoothConfig> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn write_bt_config(
    _device_id: &str,
    _vid: u16,
    _pid: u16,
    _cfg: BluetoothConfig,
) -> Result<BluetoothConfig, String> {
    Err("当前平台暂不支持系统级键位配置。".into())
}

fn validate_bt_config(cfg: &BluetoothConfig) -> Result<(), String> {
    if cfg.caps_mode > 3
        || !(15..=500).contains(&cfg.key_repeat_ms)
        || !(100..=1500).contains(&cfg.initial_repeat_ms)
        || cfg.caps_delay_ms > 500
    {
        return Err("不支持的蓝牙键盘参数范围。".into());
    }
    Ok(())
}

fn apply_bluetooth_change(
    current: BluetoothConfig,
    change: &Change,
) -> Result<BluetoothConfig, String> {
    let mut next = current;
    match *change {
        Change::Bluetooth { config, before } => {
            if current != before {
                return Err("键盘设置已在别处更改，请刷新后再试。".into());
            }
            validate_bt_config(&config)?;
            next = config;
        }
        Change::Mode { mac, before } => {
            if current.mac != before {
                return Err("键盘设置已在别处更改，请刷新后再试。".into());
            }
            next.mac = mac;
        }
        Change::Setting {
            field: Setting::WinLock,
            before,
            value,
        } => {
            if u16::from(current.win_lock) != before {
                return Err("键盘设置已在别处更改，请刷新后再试。".into());
            }
            if value > 1 {
                return Err("不支持的开关值。".into());
            }
            next.win_lock = value != 0;
        }
        Change::Setting {
            field: Setting::Swapped,
            before,
            value,
        } => {
            if u16::from(current.swapped) != before {
                return Err("键盘设置已在别处更改，请刷新后再试。".into());
            }
            if value > 1 {
                return Err("不支持的开关值。".into());
            }
            next.swapped = value != 0;
        }
        _ => return Err("当前连接模式下不支持修改该硬件项。".into()),
    }
    Ok(next)
}

impl BluetoothDevice {
    pub fn choice(&self) -> DeviceChoice {
        DeviceChoice {
            id: self.id.clone(),
            name: self.name.clone(),
            transport: self.transport.clone(),
            connected: true,
        }
    }

    pub fn snapshot(&self, request: Option<Request>, background: bool) -> Result<Snapshot, String> {
        #[cfg(target_os = "windows")]
        if !background {
            crate::win_bt::activate_device(&self.id);
        }

        let mut bt = read_bt_config(&self.id, self.vid, self.pid, background && request.is_none());
        let can_remap = bt.is_some();
        let mut fn_lock = self.fn_lock;
        let mut host_channel = self.host_channel;
        let host_count = self.host_count;

        if let Some(req) = request {
            if self.product != req.product {
                return Err("设备已变化，请刷新后再试。".into());
            }
            match req.change {
                Change::FnLock { enabled, before } => {
                    if fn_lock != Some(before) {
                        return Err("键盘设置已在别处更改，请刷新后再试。".into());
                    }
                    if enabled != before {
                        let vid = if self.vid != 0 { self.vid } else { logitech::LOGI_VID };
                        let pid = if self.pid != 0 { self.pid } else { logitech::K380_PID };
                        fn_lock = Some(logitech::set_fn_lock(vid, pid, enabled)?);
                    }
                }
                Change::HostChannel { channel, before } => {
                    if host_channel != Some(before) {
                        return Err("键盘通道已在别处更改，请刷新后再试。".into());
                    }
                    if channel != before {
                        let vid = if self.vid != 0 { self.vid } else { logitech::LOGI_VID };
                        let pid = if self.pid != 0 { self.pid } else { logitech::K380_PID };
                        logitech::set_host_channel(vid, pid, channel)?;
                        host_channel = Some(channel);
                    }
                }
                other => {
                    if !can_remap {
                        return Err("当前键盘不支持在系统侧修改配置。".into());
                    }
                    let current = bt.unwrap();
                    let next = apply_bluetooth_change(current, &other)?;
                    if next != current {
                        bt = Some(write_bt_config(&self.id, self.vid, self.pid, next)?);
                    }
                }
            }
        }

        let can_fn_lock = fn_lock.is_some();
        let can_host_switch = host_channel.is_some() && host_count.is_some_and(|c| c > 1);
        let capabilities = Capabilities {
            light: false,
            mode: can_remap,
            rate: false,
            sleep: false,
            nkro: false,
            low_latency: false,
            win_lock: can_remap,
            swapped: can_remap,
            logo_brightness: false,
            fn_lock: can_fn_lock,
            host_switch: can_host_switch,
        };

        let detail = match &self.address {
            Some(addr) => Some(format!("{} · {}", self.transport_detail, addr)),
            None => Some(self.transport_detail.clone()),
        };

        Ok(Snapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            profile: self.profile.clone(),
            product: self.product.clone(),
            firmware: self.firmware.clone(),
            transport: self.transport.clone(),
            wireless: self.wireless,
            writable: can_remap || can_fn_lock || can_host_switch,
            capabilities,
            level: self.level,
            code: if self.charging { 2 } else { 0 },
            mac: bt.map(|k| k.mac),
            light: None,
            bt,
            win_lock: bt.map(|k| k.win_lock),
            rate: self.rate,
            low_latency: None,
            sleep: None,
            nkro: self.nkro,
            swapped: bt.map(|k| k.swapped),
            logo_brightness: None,
            fn_lock,
            host_channel,
            host_count,
            detail,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pmset_battery_and_charging_flags() {
        let sample = "\
Now drawing from 'AC Power'
 -InternalBattery-0 (id=23658595)\t80%; AC attached; not charging present: true
 -LIFT (id=41817186)\t65%; 
 -ATK V75X-1 (id=41817187)\t56%; 
 -TestBoard (id=41817188)\t82%; charging; 
";
        assert_eq!(parse_pmset_battery(sample, "ATK V75X-1"), Some((56, false)));
        assert_eq!(parse_pmset_battery(sample, "TestBoard"), Some((82, true)));
        assert_eq!(parse_pmset_battery(sample, "MINILA-R Convertible"), None);
    }

    #[test]
    fn parses_hidutil_scalar_properties() {
        let sample = "RegistryID  Key                   Value\n100000c9c   HIDKeyRepeat   83333333\n";
        assert_eq!(
            parse_hidutil_scalar(sample, "HIDKeyRepeat").map(ns_to_ms),
            Some(83)
        );
        let null_sample = "RegistryID Key Value\n100000c9c HIDFKeyMode (null)\n";
        assert_eq!(parse_hidutil_scalar(null_sample, "HIDFKeyMode"), None);
    }

    #[test]
    fn parses_bluetooth_json_for_atk_and_filco() {
        let json = r#"{
          "SPBluetoothDataType": [{
            "device_connected": [
              {
                "ATK V75X-1": {
                  "device_address": "D1:02:77:5A:34:A5",
                  "device_minorType": "Keyboard",
                  "device_productID": "0x8276",
                  "device_services": "0x400020 < HID BLE >",
                  "device_vendorID": "0x245A"
                }
              },
              {
                "MINILA-R Convertible": {
                  "device_address": "20:73:10:01:05:CB",
                  "device_firmwareVersion": "1.1.11",
                  "device_minorType": "Keyboard",
                  "device_productID": "0x8502",
                  "device_services": "0x800020 < HID ACL >",
                  "device_vendorID": "0x0A5C"
                }
              },
              {
                "Designer Compact Keyboard": {
                  "device_address": "ED:95:41:E7:5B:57",
                  "device_batteryLevelMain": "100 %",
                  "device_firmwareVersion": "1.38",
                  "device_minorType": "Keyboard",
                  "device_productID": "0x0832",
                  "device_services": "0x400020 < HID BLE >",
                  "device_vendorID": "0x045E"
                }
              },
              {
                "Keyboard K380": {
                  "device_address": "F4:73:35:0B:A3:C6",
                  "device_minorType": "Keyboard",
                  "device_productID": "0xB342",
                  "device_services": "0x800020 < HID ACL >",
                  "device_vendorID": "0x046D"
                }
              }
            ]
          }]
        }"#;
        let pmset = " -ATK V75X-1 (id=41817187)\t56%; \n";
        let list = parse_sp_bluetooth_json(json, pmset);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].profile, "v75x-bt");
        assert_eq!(list[0].level, Some(56));
        assert_eq!(list[1].profile, "filco-minila");
        assert_eq!(list[1].firmware, "1.1.11");
        assert_eq!(list[2].id, "ms-designer-compact");
        assert_eq!(list[2].profile, "ms-designer-compact");
        assert_eq!(list[2].level, Some(100));
        assert_eq!(list[2].firmware, "1.38");
        assert_eq!(list[3].id, "logi-k380");
        assert_eq!(list[3].profile, "logi-k380");

        // Verify JSON deserialization for K380 hardware change variants matches frontend payloads.
        let fn_chg: Change =
            serde_json::from_str(r#"{"kind":"fnlock","enabled":true,"before":false}"#).unwrap();
        assert!(matches!(fn_chg, Change::FnLock { enabled: true, before: false }));
        let host_chg: Change =
            serde_json::from_str(r#"{"kind":"hostchannel","channel":2,"before":1}"#).unwrap();
        assert!(matches!(host_chg, Change::HostChannel { channel: 2, before: 1 }));
    }

    #[test]
    fn user_key_mapping_round_trips_all_128_combinations() {
        for mac in [false, true] {
            for win_lock in [false, true] {
                for swapped in [false, true] {
                    for caps_mode in 0..=3 {
                        for esc_tilde in [false, true] {
                            for bs_backslash in [false, true] {
                                let state = KeyMapState {
                                    mac,
                                    win_lock,
                                    swapped,
                                    caps_mode,
                                    esc_tilde,
                                    bs_backslash,
                                };
                                let pairs = build_user_key_mapping(state);
                                let mut plist = String::from(
                                    "RegistryID Key Value\n100022947 UserKeyMapping (\n",
                                );
                                for (src, dst) in pairs {
                                    plist.push_str(&format!(
                                        " {{\n HIDKeyboardModifierMappingDst = {dst};\n HIDKeyboardModifierMappingSrc = {src};\n }},\n"
                                    ));
                                }
                                plist.push_str(")\n");
                                assert_eq!(parse_user_key_mapping(&plist), state);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bluetooth_change_validates_ranges_and_stale_state() {
        let base = BluetoothConfig {
            mac: false,
            win_lock: false,
            swapped: false,
            caps_mode: 0,
            esc_tilde: false,
            bs_backslash: false,
            key_repeat_ms: 83,
            initial_repeat_ms: 500,
            caps_delay_ms: 0,
        };
        let valid_next = BluetoothConfig {
            mac: true,
            caps_mode: 1,
            esc_tilde: true,
            bs_backslash: true,
            key_repeat_ms: 33,
            initial_repeat_ms: 225,
            caps_delay_ms: 0,
            ..base
        };
        assert_eq!(
            apply_bluetooth_change(
                base,
                &Change::Bluetooth {
                    config: valid_next,
                    before: base,
                }
            )
            .unwrap(),
            valid_next
        );
        // Reject out-of-range caps_mode or repeat speed
        assert!(apply_bluetooth_change(
            base,
            &Change::Bluetooth {
                config: BluetoothConfig {
                    caps_mode: 9,
                    ..base
                },
                before: base,
            }
        )
        .is_err());
        assert!(apply_bluetooth_change(
            base,
            &Change::Bluetooth {
                config: BluetoothConfig {
                    key_repeat_ms: 5,
                    ..base
                },
                before: base,
            }
        )
        .is_err());
        // Reject stale before
        assert!(apply_bluetooth_change(
            base,
            &Change::Bluetooth {
                config: valid_next,
                before: valid_next,
            }
        )
        .is_err());
    }

    #[test]
    fn recognizes_filco_minila_usb_and_prefers_usb_over_bluetooth() {
        assert!(is_filco_minila_meta(0x04d9, 0x1818, "MINILA-R Convertible", ""));
        assert!(is_filco_minila_meta(0x04d9, 0x1818, "USB Keyboard", "DIATEC"));
        assert!(!is_filco_minila_meta(0x04d9, 0x1818, "USB Keyboard", "Holtek"));

        let usb_filco = BluetoothDevice {
            id: "filco-minila-r".into(),
            name: "Filco MINILA-R".into(),
            profile: "filco-minila".into(),
            product: "MINILA-R Convertible".into(),
            vid: 0x04d9,
            pid: 0x1818,
            address: None,
            firmware: "1.11".into(),
            transport: "USB".into(),
            wireless: false,
            transport_detail: "USB HID".into(),
            nkro: Some(true),
            rate: Some(125),
            level: None,
            charging: false,
            fn_lock: None,
            host_channel: None,
            host_count: None,
        };
        let bt_filco = BluetoothDevice {
            transport: "蓝牙".into(),
            wireless: true,
            transport_detail: "BT ACL".into(),
            ..usb_filco.clone()
        };
        let bt_atk = BluetoothDevice {
            id: "atk-v75x".into(),
            name: "ATK V75X".into(),
            profile: "v75x-bt".into(),
            product: "ATK V75X-1".into(),
            vid: 0x245a,
            pid: 0x8276,
            address: Some("D1:02:77:5A:34:A5".into()),
            firmware: "BLE".into(),
            transport: "蓝牙".into(),
            wireless: true,
            transport_detail: "BLE".into(),
            nkro: Some(true),
            rate: Some(125),
            level: Some(72),
            charging: false,
            fn_lock: None,
            host_channel: None,
            host_count: None,
        };
        let merged = merge_managed_devices(vec![usb_filco], vec![bt_filco, bt_atk]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "filco-minila-r");
        assert_eq!(merged[0].transport, "USB");
        assert!(!merged[0].wireless);
        assert_eq!(merged[1].id, "atk-v75x");
        assert_eq!(merged[1].transport, "蓝牙");
    }
}
