//! Evision V75X. The app never opens a typing or consumer-control collection.
use hidapi::{HidApi, HidDevice};
use serde::{Deserialize, Serialize};
use std::{
    thread::sleep,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
pub type Config = [u8; 56];
const WIRED: u16 = 0x5055;
const DONGLE: u16 = 0x5088;
const VID: u16 = 0x320f;
const RATES: [u16; 4] = [1000, 500, 250, 125];
const SLEEP_SECONDS: [u16; 8] = [60, 180, 300, 600, 900, 1800, 3600, u16::MAX];
const STALE: &str = "键盘设置已在别处更改，请刷新后再试。";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Light {
    pub effect: u8,
    pub brightness: u8,
    pub speed: u8,
    pub rainbow: bool,
    pub rgb: [u8; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceChoice {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Capabilities {
    pub light: bool,
    pub mode: bool,
    pub rate: bool,
    pub sleep: bool,
    pub nkro: bool,
    pub low_latency: bool,
    pub win_lock: bool,
    pub swapped: bool,
    pub logo_brightness: bool,
    pub fn_lock: bool,
    pub host_switch: bool,
}

impl Capabilities {
    pub fn all(enabled: bool) -> Self {
        Self {
            light: enabled,
            mode: enabled,
            rate: enabled,
            sleep: enabled,
            nkro: enabled,
            low_latency: enabled,
            win_lock: enabled,
            swapped: enabled,
            logo_brightness: enabled,
            fn_lock: false,
            host_switch: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct BluetoothConfig {
    pub mac: bool,
    pub win_lock: bool,
    pub swapped: bool,
    pub caps_mode: u8,
    pub esc_tilde: bool,
    pub bs_backslash: bool,
    pub key_repeat_ms: u16,
    pub initial_repeat_ms: u16,
    pub caps_delay_ms: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub id: String,
    pub name: String,
    pub profile: String,
    pub product: String,
    pub firmware: String,
    pub transport: String,
    pub wireless: bool,
    pub writable: bool,
    pub capabilities: Capabilities,
    pub level: Option<u8>,
    pub code: u8,
    pub mac: Option<bool>,
    pub light: Option<Light>,
    pub bt: Option<BluetoothConfig>,
    pub win_lock: Option<bool>,
    pub rate: Option<u16>,
    pub low_latency: Option<bool>,
    pub sleep: Option<u16>,
    pub nkro: Option<bool>,
    pub swapped: Option<bool>,
    pub logo_brightness: Option<u8>,
    pub fn_lock: Option<bool>,
    pub host_channel: Option<u8>,
    pub host_count: Option<u8>,
    pub detail: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    Mode {
        mac: bool,
        before: bool,
    },
    Light {
        light: Light,
        before: Light,
    },
    Setting {
        field: Setting,
        before: u16,
        value: u16,
    },
    Bluetooth {
        config: BluetoothConfig,
        before: BluetoothConfig,
    },
    FnLock {
        enabled: bool,
        before: bool,
    },
    HostChannel {
        channel: u8,
        before: u8,
    },
}

// Only named fields are accepted from the UI. Offsets belong to the 56-byte config.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Sleep = 13,
    Swapped = 19,
    Nkro = 20,
    WinLock = 21,
    Rate = 22,
    LogoBrightness = 29,
    LowLatency = 34,
}

impl Setting {
    fn rate(c: &Config) -> Option<u16> {
        RATES.get(c[Self::Rate as usize] as usize).copied()
    }

    fn sleep_seconds(c: &Config) -> u16 {
        let offset = Self::Sleep as usize;
        u16::from_le_bytes([c[offset], c[offset + 1]])
    }

    fn write(self, c: &mut Config, before: u16, value: u16) -> Result<()> {
        let offset = self as usize;
        let invalid = "不支持的键盘设置或档位。";
        match self {
            Self::Sleep => {
                if Self::sleep_seconds(c) != before {
                    return Err(STALE.into());
                }
                if !SLEEP_SECONDS.contains(&value) {
                    return Err(invalid.into());
                }
                c[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            Self::Rate => {
                if Self::rate(c) != Some(before) {
                    return Err(STALE.into());
                }
                c[offset] = RATES.iter().position(|&hz| hz == value).ok_or(invalid)? as u8;
            }
            _ => {
                let max = if matches!(self, Self::LogoBrightness) {
                    4
                } else {
                    1
                };
                if before > max || value > max {
                    return Err(invalid.into());
                }
                if u16::from(c[offset]) != before {
                    return Err(STALE.into());
                }
                c[offset] = value as u8;
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Request {
    pub product: String,
    pub firmware: String,
    pub change: Change,
}

impl Light {
    fn read(c: &Config) -> Self {
        Self {
            effect: c[1],
            brightness: c[2],
            speed: 4u8.saturating_sub(c[3]),
            rainbow: c[5] != 0,
            rgb: [c[6], c[7], c[8]],
        }
    }
}
fn edited(c: &Config, change: &Change) -> Result<Config> {
    let mut next = *c;
    match change {
        Change::Setting {
            field,
            before,
            value,
        } => field.write(&mut next, *before, *value)?,
        Change::Mode { mac, before } => {
            if c[27] != u8::from(*before) {
                return Err(STALE.into());
            }
            next[27] = u8::from(*mac);
        }
        Change::Light { light: l, before } => {
            if Light::read(c) != *before {
                return Err(STALE.into());
            }
            if !matches!(l.effect, 1..=18 | 20) || l.brightness > 4 || l.speed > 4 {
                return Err("不支持的灯效或档位".into());
            }
            next[1] = l.effect;
            next[28] = 0;
            if l.effect != 20 {
                next[2] = l.brightness;
                if !matches!(l.effect, 6 | 16..=18) {
                    next[3] = 4 - l.speed;
                }
                if !matches!(l.effect, 4 | 11 | 12 | 17 | 18) {
                    // Keep the firmware's 0xff variant when rainbow is already active.
                    if l.rainbow != before.rainbow {
                        next[5] = u8::from(l.rainbow);
                    }
                    if !l.rainbow {
                        next[6..9].copy_from_slice(&l.rgb);
                    }
                }
            }
        }
        Change::Bluetooth { .. } | Change::FnLock { .. } | Change::HostChannel { .. } => {
            return Err("该设置不适用于有线/2.4G 模式。".into());
        }
    }
    Ok(next)
}
fn matches_product(pid: u16, name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace(' ', "");
    match pid {
        WIRED => matches!(normalized.as_str(), "atkv75x" | "vxev75x"),
        DONGLE => matches!(
            normalized.as_str(),
            "atkv75x2.4gdongle" | "vxev75x2.4gdongle" | "vgnvxe752.4gdongle"
        ),
        _ => false,
    }
}

pub struct Board {
    handle: HidDevice,
    wireless: bool,
    product: String,
    seq: u16,
    firmware: String,
    writable: bool,
}
impl Board {
    /// Lightweight check whether an ATK V75X is currently present via USB or 2.4G dongle,
    /// reusing a shared `HidApi` enumeration so we never scan the HID bus twice per cycle.
    pub fn probe_choice_with(api: &HidApi) -> Option<DeviceChoice> {
        for pid in [WIRED, DONGLE] {
            let found = api.device_list().any(|d| {
                d.vendor_id() == VID
                    && d.product_id() == pid
                    && d.usage_page() == 0xff1c
                    && d.usage() == 0x92
                    && matches_product(pid, d.product_string().unwrap_or(""))
            });
            if found {
                return Some(DeviceChoice {
                    id: "atk-v75x".into(),
                    name: "ATK V75X".into(),
                    transport: if pid == DONGLE { "2.4G" } else { "USB" }.into(),
                    connected: true,
                });
            }
        }
        None
    }

    pub fn open_with(api: &HidApi) -> Result<Self> {
        for pid in [WIRED, DONGLE] {
            let mut devices = api.device_list().filter(|d| {
                d.vendor_id() == VID
                    && d.product_id() == pid
                    && d.usage_page() == 0xff1c
                    && d.usage() == 0x92
                    && matches_product(pid, d.product_string().unwrap_or(""))
            });
            let Some(info) = devices.next() else { continue };
            if devices.next().is_some() {
                return Err("检测到多个匹配设备，请只保留一把键盘。".into());
            }
            let handle = info
                .open_device(api)
                .map_err(|e| format!("无法访问键盘，请检查设备权限或退出占用它的驱动。{e}"))?;
            let product = info.product_string().unwrap_or("").trim().to_owned();
            let mut b = Self {
                handle,
                product,
                wireless: pid == DONGLE,
                seq: 0,
                firmware: String::new(),
                writable: false,
            };
            let v = b.read(3, 38)?;
            if v[..2] != [0xaa, 0x55] {
                return Err("键盘信息格式不匹配，已停止读取。".into());
            }
            b.firmware = format!("{:X}.{:02X}", v[29], v[28]);
            // The original VGN receiver shares its name with a different model.
            b.writable = b.product.to_uppercase().contains("V75X")
                || (b.wireless && v[28..30] == [0x10, 0x01] && v[24] == 80);
            return Ok(b);
        }
        Err("请连接 USB 数据线或 2.4G 接收器".into())
    }

    #[cfg(test)]
    pub fn open() -> Result<Self> {
        let api = HidApi::new().map_err(|e| format!("无法打开 HID 接口 · {e}"))?;
        Self::open_with(&api)
    }

    fn packet(&mut self, cmd: u8, off: usize, len: usize, bytes: &[u8]) -> Result<Vec<u8>> {
        if !matches!(cmd, 3 | 5 | 6 | 26)
            || len > 56
            || off + len > 56
            || (cmd == 6 && (!self.writable || bytes.len() != len))
            || (cmd != 6 && !bytes.is_empty())
        {
            return Err("请求超出设备范围".into());
        }
        self.seq = self.seq.wrapping_add(1);
        let mut q = [0u8; 64];
        q[..7].copy_from_slice(&[
            4,
            self.seq as u8,
            (self.seq >> 8) as u8,
            cmd,
            len as u8,
            off as u8,
            0,
        ]);
        q[8..8 + bytes.len()].copy_from_slice(bytes);
        let n = self
            .handle
            .write(&q)
            .map_err(|e| format!("USB 请求失败 · {e}"))?;
        if n != q.len() {
            return Err("USB 请求不完整".into());
        }
        let begin = Instant::now();
        let mut r = [0u8; 64];
        while let Some(left) = Duration::from_millis(1600).checked_sub(begin.elapsed()) {
            let n = self
                .handle
                .read_timeout(&mut r, left.as_millis() as i32)
                .map_err(|e| format!("USB 读取失败 · {e}"))?;
            if n == 0 {
                break;
            }
            if n != 64 || r[..3] != q[..3] {
                continue;
            }
            if r[3] == 0xff {
                return Err("请按键唤醒键盘".into());
            }
            if r[3..7] != q[3..7] {
                return Err("键盘回复不匹配，请重新连接。".into());
            }
            return Ok(r[8..8 + if cmd == 26 { 2 } else { len }].to_vec());
        }
        Err("键盘未响应，请按键唤醒".into())
    }
    fn chunk(&self) -> usize {
        if self.wireless {
            24
        } else {
            56
        }
    }
    fn read(&mut self, cmd: u8, size: usize) -> Result<Vec<u8>> {
        let mut result = Vec::with_capacity(size);
        while result.len() < size {
            let off = result.len();
            result.extend(self.packet(cmd, off, self.chunk().min(size - off), &[])?);
        }
        Ok(result)
    }
    fn config(&mut self) -> Result<Config> {
        let data = self.read(5, 56)?;
        let c: Config = data.try_into().map_err(|_| "配置长度错误")?;
        if c[27] > 1 || c[2] > 4 || c[3] > 4 || c[1] > 29 || c.iter().all(|v| *v == 0) {
            return Err("配置格式不受支持，写入已禁用。".into());
        }
        Ok(c)
    }
    fn send(&mut self, c: &Config) -> Result<()> {
        let len = self.chunk();
        for (i, packet) in c.chunks(len).enumerate() {
            self.packet(6, i * len, packet.len(), packet)?;
            if self.wireless {
                sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    }

    pub fn snapshot(&mut self, request: Option<Request>) -> Result<Snapshot> {
        let p = self.packet(26, 0, 0, &[])?;
        if p[0] > 100 || p == [0, 0] {
            return Err("尚未取得有效电量，请唤醒键盘。".into());
        }
        let mut c = self.config()?;
        if let Some(r) = request {
            if !self.writable || self.product != r.product || self.firmware != r.firmware {
                return Err("设备或固件已变化，请刷新后重新操作。".into());
            }
            let next = edited(&c, &r.change)?;
            if next != c {
                if self.config()? != c {
                    return Err("写入前配置有变化，请刷新后再试。".into());
                }
                self.send(&next)
                    .map_err(|e| format!("{e} 设置未确认，请刷新。"))?;
                sleep(Duration::from_millis(240));
                c = self.config()?;
                if c != next {
                    return Err(
                        "设置回读不一致，键盘可能未保留更改。请刷新检查或切到有线后重试。".into(),
                    );
                }
                sleep(Duration::from_millis(260));
                if self.config()? != next {
                    return Err("设备没有保持该设置，请刷新检查。".into());
                }
            }
        }
        Ok(Snapshot {
            id: "atk-v75x".into(),
            name: "ATK V75X".into(),
            profile: "v75x-hid".into(),
            product: self.product.clone(),
            firmware: self.firmware.clone(),
            transport: if self.wireless { "2.4G" } else { "USB" }.into(),
            wireless: self.wireless,
            writable: self.writable,
            capabilities: Capabilities::all(self.writable),
            level: Some(p[0]),
            code: p[1],
            mac: Some(c[27] == 1),
            light: Some(Light::read(&c)),
            bt: None,
            win_lock: Some(c[Setting::WinLock as usize] != 0),
            rate: Setting::rate(&c),
            low_latency: Some(c[Setting::LowLatency as usize] != 0),
            sleep: Some(Setting::sleep_seconds(&c)),
            nkro: Some(c[Setting::Nkro as usize] != 0),
            swapped: Some(c[Setting::Swapped as usize] != 0),
            logo_brightness: Some(c[Setting::LogoBrightness as usize]),
            fn_lock: None,
            host_channel: None,
            host_count: None,
            detail: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hidapi::BusType;

    fn looks_like_v75x(name: &str) -> bool {
        let normalized = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
        ["v75x", "vxe75", "atkv75", "vgnvxe"]
            .iter()
            .any(|needle| normalized.contains(needle))
    }

    fn is_bluetooth_vendor_candidate(
        bus: BusType,
        vid: u16,
        usage_page: u16,
        product: &str,
    ) -> bool {
        matches!(bus, BusType::Bluetooth)
            && usage_page >= 0xff00
            && (vid == VID || looks_like_v75x(product))
    }

    fn fixture() -> Config {
        let mut c = [0u8; 56];
        c[1] = 1;
        c[2] = 4;
        c[3] = 2;
        c[5..9].fill(255);
        c[13] = 180;
        c[20] = 1;
        c[29] = 4;
        c[34] = 1;
        c[51] = 98;
        c
    }
    #[test]
    fn dropdown_changes_only_the_selected_field() {
        let original = fixture();
        for (field, before, value, offset, bytes) in [
            ("rate", 1000, 500, 22, &[1][..]),
            ("rate", 1000, 250, 22, &[2]),
            ("rate", 1000, 125, 22, &[3]),
            ("sleep", 180, 600, 13, &[0x58, 0x02]),
            ("sleep", 180, 65535, 13, &[0xff, 0xff]),
            ("nkro", 1, 0, 20, &[0]),
            ("low_latency", 1, 0, 34, &[0]),
            ("win_lock", 0, 1, 21, &[1]),
            ("swapped", 0, 1, 19, &[1]),
            ("logo_brightness", 4, 0, 29, &[0]),
        ] {
            let change: Change = serde_json::from_value(serde_json::json!({
                "kind": "setting", "field": field, "before": before, "value": value
            }))
            .unwrap();
            let mut expected = original;
            expected[offset..offset + bytes.len()].copy_from_slice(bytes);
            let result = edited(&original, &change).unwrap();
            assert_eq!(result, expected, "{field}");
            assert!(edited(&result, &change).is_err(), "{field} stale");
            let undo: Change = serde_json::from_value(serde_json::json!({
                "kind": "setting", "field": field, "before": value, "value": before
            }))
            .unwrap();
            assert_eq!(edited(&result, &undo).unwrap(), original, "{field} undo");
        }
    }

    #[test]
    fn dropdown_rejects_unknown_fields_and_unsupported_values() {
        for (field, before, value) in [
            (Setting::Rate, 1000, 8000),
            (Setting::Sleep, 180, 0),
            (Setting::Nkro, 1, 2),
            (Setting::LowLatency, 1, 255),
            (Setting::WinLock, 0, 2),
            (Setting::Swapped, 0, 256),
            (Setting::LogoBrightness, 4, 5),
        ] {
            let change = Change::Setting {
                field,
                before,
                value,
            };
            assert!(edited(&fixture(), &change).is_err());
        }
        assert!(serde_json::from_str::<Change>(
            r#"{"kind":"setting","field":"firmware","before":0,"value":1}"#
        )
        .is_err());
    }

    #[test]
    fn mode_changes_one_byte() {
        let mut expected = fixture();
        expected[27] = 1;
        assert_eq!(
            edited(
                &fixture(),
                &Change::Mode {
                    before: false,
                    mac: true
                }
            )
            .unwrap(),
            expected
        );
        assert_eq!(
            edited(
                &expected,
                &Change::Mode {
                    before: true,
                    mac: false
                }
            )
            .unwrap(),
            fixture()
        );
    }
    #[test]
    fn brightness_preserves_unknowns_and_rainbow_mask() {
        let before = Light::read(&fixture());
        let mut expected = fixture();
        expected[2] = 3;
        assert_eq!(
            edited(
                &fixture(),
                &Change::Light {
                    before,
                    light: Light {
                        brightness: 3,
                        ..before
                    }
                }
            )
            .unwrap(),
            expected
        );
    }
    #[test]
    fn stale_or_invalid_is_rejected() {
        let before = Light::read(&fixture());
        assert!(edited(
            &fixture(),
            &Change::Mode {
                before: true,
                mac: false
            }
        )
        .is_err());
        for (effect, speed) in [(0, 2), (1, 5), (19, 3), (21, 4), (255, 0)] {
            assert!(edited(
                &fixture(),
                &Change::Light {
                    before,
                    light: Light {
                        effect,
                        speed,
                        ..before
                    }
                }
            )
            .is_err());
        }
        assert!(!matches_product(WIRED, "Rainy 75"));
        assert!(!matches_product(DONGLE, "Wireless Gaming Keyboard"));
        assert!(matches_product(WIRED, "ATK V75X"));
        assert!(matches_product(DONGLE, "VGN VXE75 2.4G Dongle"));
        assert!(looks_like_v75x("ATK V75X 5.0"));
        assert!(looks_like_v75x("VXE75 BT1"));
        assert!(!looks_like_v75x("MINILA-R Convertible"));
        assert!(is_bluetooth_vendor_candidate(
            BusType::Bluetooth,
            VID,
            0xff1c,
            "ATK V75X 5.0"
        ));
        assert!(!is_bluetooth_vendor_candidate(
            BusType::Bluetooth,
            VID,
            0x0001,
            "ATK V75X 5.0"
        ));
        assert!(!is_bluetooth_vendor_candidate(
            BusType::Usb,
            VID,
            0xff1c,
            "ATK V75X"
        ));
    }
    #[test]
    fn color_and_speed() {
        let before = Light::read(&fixture());
        let c = edited(
            &fixture(),
            &Change::Light {
                before,
                light: Light {
                    rainbow: false,
                    rgb: [12, 23, 34],
                    speed: 4,
                    ..before
                },
            },
        )
        .unwrap();
        assert_eq!(c[3..9], [0, 0, 0, 12, 23, 34]);
        assert_eq!(c[9..], fixture()[9..]);
    }
    #[test]
    #[ignore = "requires a connected keyboard; only queries"]
    fn read_device() {
        let mut b = Board::open().unwrap();
        let d = b.snapshot(None).unwrap();
        println!("{d:?}");
        // Exercise the UI's field mappings on a copy only, without sending any changes.
        let original = b.config().unwrap();
        for (field, before, value) in [
            (Setting::Rate, d.rate.unwrap(), 500),
            (Setting::Sleep, d.sleep.unwrap(), 180),
            (Setting::Nkro, d.nkro.unwrap().into(), 1),
            (Setting::LowLatency, d.low_latency.unwrap().into(), 1),
            (Setting::WinLock, d.win_lock.unwrap().into(), 0),
            (Setting::Swapped, d.swapped.unwrap().into(), 0),
            (Setting::LogoBrightness, d.logo_brightness.unwrap().into(), 4),
        ] {
            let change = Change::Setting {
                field,
                before,
                value,
            };
            edited(&original, &change).unwrap();
        }
    }

    /// Strictly read-only diagnostic to check whether a paired Bluetooth V75X exposes
    /// Evision's vendor HID collection (FF1C:0092) or another vendor page.
    /// Never opens typing (0x01:0x06) or consumer-control (0x0C:0x01) collections.
    #[test]
    #[ignore = "requires a paired Bluetooth keyboard; strictly read-only probe"]
    fn probe_bluetooth() {
        let api = HidApi::new().expect("无法初始化 HID 接口");
        let mut saw_v75x_bt = false;
        let mut probed_vendor = false;

        println!("=== Bluetooth / Evision HID 枚举 ===");
        for info in api.device_list() {
            let product = info.product_string().unwrap_or("").trim();
            let manufacturer = info.manufacturer_string().unwrap_or("").trim();
            let bus = info.bus_type();
            let vid = info.vendor_id();
            let pid = info.product_id();
            let up = info.usage_page();
            let u = info.usage();

            let is_bt = matches!(bus, BusType::Bluetooth);
            let relevant = is_bt || vid == VID || looks_like_v75x(product);
            if !relevant {
                continue;
            }
            println!(
                "bus={bus:?} vid={vid:04x} pid={pid:04x} usage={up:04x}:{u:04x} iface={} product={product:?} mfr={manufacturer:?}",
                info.interface_number()
            );

            if is_bt && (vid == VID || looks_like_v75x(product)) {
                saw_v75x_bt = true;
            }

            if !is_bluetooth_vendor_candidate(bus, vid, up, product) {
                continue;
            }
            probed_vendor = true;
            if up != 0xff1c || u != 0x0092 {
                println!(
                    "  -> 发现非 FF1C:0092 的蓝牙厂商集合 ({up:04x}:{u:04x})，尝试只读 GetFeatureReport..."
                );
                match info.open_device(&api) {
                    Err(e) => println!("  -> 打开失败: {e}"),
                    Ok(handle) => {
                        for report_id in [0x05u8, 0x04] {
                            let mut buf = [0u8; 64];
                            buf[0] = report_id;
                            match handle.get_feature_report(&mut buf) {
                                Ok(n) => println!(
                                    "  -> Feature Report {report_id:02X} ({n}B): {:02X?}",
                                    &buf[..n]
                                ),
                                Err(e) => {
                                    println!("  -> Feature Report {report_id:02X} 失败: {e}")
                                }
                            }
                        }
                    }
                }
                continue;
            }

            println!("  -> 发现蓝牙 FF1C:0092 集合，尝试只读查询 (03/1A/05)...");
            match info.open_device(&api) {
                Err(e) => println!("  -> 打开失败: {e}"),
                Ok(handle) => {
                    let mut b = Board {
                        handle,
                        wireless: true,
                        product: product.to_owned(),
                        seq: 0,
                        firmware: String::new(),
                        writable: false,
                    };
                    match b.read(3, 38) {
                        Ok(v) => {
                            println!("  -> cmd 03 (版本): {:02X?}", &v[..v.len().min(32)]);
                            if v.len() >= 30 && v[..2] == [0xaa, 0x55] {
                                b.firmware = format!("{:X}.{:02X}", v[29], v[28]);
                                println!("  -> 识别固件版本: {}", b.firmware);
                            }
                        }
                        Err(e) => println!("  -> cmd 03 失败: {e}"),
                    }
                    match b.packet(26, 0, 0, &[]) {
                        Ok(p) => println!("  -> cmd 1A (电量): {p:02X?}"),
                        Err(e) => println!("  -> cmd 1A 失败: {e}"),
                    }
                    match b.config() {
                        Ok(c) => println!("  -> cmd 05 (配置 56B): {:02X?}", c),
                        Err(e) => println!("  -> cmd 05 失败: {e}"),
                    }
                }
            }
        }

        if !saw_v75x_bt {
            println!("结论: 当前未检测到已连接的蓝牙 V75X/VXE75 设备。请先将键盘切到蓝牙模式并与本机配对后再运行此探测。");
        } else if !probed_vendor {
            println!("结论: 已检测到蓝牙 V75X，但固件未暴露 FF1C:0092 或任何厂商 HID 集合，因此蓝牙模式不支持灯效/参数控制（仅可通过系统蓝牙电量服务读取电量）。");
        }
    }
}

#[cfg(test)]
mod hardware_check {
    use super::*;

    // Explicit opt-in only. This changes two settings briefly and always attempts to
    // restore the complete original configuration, including reserved bytes.
    #[test]
    #[ignore = "temporarily changes a connected wired V75X; requires explicit opt-in"]
    fn temporary_round_trip() -> Result<()> {
        if std::env::var("V75X_TEST_WRITES").as_deref() != Ok("restore") {
            return Err("Set V75X_TEST_WRITES=restore for an attended hardware test.".into());
        }
        let mut b = Board::open()?;
        if b.wireless || b.product != "ATK V75X" || b.firmware != "1.10" {
            return Err("This hardware test targets a wired ATK V75X v1.10 only.".into());
        }
        let original = b.config()?;
        let before = Light::read(&original);
        if original[27] != 0 || before.brightness == 0 || before.effect != 1 || original[28] != 0 {
            return Err("Unexpected starting profile. Left untouched.".into());
        }
        println!("Original: {:02X?}", original);
        let changes = [
            Change::Mode {
                mac: true,
                before: false,
            },
            Change::Light {
                before,
                light: Light {
                    brightness: before.brightness - 1,
                    ..before
                },
            },
        ];
        let mut errors = Vec::new();
        for change in changes {
            if b.config()? != original {
                return Err("Config changed before the test.".into());
            }
            let request = Request {
                product: b.product.clone(),
                firmware: b.firmware.clone(),
                change,
            };
            let result = b.snapshot(Some(request));
            let mut restored = false;
            for _ in 0..2 {
                if b.send(&original).is_err() {
                    sleep(Duration::from_millis(200));
                }
                sleep(Duration::from_millis(400));
                if b.config().ok() == Some(original) {
                    restored = true;
                    break;
                }
            }
            println!("Trial: {:?} | restored all 56 bytes: {}", result, restored);
            if !restored {
                return Err("Could not confirm original configuration.".into());
            }
            if let Err(e) = result {
                errors.push(e);
            }
        }
        sleep(Duration::from_millis(900));
        drop(b);
        let mut fresh = Board::open()?;
        let final_c = fresh.config()?;
        println!("Reopened: {:02X?}", final_c);
        if original != final_c {
            return Err("Full config differs on reconnect.".into());
        }
        if !errors.is_empty() {
            return Err(errors.join(", "));
        }
        Ok(())
    }
}
