use crate::keyboard::{DeviceChoice, Snapshot};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::Manager;

const DEDUP_WINDOW_MS: u64 = 45_000;

#[derive(PartialEq, Eq)]
struct SavedSample {
    device: String,
    transport: String,
    level: u8,
    code: u8,
    firmware: String,
    timestamp: u64,
}

fn should_persist(last: Option<&SavedSample>, next: &SavedSample) -> bool {
    !matches!(
        last,
        Some(prev)
            if prev.device == next.device
                && prev.transport == next.transport
                && prev.level == next.level
                && prev.code == next.code
                && prev.firmware == next.firmware
                && next.timestamp.saturating_sub(prev.timestamp) < DEDUP_WINDOW_MS
    )
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Point {
    pub t: u64, // Unix milliseconds
    pub level: u8,
    pub code: u8,
    pub wireless: bool,
    pub firmware: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map_err(|e| e.to_string())
}

#[derive(Clone, Serialize)]
pub struct Reading {
    pub devices: Vec<DeviceChoice>,
    pub device: Snapshot,
    pub point: Option<Point>,
    pub timestamp: u64,
    pub saved: bool,
}

pub fn capture(app: &tauri::AppHandle, devices: Vec<DeviceChoice>, device: Snapshot) -> Reading {
    static LAST_SAVED: Mutex<Option<SavedSample>> = Mutex::new(None);
    let timestamp = now();
    let (point, saved) = match device.level {
        Some(level) => {
            let point = Point {
                t: timestamp,
                level,
                code: device.code,
                wireless: device.wireless,
                firmware: device.firmware.clone(),
                device: Some(device.id.clone()),
                transport: Some(device.transport.clone()),
            };
            let candidate = SavedSample {
                device: device.id.clone(),
                transport: device.transport.clone(),
                level,
                code: device.code,
                firmware: device.firmware.clone(),
                timestamp,
            };
            let need_write = LAST_SAVED
                .lock()
                .ok()
                .is_none_or(|g| should_persist(g.as_ref(), &candidate));
            let saved = if !need_write {
                true
            } else {
                let ok = dir(app).is_ok_and(|where_| append(where_, &point).is_ok());
                if ok {
                    if let Ok(mut g) = LAST_SAVED.lock() {
                        *g = Some(candidate);
                    }
                }
                ok
            };
            (Some(point), saved)
        }
        None => (None, true),
    };
    Reading {
        devices,
        device,
        point,
        timestamp,
        saved,
    }
}

fn append(folder: PathBuf, p: &Point) -> io::Result<()> {
    fs::create_dir_all(&folder)?;
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(folder.join("battery.jsonl"))?;
    let mut data = serde_json::to_vec(p)?;
    data.push(b'\n');
    file.write_all(&data)
}

fn parse(reader: impl BufRead, end: u64) -> io::Result<Vec<Point>> {
    let mut items = Vec::new();
    let start = end.saturating_sub(90 * 86400000);
    for line in reader.lines() {
        if let Ok(p) = serde_json::from_str::<Point>(&line?) {
            if p.t >= start && p.t <= end && p.level <= 100 && p.firmware.len() <= 16 {
                items.push(p)
            }
        }
    }
    items.sort_by_key(|p| p.t);
    Ok(items)
}

#[tauri::command]
pub async fn history(app: tauri::AppHandle) -> Result<Vec<Point>, String> {
    let file = dir(&app)?.join("battery.jsonl");
    tauri::async_runtime::spawn_blocking(move || match File::open(file) {
        Ok(f) => parse(BufReader::new(f), now()).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.to_string()),
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_valid_recent_rows_only() {
        let mut input = String::from("broken\n");
        for (t, level) in [
            (1, 98),
            (10_000_000_020, 85),
            (10_000_000_010, 78),
            (10_000_000_040, 101),
        ] {
            input += &serde_json::to_string(&Point {
                t,
                level,
                code: 1,
                wireless: false,
                firmware: "1.10".to_owned(),
                device: None,
                transport: None,
            })
            .unwrap();
            input.push('\n');
        }
        let found = parse(input.as_bytes(), 10_000_000_050).unwrap();
        assert_eq!(found.iter().map(|p| p.level).collect::<Vec<_>>(), [78, 85]);
        assert!(found[0].device.is_none());
    }

    #[test]
    fn deduplicates_identical_rapid_writes_but_persists_changes() {
        let base = SavedSample {
            device: "atk-v75x".into(),
            transport: "2.4G".into(),
            level: 78,
            code: 1,
            firmware: "1.10".into(),
            timestamp: 100_000,
        };
        assert!(should_persist(None, &base));
        let rapid_same = SavedSample {
            timestamp: 120_000,
            ..SavedSample {
                device: base.device.clone(),
                transport: base.transport.clone(),
                level: base.level,
                code: base.code,
                firmware: base.firmware.clone(),
                timestamp: base.timestamp,
            }
        };
        assert!(!should_persist(Some(&base), &rapid_same));
        let later_same = SavedSample {
            timestamp: 160_000,
            ..rapid_same
        };
        assert!(should_persist(Some(&base), &later_same));
        let level_changed = SavedSample {
            level: 77,
            timestamp: 105_000,
            ..later_same
        };
        assert!(should_persist(Some(&base), &level_changed));
    }
}
