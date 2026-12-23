//! Bluetooth keyboard discovery, live battery telemetry, and macOS per-device
//! `hidutil` key-mapping controls for ATK V75X (BLE), Filco MINILA-R, and other BT keyboards.
use crate::keyboard::{Capabilities, Change, DeviceChoice, Request, Setting, Snapshot};
#[cfg(any(target_os = "macos", test))]
use serde_json::Value;

#[cfg(target_os = "macos")]
use std::{
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct BluetoothDevice {
    pub id: String,
    pub name: String,
    pub product: String,
    pub vid: u16,
    pub pid: u16,
    pub address: Option<String>,
    pub firmware: String,
    pub transport_detail: String,
    pub nkro: Option<bool>,
    pub rate: Option<u16>,
    pub level: Option<u8>,
    pub charging: bool,
}

#[cfg(any(target_os = "macos", test))]
const USAGE_NONE: u64 = 0x7_0000_0000;
#[cfg(any(target_os = "macos", test))]
const USAGE_LALT: u64 = 0x7_0000_00E2;
#[cfg(any(target_os = "macos", test))]
const USAGE_LGUI: u64 = 0x7_0000_00E3;
#[cfg(any(target_os = "macos", test))]
const USAGE_RALT: u64 = 0x7_0000_00E6;
#[cfg(any(target_os = "macos", test))]
const USAGE_RGUI: u64 = 0x7_0000_00E7;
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
const BT_CACHE_TTL_SECS: u64 = 15;

#[cfg(any(target_os = "macos", test))]
pub fn is_atk_v75x_name(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    ["v75x", "vxe75", "atkv75", "vgnvxe"]
        .iter()
        .any(|needle| normalized.contains(needle))
}

#[cfg(any(target_os = "macos", test))]
pub fn is_filco_minila(vid: u16, pid: u16, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (vid == 0x0a5c && pid == 0x8502) || lower.contains("minila") || lower.contains("filco")
}

#[cfg(any(target_os = "macos", test))]
pub fn canonical_device(vid: u16, pid: u16, raw_name: &str) -> (String, String) {
    let trimmed = raw_name.trim();
    if is_atk_v75x_name(trimmed) || (vid == 0x245a && pid == 0x8276) {
        return ("atk-v75x".into(), "ATK V75X".into());
    }
    if is_filco_minila(vid, pid, trimmed) {
        return ("filco-minila-r".into(), "Filco MINILA-R".into());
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
        format!("蓝牙键盘 ({vid:04X}:{pid:04X})")
    } else {
        trimmed.to_owned()
    };
    (id, name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMapState {
    pub mac: bool,
    pub win_lock: bool,
    pub swapped: bool,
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
    KeyMapState {
        mac: has(USAGE_LALT, USAGE_LGUI),
        win_lock: has(USAGE_LGUI, USAGE_NONE) || has(USAGE_LGUI, 0),
        swapped: has(USAGE_W, USAGE_UP) && has(USAGE_A, USAGE_LEFT),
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
                {
                    continue;
                }

                let (id, name) = canonical_device(vid, pid, product_name);
                if devices.iter().any(|d: &BluetoothDevice| d.id == id) {
                    continue;
                }

                let services = info
                    .get("device_services")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_ble = services.contains("BLE");
                let transport_detail = if is_ble { "BLE" } else { "蓝牙 ACL" }.to_owned();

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

                // Verified HID descriptor capabilities on real hardware:
                // ATK V75X BLE exposes 120-bit NKRO bitmap (Report 6) at 8000us (125Hz);
                // Filco MINILA-R exposes 6KRO (Report 1) at 8000us (125Hz).
                let nkro = match id.as_str() {
                    "atk-v75x" => Some(true),
                    "filco-minila-r" => Some(false),
                    _ => None,
                };
                let (level, charging) = parse_pmset_battery(pmset_output, product_name)
                    .map(|(lvl, chg)| (Some(lvl), chg))
                    .unwrap_or((None, false));

                devices.push(BluetoothDevice {
                    id,
                    name,
                    product: product_name.trim().to_owned(),
                    vid,
                    pid,
                    address,
                    firmware,
                    transport_detail,
                    nkro,
                    rate: Some(125),
                    level,
                    charging,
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

/// Discovers connected macOS Bluetooth keyboards.
/// Caches slow `system_profiler` device metadata briefly so setting toggles remain instant,
/// while always reading fresh battery state from fast `pmset -g accps`.
#[cfg(target_os = "macos")]
pub fn discover(force_refresh: bool) -> Vec<BluetoothDevice> {
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let sp = {
        let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let valid = !force_refresh
            && guard
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(BT_CACHE_TTL_SECS));
        if valid {
            guard.as_ref().map(|(_, json)| json.clone()).unwrap_or_default()
        } else {
            let fresh = Command::new("system_profiler")
                .args(["SPBluetoothDataType", "-json"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            if !fresh.is_empty() {
                *guard = Some((Instant::now(), fresh.clone()));
            }
            fresh
        }
    };
    if sp.is_empty() {
        return Vec::new();
    }
    let pmset = read_pmset_accps();
    parse_sp_bluetooth_json(&sp, &pmset)
}

#[cfg(not(target_os = "macos"))]
pub fn discover(_force_refresh: bool) -> Vec<BluetoothDevice> {
    Vec::new()
}

#[cfg(target_os = "macos")]
fn matching_json(vid: u16, pid: u16) -> String {
    format!(r#"{{"VendorID":{vid},"ProductID":{pid}}}"#)
}

#[cfg(target_os = "macos")]
fn read_key_mapping(vid: u16, pid: u16) -> Option<KeyMapState> {
    if vid == 0 || pid == 0 {
        return None;
    }
    let output = Command::new("hidutil")
        .args([
            "property",
            "--matching",
            &matching_json(vid, pid),
            "--get",
            "UserKeyMapping",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.lines().count() <= 1 {
        return None;
    }
    Some(parse_user_key_mapping(&stdout))
}

#[cfg(target_os = "macos")]
fn write_key_mapping(vid: u16, pid: u16, state: KeyMapState) -> Result<KeyMapState, String> {
    if vid == 0 || pid == 0 {
        return Err("无法定位此蓝牙键盘的 VID/PID，不支持键位映射。".into());
    }
    let mapping: Vec<Value> = build_user_key_mapping(state)
        .into_iter()
        .map(|(src, dst)| {
            serde_json::json!({
                "HIDKeyboardModifierMappingSrc": src,
                "HIDKeyboardModifierMappingDst": dst,
            })
        })
        .collect();
    let payload = serde_json::json!({ "UserKeyMapping": mapping }).to_string();
    let output = Command::new("hidutil")
        .args([
            "property",
            "--matching",
            &matching_json(vid, pid),
            "--set",
            &payload,
        ])
        .output()
        .map_err(|e| format!("无法调用 macOS hidutil · {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("macOS 键位写入失败 · {}", stderr.trim()));
    }
    let readback = read_key_mapping(vid, pid)
        .ok_or_else(|| "键位已发送但未能回读确认，请检查蓝牙连接。".to_owned())?;
    if readback != state {
        return Err("macOS 键位回读不一致，请刷新检查。".into());
    }
    Ok(readback)
}

#[cfg(not(target_os = "macos"))]
fn read_key_mapping(_vid: u16, _pid: u16) -> Option<KeyMapState> {
    None
}

#[cfg(not(target_os = "macos"))]
fn write_key_mapping(_vid: u16, _pid: u16, _state: KeyMapState) -> Result<KeyMapState, String> {
    Err("当前平台暂不支持蓝牙键位映射。".into())
}

fn apply_bluetooth_change(current: KeyMapState, change: &Change) -> Result<KeyMapState, String> {
    let mut next = current;
    match *change {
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
        _ => return Err("蓝牙模式下固件不支持修改该硬件项，请切至 USB 或 2.4G。".into()),
    }
    Ok(next)
}

impl BluetoothDevice {
    pub fn choice(&self) -> DeviceChoice {
        DeviceChoice {
            id: self.id.clone(),
            name: self.name.clone(),
            transport: "蓝牙".into(),
            connected: true,
        }
    }

    pub fn snapshot(&self, request: Option<Request>) -> Result<Snapshot, String> {
        let mut keymap = read_key_mapping(self.vid, self.pid);
        let can_remap = keymap.is_some();

        if let Some(req) = request {
            if !can_remap {
                return Err("当前蓝牙键盘不支持在系统侧修改键位。".into());
            }
            if self.product != req.product {
                return Err("设备已变化，请刷新后再试。".into());
            }
            let current = keymap.unwrap();
            let next = apply_bluetooth_change(current, &req.change)?;
            if next != current {
                keymap = Some(write_key_mapping(self.vid, self.pid, next)?);
            }
        }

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
        };

        let detail = match &self.address {
            Some(addr) => Some(format!("{} · {}", self.transport_detail, addr)),
            None => Some(self.transport_detail.clone()),
        };

        Ok(Snapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            product: self.product.clone(),
            firmware: self.firmware.clone(),
            transport: "蓝牙".into(),
            wireless: true,
            writable: can_remap,
            capabilities,
            level: self.level,
            code: if self.charging { 2 } else { 0 },
            mac: keymap.map(|k| k.mac),
            light: None,
            win_lock: keymap.map(|k| k.win_lock),
            rate: self.rate,
            low_latency: None,
            sleep: None,
            nkro: self.nkro,
            swapped: keymap.map(|k| k.swapped),
            logo_brightness: None,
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
                "LIFT": {
                  "device_minorType": "Mouse",
                  "device_productID": "0xB031",
                  "device_vendorID": "0x046D"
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
              }
            ]
          }]
        }"#;
        let pmset = " -ATK V75X-1 (id=41817187)\t56%; \n";
        let list = parse_sp_bluetooth_json(json, pmset);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "atk-v75x");
        assert_eq!(list[0].name, "ATK V75X");
        assert_eq!(list[0].level, Some(56));
        assert_eq!(list[0].firmware, "BLE");
        assert_eq!(list[0].nkro, Some(true));
        assert_eq!(list[1].id, "filco-minila-r");
        assert_eq!(list[1].name, "Filco MINILA-R");
        assert_eq!(list[1].level, None);
        assert_eq!(list[1].firmware, "1.1.11");
        assert_eq!(list[1].nkro, Some(false));
    }

    #[test]
    fn user_key_mapping_round_trips_all_combinations() {
        for mac in [false, true] {
            for win_lock in [false, true] {
                for swapped in [false, true] {
                    let state = KeyMapState {
                        mac,
                        win_lock,
                        swapped,
                    };
                    let pairs = build_user_key_mapping(state);
                    let mut plist =
                        String::from("RegistryID Key Value\n100022947 UserKeyMapping (\n");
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

    #[test]
    fn bluetooth_change_rejects_stale_and_hardware_only_fields() {
        let base = KeyMapState {
            mac: false,
            win_lock: false,
            swapped: false,
        };
        assert!(apply_bluetooth_change(
            base,
            &Change::Mode {
                mac: true,
                before: true,
            }
        )
        .is_err());
        assert!(apply_bluetooth_change(
            base,
            &Change::Setting {
                field: Setting::Rate,
                before: 125,
                value: 1000,
            }
        )
        .is_err());
        let updated = apply_bluetooth_change(
            base,
            &Change::Setting {
                field: Setting::WinLock,
                before: 0,
                value: 1,
            },
        )
        .unwrap();
        assert!(updated.win_lock);
    }
}
