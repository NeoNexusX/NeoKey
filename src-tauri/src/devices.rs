//! Unified multi-device discovery and routing across USB/2.4G HID and Bluetooth keyboards.
use crate::{
    bluetooth::{self, BluetoothDevice},
    keyboard::{Board, DeviceChoice, Request, Snapshot},
};
use hidapi::HidApi;

pub const DEFAULT_DEVICE_ID: &str = "atk-v75x";

pub fn merge_choices(
    hid_atk: Option<&DeviceChoice>,
    bt_choices: &[DeviceChoice],
) -> Vec<DeviceChoice> {
    let mut choices = Vec::new();
    if let Some(atk) = hid_atk {
        choices.push(atk.clone());
    }
    for bt in bt_choices {
        if !choices.iter().any(|c| c.id == bt.id) {
            choices.push(bt.clone());
        }
    }
    if choices.is_empty() {
        choices.push(DeviceChoice {
            id: DEFAULT_DEVICE_ID.into(),
            name: "ATK V75X".into(),
            transport: "未连接".into(),
            connected: false,
        });
    }
    choices
}

pub fn pick_target_id(
    choices: &[DeviceChoice],
    requested: Option<&str>,
    has_write_request: bool,
) -> Result<String, String> {
    match requested {
        Some(id) if choices.iter().any(|c| c.id == id && c.connected) => Ok(id.to_owned()),
        Some(id) if has_write_request => Err(format!("设备 {id} 已断开连接，请检查后刷新。")),
        Some(id) if !choices.iter().any(|c| c.connected) => Ok(id.to_owned()),
        _ => Ok(choices
            .iter()
            .find(|c| c.connected)
            .map(|c| c.id.clone())
            .unwrap_or_else(|| DEFAULT_DEVICE_ID.into())),
    }
}

pub fn discover_all(
    force_refresh: bool,
) -> (Option<DeviceChoice>, Vec<BluetoothDevice>, Vec<DeviceChoice>) {
    let api = HidApi::new().ok();
    let hid_atk = api.as_ref().and_then(Board::probe_choice_with);
    let bt_devices = bluetooth::discover_with_api(api.as_ref(), force_refresh, false);
    let bt_choices: Vec<DeviceChoice> = bt_devices.iter().map(BluetoothDevice::choice).collect();
    let choices = merge_choices(hid_atk.as_ref(), &bt_choices);
    (hid_atk, bt_devices, choices)
}

pub fn inspect_device(
    target_id: Option<&str>,
    request: Option<Request>,
    force_refresh: bool,
    background: bool,
) -> Result<(Vec<DeviceChoice>, Snapshot), String> {
    let api = HidApi::new().ok();
    let hid_atk = api.as_ref().and_then(Board::probe_choice_with);

    // Fast path for silent background USB/2.4G polls on macOS: skip spawning Bluetooth subprocesses
    // once an initial discovery has already populated the cache.
    if background
        && request.is_none()
        && hid_atk.is_some()
        && bluetooth::has_cached_discovery()
        && target_id.is_none_or(|id| id == DEFAULT_DEVICE_ID)
    {
        if let Some(ref api) = api {
            let mut board = Board::open_with(api)?;
            let snapshot = board.snapshot(None)?;
            let choices = merge_choices(hid_atk.as_ref(), &bluetooth::cached_choices());
            return Ok((choices, snapshot));
        }
    }

    let bt_devices = bluetooth::discover_with_api(api.as_ref(), force_refresh, background);
    let bt_choices: Vec<DeviceChoice> = bt_devices.iter().map(BluetoothDevice::choice).collect();
    let choices = merge_choices(hid_atk.as_ref(), &bt_choices);
    let chosen_id = pick_target_id(&choices, target_id, request.is_some())?;

    if chosen_id == DEFAULT_DEVICE_ID && hid_atk.is_some() {
        let api = api.ok_or_else(|| "无法打开 HID 接口".to_owned())?;
        let mut board = Board::open_with(&api)?;
        let snapshot = board.snapshot(request)?;
        return Ok((choices, snapshot));
    }

    if let Some(bt) = bt_devices.iter().find(|d| d.id == chosen_id) {
        let snapshot = bt.snapshot(request, background)?;
        return Ok((choices, snapshot));
    }

    Err("请连接 USB 数据线、2.4G 接收器或已配对的蓝牙键盘".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(id: &str, name: &str, transport: &str, connected: bool) -> DeviceChoice {
        DeviceChoice {
            id: id.into(),
            name: name.into(),
            transport: transport.into(),
            connected,
        }
    }

    #[test]
    fn prefers_usb_or_24g_over_bluetooth_for_same_keyboard_id() {
        let hid = choice("atk-v75x", "ATK V75X", "2.4G", true);
        let bt = vec![
            choice("atk-v75x", "ATK V75X", "蓝牙", true),
            choice("filco-minila-r", "Filco MINILA-R", "蓝牙", true),
        ];
        let merged = merge_choices(Some(&hid), &bt);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].transport, "2.4G");
        assert_eq!(merged[1].id, "filco-minila-r");
    }

    #[test]
    fn falls_back_to_first_connected_on_read_but_blocks_stale_write() {
        let choices = vec![choice("filco-minila-r", "Filco MINILA-R", "蓝牙", true)];
        assert_eq!(
            pick_target_id(&choices, Some("atk-v75x"), false).unwrap(),
            "filco-minila-r"
        );
        assert!(pick_target_id(&choices, Some("atk-v75x"), true).is_err());
    }

    #[test]
    fn keeps_default_offline_placeholder_when_empty() {
        let merged = merge_choices(None, &[]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, DEFAULT_DEVICE_ID);
        assert!(!merged[0].connected);
    }

    #[test]
    #[ignore = "inspects live connected keyboards on this machine; strictly read-only"]
    fn probe_discovered_devices() {
        let (hid_atk, managed, choices) = discover_all(true);
        println!("HID ATK: {hid_atk:?}");
        for dev in &managed {
            println!(
                "Managed: id={} name={} profile={} transport={} detail={} fw={} vid={:04X} pid={:04X} mac={:?} level={:?} fn_lock={:?} host={:?}/{:?}",
                dev.id, dev.name, dev.profile, dev.transport, dev.transport_detail,
                dev.firmware, dev.vid, dev.pid, dev.address, dev.level, dev.fn_lock,
                dev.host_channel, dev.host_count
            );
        }
        println!("Choices: {choices:?}");
    }
}
