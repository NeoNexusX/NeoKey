//! Cross-platform Logitech HID++ 2.0 protocol client (macOS & Windows via `hidapi`)
//! for Bluetooth Logitech K380 (`046D:B342`): hardware Fn-Lock (`0x40A2` / `0x40A3` / `0x40A0`),
//! hardware battery telemetry (`0x1000` / `0x1004`), firmware version (`0x0003`),
//! and Easy-Switch host channel query/switching (`0x1814`).
//!
//! Strictly opens ONLY vendor HID++ collections (`usage_page == 0xFF00`) and never opens
//! typing (`0x01:0x06`) or consumer-control (`0x0C:0x01`) collections.
use hidapi::{HidApi, HidDevice};
use std::time::{Duration, Instant};

pub const LOGI_VID: u16 = 0x046D;
pub const K380_PID: u16 = 0xB342;

const HIDPP_USAGE_PAGE: u16 = 0xFF00;
const REPORT_SHORT: u8 = 0x10;
const REPORT_LONG: u8 = 0x11;
const SHORT_LEN: usize = 7;
const LONG_LEN: usize = 20;
const DEV_IDX_DIRECT: u8 = 0xFF;
const SW_ID: u8 = 0x0A;

const FEAT_FW_VERSION: u16 = 0x0003;
const FEAT_BATTERY_STATUS: u16 = 0x1000;
const FEAT_UNIFIED_BATTERY: u16 = 0x1004;
const FEAT_CHANGE_HOST: u16 = 0x1814;
const FEAT_FN_INVERSION_LEGACY: u16 = 0x40A0;
const FEAT_FN_INVERSION_NEW: u16 = 0x40A2;
const FEAT_FN_INVERSION_MULTI: u16 = 0x40A3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogiHardwareState {
    pub firmware: Option<String>,
    pub level: Option<u8>,
    pub charging: bool,
    /// `Some(true)` = standard F1–F12 primary (Fn-Lock ON); `Some(false)` = media keys primary.
    pub fn_lock: Option<bool>,
    /// Active Easy-Switch channel (1-indexed: 1..=host_count).
    pub host_channel: Option<u8>,
    /// Total Easy-Switch host slots (typically 3 on K380).
    pub host_count: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnFeatureKind {
    Global(u8),    // 0x40A2 or 0x40A0
    MultiHost(u8), // 0x40A3
}

pub fn build_hidpp_request(
    long: bool,
    feat_idx: u8,
    func_id: u8,
    params: &[u8],
) -> Vec<u8> {
    let len = if long { LONG_LEN } else { SHORT_LEN };
    let mut pkt = vec![0u8; len];
    pkt[0] = if long { REPORT_LONG } else { REPORT_SHORT };
    pkt[1] = DEV_IDX_DIRECT;
    pkt[2] = feat_idx;
    pkt[3] = ((func_id & 0x0F) << 4) | (SW_ID & 0x0F);
    let max_params = len - 4;
    let copy_len = params.len().min(max_params);
    pkt[4..4 + copy_len].copy_from_slice(&params[..copy_len]);
    pkt
}

pub fn is_hidpp_error(reply: &[u8], feat_idx: u8, func_id: u8) -> bool {
    if reply.len() < 6 {
        return false;
    }
    let expected_fn = ((func_id & 0x0F) << 4) | (SW_ID & 0x0F);
    // HID++ 2.0 error: [0x10|0x11, dev_idx, 0xFF, orig_feat_idx, orig_fn_sw, err_code]
    reply[2] == 0xFF && reply[3] == feat_idx && reply[4] == expected_fn
}

pub fn matches_hidpp_reply(reply: &[u8], feat_idx: u8, func_id: u8) -> bool {
    if reply.len() < SHORT_LEN {
        return false;
    }
    if reply[0] != REPORT_SHORT && reply[0] != REPORT_LONG {
        return false;
    }
    if reply[1] != DEV_IDX_DIRECT {
        return false;
    }
    let expected_fn = ((func_id & 0x0F) << 4) | (SW_ID & 0x0F);
    reply[2] == feat_idx && reply[3] == expected_fn
}

/// Parses `0x1000` (`BATTERY_STATUS`, fn 0) response -> `(percent, charging)`.
pub fn parse_battery_1000(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 7 {
        return None;
    }
    let level = reply[4];
    let status = reply[6];
    // status 5 = invalid battery, 6 = thermal error
    if level > 100 || matches!(status, 5 | 6) {
        return None;
    }
    // 1 = recharging, 2 = almost full, 4 = slow recharge
    let charging = matches!(status, 1 | 2 | 4);
    Some((level, charging))
}

/// Parses `0x1004` (`UNIFIED_BATTERY`, fn 1 `get_status`) response -> `(percent, charging)`.
pub fn parse_battery_1004(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 7 {
        return None;
    }
    let level = reply[4];
    let status = reply[6];
    if level > 100 || status >= 4 {
        return None;
    }
    let charging = matches!(status, 1 | 2);
    Some((level, charging))
}

/// Parses `0x0003` (`DEVICE_FW_VERSION`, fn 1 `getFwInfo`) response for application firmware (type 0).
pub fn parse_fw_info(reply: &[u8]) -> Option<String> {
    if reply.len() < 10 {
        return None;
    }
    let entity_type = reply[4] & 0x0F;
    if entity_type != 0 {
        return None;
    }
    let prefix: String = reply[5..8]
        .iter()
        .copied()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(char::from)
        .collect();
    let major = reply[8];
    let minor = reply[9];
    if major == 0 && minor == 0 {
        return None;
    }
    let ver = if prefix.is_empty() {
        format!("{major:02X}.{minor:02X}")
    } else {
        format!("{prefix} {major:02X}.{minor:02X}")
    };
    Some(ver.chars().take(16).collect())
}

/// Parses Fn-inversion response for `0x40A2`/`0x40A0` (byte 4) or `0x40A3` (byte 5).
/// Wire `0x00` = standard F1–F12 (`fn_lock = true`); wire `0x01` = media keys (`fn_lock = false`).
pub fn parse_fn_lock(kind: FnFeatureKind, reply: &[u8]) -> Option<bool> {
    let raw = match kind {
        FnFeatureKind::Global(_) => *reply.get(4)?,
        FnFeatureKind::MultiHost(_) => *reply.get(5)?,
    };
    match raw {
        0x00 => Some(true),
        0x01 => Some(false),
        _ => None,
    }
}

/// Parses `0x1814` (`CHANGE_HOST`, fn 0 `getHostInfo`) -> `(current_1_based, host_count)`.
pub fn parse_host_info(reply: &[u8]) -> Option<(u8, u8)> {
    if reply.len() < 7 {
        return None;
    }
    let count = reply[5];
    let current = reply[6];
    if count == 0 || count > 6 || current >= count {
        return None;
    }
    Some((current + 1, count))
}

struct HidppConn {
    handle: HidDevice,
    long: bool,
}

impl HidppConn {
    fn open(api: &HidApi, vid: u16, pid: u16) -> Option<Self> {
        // Collect candidate vendor HID++ collections (`usage_page == 0xFF00`).
        // Prefer usage 0x0002 (20-byte Long) so 0x0003 firmware replies fit cleanly,
        // falling back to usage 0x0001 (7-byte Short) or any 0xFF00 collection.
        let mut candidates: Vec<_> = api
            .device_list()
            .filter(|d| {
                d.vendor_id() == vid
                    && d.product_id() == pid
                    && d.usage_page() == HIDPP_USAGE_PAGE
            })
            .collect();

        candidates.sort_by_key(|d| match d.usage() {
            0x0002 => 0u8,
            0x0001 => 1u8,
            _ => 2u8,
        });

        for info in candidates {
            let prefer_long = info.usage() != 0x0001;
            if let Ok(handle) = info.open_device(api) {
                return Some(Self {
                    handle,
                    long: prefer_long,
                });
            }
        }
        None
    }

    fn call(&mut self, feat_idx: u8, func_id: u8, params: &[u8]) -> Option<Vec<u8>> {
        let req = build_hidpp_request(self.long, feat_idx, func_id, params);
        if self.handle.write(&req).is_err() {
            // If writing a Long report failed on a Short-only collection, retry once as Short.
            if self.long && params.len() <= 3 {
                let short_req = build_hidpp_request(false, feat_idx, func_id, params);
                self.handle.write(&short_req).ok()?;
                self.long = false;
            } else {
                return None;
            }
        }
        let begin = Instant::now();
        let mut buf = [0u8; 32];
        while let Some(left) = Duration::from_millis(450).checked_sub(begin.elapsed()) {
            let n = self
                .handle
                .read_timeout(&mut buf, left.as_millis().max(1) as i32)
                .ok()?;
            if n == 0 {
                break;
            }
            let slice = &buf[..n];
            if is_hidpp_error(slice, feat_idx, func_id) {
                return None;
            }
            if matches_hidpp_reply(slice, feat_idx, func_id) {
                return Some(slice.to_vec());
            }
        }
        None
    }

    fn resolve_feature(&mut self, feature_id: u16) -> Option<u8> {
        let reply = self.call(0x00, 0x00, &[(feature_id >> 8) as u8, (feature_id & 0xFF) as u8])?;
        let idx = *reply.get(4)?;
        if idx == 0 { None } else { Some(idx) }
    }

    fn resolve_fn_feature(&mut self) -> Option<FnFeatureKind> {
        if let Some(idx) = self.resolve_feature(FEAT_FN_INVERSION_NEW) {
            return Some(FnFeatureKind::Global(idx));
        }
        if let Some(idx) = self.resolve_feature(FEAT_FN_INVERSION_MULTI) {
            return Some(FnFeatureKind::MultiHost(idx));
        }
        if let Some(idx) = self.resolve_feature(FEAT_FN_INVERSION_LEGACY) {
            return Some(FnFeatureKind::Global(idx));
        }
        None
    }

    fn read_firmware(&mut self) -> Option<String> {
        let feat = self.resolve_feature(FEAT_FW_VERSION)?;
        let count = *self.call(feat, 0x00, &[])?.get(4)?;
        for entity in 0..count.min(4) {
            if let Some(reply) = self.call(feat, 0x01, &[entity]) {
                if let Some(fw) = parse_fw_info(&reply) {
                    return Some(fw);
                }
            }
        }
        None
    }

    fn read_battery(&mut self) -> Option<(u8, bool)> {
        if let Some(feat) = self.resolve_feature(FEAT_BATTERY_STATUS) {
            if let Some(reply) = self.call(feat, 0x00, &[]) {
                if let Some(res) = parse_battery_1000(&reply) {
                    return Some(res);
                }
            }
        }
        if let Some(feat) = self.resolve_feature(FEAT_UNIFIED_BATTERY) {
            if let Some(reply) = self.call(feat, 0x01, &[]) {
                if let Some(res) = parse_battery_1004(&reply) {
                    return Some(res);
                }
            }
        }
        None
    }

    fn read_fn_lock(&mut self) -> Option<bool> {
        let kind = self.resolve_fn_feature()?;
        let reply = match kind {
            FnFeatureKind::Global(idx) => self.call(idx, 0x00, &[])?,
            FnFeatureKind::MultiHost(idx) => self.call(idx, 0x00, &[0xFF])?,
        };
        parse_fn_lock(kind, &reply)
    }

    fn write_fn_lock(&mut self, enabled: bool) -> Result<bool, String> {
        let kind = self
            .resolve_fn_feature()
            .ok_or_else(|| "键盘未开放 Fn 锁 HID++ 通道。".to_owned())?;
        let wire = if enabled { 0x00 } else { 0x01 };
        let reply = match kind {
            FnFeatureKind::Global(idx) => self.call(idx, 0x01, &[wire]),
            FnFeatureKind::MultiHost(idx) => self.call(idx, 0x01, &[0xFF, wire]),
        }
        .ok_or_else(|| "写入 Fn 锁失败，请按键唤醒键盘后重试。".to_owned())?;

        Ok(parse_fn_lock(kind, &reply).unwrap_or(enabled))
    }

    fn read_host_info(&mut self) -> Option<(u8, u8)> {
        let feat = self.resolve_feature(FEAT_CHANGE_HOST)?;
        let reply = self.call(feat, 0x00, &[])?;
        parse_host_info(&reply)
    }

    fn write_host_channel(&mut self, channel_1_based: u8) -> Result<(), String> {
        let feat = self
            .resolve_feature(FEAT_CHANGE_HOST)
            .ok_or_else(|| "键盘未开放 Easy-Switch 通道切换接口。".to_owned())?;
        let (_, count) = self
            .read_host_info()
            .unwrap_or((1, 3));
        if channel_1_based == 0 || channel_1_based > count {
            return Err("不支持的蓝牙主机通道号。".into());
        }
        let target = channel_1_based - 1;
        let req = build_hidpp_request(self.long, feat, 0x01, &[target]);
        self.handle
            .write(&req)
            .map_err(|e| format!("切换蓝牙主机通道失败 · {e}"))?;
        Ok(())
    }
}

/// Strictly read-only query of Logitech HID++ 2.0 hardware state (battery, firmware, Fn-Lock, Easy-Switch host).
pub fn query_hardware(api: Option<&HidApi>, vid: u16, pid: u16) -> Option<LogiHardwareState> {
    if vid != LOGI_VID || pid == 0 {
        return None;
    }
    let owned;
    let api = match api {
        Some(a) => a,
        None => {
            owned = HidApi::new().ok()?;
            &owned
        }
    };
    let mut conn = HidppConn::open(api, vid, pid)?;
    let (level, charging) = conn
        .read_battery()
        .map(|(l, c)| (Some(l), c))
        .unwrap_or((None, false));
    let firmware = conn.read_firmware();
    let fn_lock = conn.read_fn_lock();
    let (host_channel, host_count) = conn
        .read_host_info()
        .map(|(cur, cnt)| (Some(cur), Some(cnt)))
        .unwrap_or((None, None));

    Some(LogiHardwareState {
        firmware,
        level,
        charging,
        fn_lock,
        host_channel,
        host_count,
    })
}

pub fn set_fn_lock(vid: u16, pid: u16, enabled: bool) -> Result<bool, String> {
    let api = HidApi::new().map_err(|e| format!("无法初始化 HID 接口 · {e}"))?;
    let mut conn = HidppConn::open(&api, vid, pid)
        .ok_or_else(|| "无法连接罗技 HID++ 通道，请确认键盘已唤醒。".to_owned())?;
    conn.write_fn_lock(enabled)
}

pub fn set_host_channel(vid: u16, pid: u16, channel: u8) -> Result<(), String> {
    let api = HidApi::new().map_err(|e| format!("无法初始化 HID 接口 · {e}"))?;
    let mut conn = HidppConn::open(&api, vid, pid)
        .ok_or_else(|| "无法连接罗技 HID++ 通道，请确认键盘已唤醒。".to_owned())?;
    conn.write_host_channel(channel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_matches_short_and_long_hidpp_frames() {
        let short_req = build_hidpp_request(false, 0x0B, 0x01, &[0x00]);
        assert_eq!(short_req, vec![0x10, 0xFF, 0x0B, 0x1A, 0x00, 0x00, 0x00]);

        let long_req = build_hidpp_request(true, 0x00, 0x00, &[0x40, 0xA2]);
        assert_eq!(long_req.len(), 20);
        assert_eq!(&long_req[..6], &[0x11, 0xFF, 0x00, 0x0A, 0x40, 0xA2]);

        let ok_reply = [0x10, 0xFF, 0x0B, 0x1A, 0x00, 0x00, 0x00];
        assert!(matches_hidpp_reply(&ok_reply, 0x0B, 0x01));
        assert!(!is_hidpp_error(&ok_reply, 0x0B, 0x01));

        let err_reply = [0x10, 0xFF, 0xFF, 0x0B, 0x1A, 0x02, 0x00];
        assert!(is_hidpp_error(&err_reply, 0x0B, 0x01));
        assert!(!matches_hidpp_reply(&err_reply, 0x0B, 0x01));
    }

    #[test]
    fn parses_k380_battery_firmware_fn_lock_and_host_info() {
        // 0x1000 BatteryStatus: 75%, discharging
        assert_eq!(
            parse_battery_1000(&[0x10, 0xFF, 0x05, 0x0A, 75, 50, 0]),
            Some((75, false))
        );
        // 0x1000 BatteryStatus: 80%, charging
        assert_eq!(
            parse_battery_1000(&[0x10, 0xFF, 0x05, 0x0A, 80, 50, 1]),
            Some((80, true))
        );
        // Invalid battery status rejected
        assert_eq!(
            parse_battery_1000(&[0x10, 0xFF, 0x05, 0x0A, 100, 0, 5]),
            None
        );

        // 0x1004 UnifiedBattery: 92%, discharging
        assert_eq!(
            parse_battery_1004(&[0x11, 0xFF, 0x06, 0x1A, 92, 0x04, 0]),
            Some((92, false))
        );

        // 0x0003 FirmwareInfo: entity type 0, prefix "RKB", version 42.00
        let fw_reply = [
            0x11, 0xFF, 0x02, 0x1A, 0x00, b'R', b'K', b'B', 0x42, 0x00, 0x00, 0x19, 0, 0, 0, 0, 0,
            0, 0, 0,
        ];
        assert_eq!(parse_fw_info(&fw_reply), Some("RKB 42.00".into()));
        // Bootloader entity (type 1) skipped
        let boot_reply = [
            0x11, 0xFF, 0x02, 0x1A, 0x01, b'B', b'O', b'T', 0x01, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0,
        ];
        assert_eq!(parse_fw_info(&boot_reply), None);

        // Fn-Lock 0x40A2: 0x00 = F1-F12 standard (true), 0x01 = Media keys (false)
        assert_eq!(
            parse_fn_lock(FnFeatureKind::Global(0x0B), &[0x10, 0xFF, 0x0B, 0x0A, 0x00, 0, 0]),
            Some(true)
        );
        assert_eq!(
            parse_fn_lock(FnFeatureKind::Global(0x0B), &[0x10, 0xFF, 0x0B, 0x0A, 0x01, 0, 0]),
            Some(false)
        );
        // Fn-Lock 0x40A3 (multi-host): byte 4 = host_index, byte 5 = state
        assert_eq!(
            parse_fn_lock(
                FnFeatureKind::MultiHost(0x0C),
                &[0x10, 0xFF, 0x0C, 0x0A, 0x01, 0x00, 0]
            ),
            Some(true)
        );

        // 0x1814 ChangeHost: 3 hosts, current host 0-indexed = 1 -> channel 2 of 3
        assert_eq!(
            parse_host_info(&[0x10, 0xFF, 0x09, 0x0A, 0x01, 0x03, 0x01]),
            Some((2, 3))
        );
        assert_eq!(
            parse_host_info(&[0x10, 0xFF, 0x09, 0x0A, 0x01, 0x03, 0x05]),
            None
        );
    }
}
