#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bluetooth;
mod devices;
mod keyboard;
mod logbook;
mod logitech;
mod updater;
mod win_bt;

use keyboard::{DeviceChoice, Request};
use std::{
    sync::{mpsc, Mutex},
    time::{Duration, Instant},
};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
};

type Reading = Result<logbook::Reading, String>;

const POPOVER_WIDTH: f64 = 308.0;
const POPOVER_HEIGHT: f64 = 336.0;
#[cfg(target_os = "macos")]
const POPOVER_RADIUS: f64 = 18.0;

static POPOVER_HIDDEN_AT: Mutex<Option<Instant>> = Mutex::new(None);

struct LatestReading(Mutex<Option<Reading>>);
struct GlassState(Mutex<GlassMode>);
struct UpdateState {
    latest: Mutex<Option<updater::UpdateInfo>>,
    installing: Mutex<bool>,
}

enum Work {
    Inspect {
        device_id: Option<String>,
        request: Option<Request>,
        refresh: bool,
        reply: tauri::async_runtime::Sender<Reading>,
    },
    Exit,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum GlassMode {
    Regular,
    Clear,
    Frosted,
    Solid,
}

#[cfg(target_os = "macos")]
fn macos_effects(
    mode: GlassMode,
    radius: Option<f64>,
) -> Option<tauri::utils::config::WindowEffectsConfig> {
    use tauri::window::{Effect, EffectState, EffectsBuilder};
    let builder = match mode {
        GlassMode::Regular => EffectsBuilder::new()
            .effects([Effect::LiquidGlassRegular, Effect::Sidebar])
            .state(EffectState::Active),
        GlassMode::Clear => EffectsBuilder::new()
            .effects([Effect::LiquidGlassClear, Effect::HudWindow])
            .state(EffectState::Active),
        GlassMode::Frosted => EffectsBuilder::new()
            .effects([Effect::HudWindow, Effect::Sidebar])
            .state(EffectState::Active),
        GlassMode::Solid => return None,
    };
    Some(match radius {
        Some(r) => builder.radius(r).build(),
        None => builder.build(),
    })
}

fn has_visible_window(app: &AppHandle) -> bool {
    ["main", "popover"].iter().any(|label| {
        app.get_webview_window(label)
            .is_some_and(|w| w.is_visible().unwrap_or(false))
    })
}

fn emit_visible<S: serde::Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    for label in ["main", "popover"] {
        if let Some(window) = app.get_webview_window(label) {
            if window.is_visible().unwrap_or(false) {
                let _ = window.emit(event, payload.clone());
            }
        }
    }
}

fn offline_backoff_secs(misses: u32, background: bool) -> u64 {
    if !background {
        return 60;
    }
    match misses {
        0..=1 => 60,
        2 => 120,
        _ => 300,
    }
}

// One worker owns all HID & Bluetooth transactions, even before the first panel is opened.
// Each manual read or write starts a fresh sampling interval.
fn monitor(app: AppHandle, jobs: mpsc::Receiver<Work>) {
    let mut wait = Duration::ZERO;
    let mut active_id: Option<String> = None;
    let mut offline_misses: u32 = 0;

    loop {
        let (device_id, request, refresh, reply, background) = match jobs.recv_timeout(wait) {
            Ok(Work::Inspect {
                device_id,
                request,
                refresh,
                reply,
            }) => {
                offline_misses = 0;
                if let Some(ref id) = device_id {
                    active_id = Some(id.clone());
                }
                (
                    device_id.or_else(|| active_id.clone()),
                    request,
                    refresh,
                    Some(reply),
                    false,
                )
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let bg = !has_visible_window(&app);
                (active_id.clone(), None, false, None, bg)
            }
            Ok(Work::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                bluetooth::shutdown();
                app.exit(0);
                return;
            }
        };

        let switched = device_id
            .as_ref()
            .is_some_and(|id| active_id.as_deref() != Some(id.as_str()));
        let had_request = request.is_some();
        let result = devices::inspect_device(device_id.as_deref(), request, refresh, background)
            .map(|(choices, device)| logbook::capture(&app, choices, device));

        let (seconds, tooltip) = match &result {
            Ok(reading) => {
                offline_misses = 0;
                let device = &reading.device;
                active_id = Some(device.id.clone());
                let interval = if device.wireless {
                    600
                } else if background {
                    180
                } else {
                    120
                };
                let tail = match device.level {
                    Some(level) => format!("{level}%"),
                    None => "已连接".to_owned(),
                };
                (
                    interval,
                    format!("NeoKey · {} · {} · {tail}", device.name, device.transport),
                )
            }
            Err(_) => {
                offline_misses = offline_misses.saturating_add(1);
                (
                    offline_backoff_secs(offline_misses, background),
                    "NeoKey · 键盘未连接".to_owned(),
                )
            }
        };
        wait = Duration::from_secs(seconds);
        if let Ok(mut slot) = app.state::<LatestReading>().0.lock() {
            *slot = Some(result.clone());
        }
        if let Some(tray) = app.tray_by_id("neokey") {
            let _ = tray.set_tooltip(Some(tooltip));
        }
        if reply.is_none() || had_request || switched {
            emit_visible(&app, "keyboard-sample", &result);
        }
        if let Some(reply) = reply {
            let _ = reply.try_send(result);
        }
    }
}

#[tauri::command]
async fn inspect(
    jobs: tauri::State<'_, mpsc::Sender<Work>>,
    device_id: Option<String>,
    request: Option<Request>,
    refresh: Option<bool>,
) -> Reading {
    let (reply, mut result) = tauri::async_runtime::channel(1);
    jobs.send(Work::Inspect {
        device_id,
        request,
        refresh: refresh.unwrap_or(false),
        reply,
    })
    .map_err(|_| "后台采样已停止")?;
    result.recv().await.ok_or("键盘通信任务被中断")?
}

#[tauri::command]
fn latest_reading(latest: tauri::State<'_, LatestReading>) -> Option<Reading> {
    latest.0.lock().ok().and_then(|guard| guard.clone())
}

#[tauri::command]
async fn list_devices() -> Vec<DeviceChoice> {
    tauri::async_runtime::spawn_blocking(|| devices::discover_all(true).2)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn set_glass(
    mode: GlassMode,
    app: AppHandle,
    glass: tauri::State<'_, GlassState>,
) -> Result<(), String> {
    if let Ok(mut slot) = glass.0.lock() {
        *slot = mode;
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(main) = app.get_webview_window("main") {
            main.set_effects(macos_effects(mode, None))
                .map_err(|e| e.to_string())?;
        }
        if let Some(popover) = app.get_webview_window("popover") {
            popover
                .set_effects(macos_effects(mode, Some(POPOVER_RADIUS)))
                .map_err(|e| e.to_string())?;
        }
    }
    emit_visible(&app, "glass-changed", mode);
    Ok(())
}

#[tauri::command]
fn open_main(app: AppHandle) {
    if let Some(popover) = app.get_webview_window("popover") {
        let _ = popover.hide();
    }
    open_panel(&app, false);
}

#[tauri::command]
fn open_main_update(app: AppHandle) {
    if let Some(popover) = app.get_webview_window("popover") {
        let _ = popover.hide();
    }
    open_panel(&app, true);
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
fn cached_update(state: tauri::State<'_, UpdateState>) -> Option<updater::UpdateInfo> {
    state.latest.lock().ok().and_then(|g| g.clone())
}

#[tauri::command]
async fn check_update(
    app: AppHandle,
    state: tauri::State<'_, UpdateState>,
    force: Option<bool>,
) -> Result<updater::UpdateInfo, String> {
    if !force.unwrap_or(false) {
        if let Some(cached) = state.latest.lock().ok().and_then(|g| g.clone()) {
            return Ok(cached);
        }
    }
    let current = app.package_info().version.to_string();
    let info = tauri::async_runtime::spawn_blocking(move || updater::check_latest(&current))
        .await
        .map_err(|e| format!("检查更新任务中断 · {e}"))??;
    if let Ok(mut slot) = state.latest.lock() {
        *slot = Some(info.clone());
    }
    if info.available {
        emit_visible(&app, "update-available", &info);
    }
    Ok(info)
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: tauri::State<'_, UpdateState>,
    jobs: tauri::State<'_, mpsc::Sender<Work>>,
) -> Result<(), String> {
    let info = state
        .latest
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .filter(|i| i.available)
        .ok_or_else(|| "当前没有可安装的新版本，请先检查更新。".to_owned())?;

    {
        let mut guard = state.installing.lock().unwrap_or_else(|e| e.into_inner());
        if *guard {
            return Err("正在更新中，请稍候。".into());
        }
        *guard = true;
    }

    let emit_app = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        updater::install_update(&info, |progress| {
            emit_visible(&emit_app, "update-progress", progress);
        })
    })
    .await
    .map_err(|e| format!("更新任务异常中断 · {e}"))
    .and_then(|inner| inner);

    match res {
        Ok(()) => {
            // Brief pause so the UI renders the "restarting" state before clean shutdown.
            let exit_jobs = jobs.inner().clone();
            let exit_app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(260));
                if exit_jobs.send(Work::Exit).is_err() {
                    exit_app.exit(0);
                }
            });
            Ok(())
        }
        Err(err) => {
            if let Ok(mut guard) = state.installing.lock() {
                *guard = false;
            }
            emit_visible(
                &app,
                "update-progress",
                updater::UpdateProgress {
                    stage: "error",
                    percent: None,
                    detail: Some(err.clone()),
                },
            );
            Err(err)
        }
    }
}

#[tauri::command]
fn open_release_page(url: String) -> Result<(), String> {
    updater::open_release_page(&url)
}

#[tauri::command]
fn hide_popover(window: tauri::WebviewWindow) {
    let _ = window.hide();
}

#[tauri::command]
fn exit_app(jobs: tauri::State<'_, mpsc::Sender<Work>>, app: AppHandle) {
    // Let any in-flight configuration write finish before exiting.
    if jobs.send(Work::Exit).is_err() {
        bluetooth::shutdown();
        app.exit(0);
    }
}

#[derive(Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Computes the top-left physical position for the tray popover relative to the tray icon rect
/// and the monitor's usable work area (supports top macOS menu bar & bottom Windows taskbar).
fn popover_coords(icon: Area, work: Area, width: f64, height: f64, scale: f64) -> (i32, i32) {
    let margin = 8.0 * scale;
    let gap = 6.0 * scale;
    let ideal_x = icon.x + (icon.w - width) * 0.5;
    let max_x = (work.x + work.w - width - margin).max(work.x + margin);
    let x = ideal_x.clamp(work.x + margin, max_x);

    let icon_cy = icon.y + icon.h * 0.5;
    let work_mid_y = work.y + work.h * 0.5;
    let ideal_y = if icon_cy < work_mid_y {
        (icon.y + icon.h + gap).max(work.y + gap)
    } else {
        (icon.y - height - gap).min(work.y + work.h - height - gap)
    };
    let max_y = (work.y + work.h - height - gap).max(work.y + gap);
    let y = ideal_y.clamp(work.y + gap, max_y);
    (x.round() as i32, y.round() as i32)
}

fn tray_monitor(app: &AppHandle, rect: &tauri::Rect) -> Option<tauri::Monitor> {
    if let Ok(monitors) = app.available_monitors() {
        for monitor in &monitors {
            let scale = monitor.scale_factor();
            let pos = rect.position.to_physical::<f64>(scale);
            let size = rect.size.to_physical::<f64>(scale);
            let cx = pos.x + size.width * 0.5;
            let cy = pos.y + size.height * 0.5;
            let mx = f64::from(monitor.position().x);
            let my = f64::from(monitor.position().y);
            let mw = f64::from(monitor.size().width);
            let mh = f64::from(monitor.size().height);
            if cx >= mx && cx <= mx + mw && cy >= my && cy <= my + mh {
                return Some(monitor.clone());
            }
        }
    }
    app.primary_monitor().ok().flatten()
}

fn popover_position(app: &AppHandle, rect: &tauri::Rect) -> Option<PhysicalPosition<i32>> {
    let monitor = tray_monitor(app, rect)?;
    let scale = monitor.scale_factor();
    let icon_pos = rect.position.to_physical::<f64>(scale);
    let icon_size = rect.size.to_physical::<f64>(scale);
    let wa = monitor.work_area();
    let (x, y) = popover_coords(
        Area {
            x: icon_pos.x,
            y: icon_pos.y,
            w: icon_size.width,
            h: icon_size.height,
        },
        Area {
            x: f64::from(wa.position.x),
            y: f64::from(wa.position.y),
            w: f64::from(wa.size.width),
            h: f64::from(wa.size.height),
        },
        POPOVER_WIDTH * scale,
        POPOVER_HEIGHT * scale,
        scale,
    );
    Some(PhysicalPosition::new(x, y))
}

fn open_panel(app: &AppHandle, show_update: bool) {
    if let Some(popover) = app.get_webview_window("popover") {
        let _ = popover.hide();
    }
    // Creating WebView2 from a synchronous native menu callback can deadlock.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        static PANEL: Mutex<()> = Mutex::new(());
        let _guard = PANEL.lock().unwrap_or_else(|err| err.into_inner());
        let (panel, existed) = match app.get_webview_window("main") {
            Some(panel) => (panel, true),
            None => {
                let config = &app.config().app.windows[0];
                let builder = WebviewWindowBuilder::from_config(&app, config);
                #[cfg(target_os = "macos")]
                let builder = {
                    let mode = app
                        .state::<GlassState>()
                        .0
                        .lock()
                        .map(|g| *g)
                        .unwrap_or(GlassMode::Regular);
                    builder.map(|builder| {
                        let builder = builder
                            .transparent(true)
                            .title_bar_style(tauri::TitleBarStyle::Overlay)
                            .hidden_title(true)
                            .traffic_light_position(tauri::LogicalPosition::new(18.0, 27.5));
                        match macos_effects(mode, None) {
                            Some(effects) => builder.effects(effects),
                            None => builder,
                        }
                    })
                };
                match builder.and_then(|builder| builder.build()) {
                    Ok(panel) => (panel, false),
                    Err(error) => {
                        eprintln!("NeoKey 窗口创建失败: {error}");
                        return;
                    }
                }
            }
        };
        let _ = panel.show();
        if panel.is_minimized().unwrap_or(false) {
            let _ = panel.unminimize();
        }
        let _ = panel.set_focus();
        if existed {
            let _ = panel.emit("panel-shown", ());
            if show_update {
                let _ = panel.emit("open-update-sheet", ());
            }
        } else if show_update {
            let delayed = panel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(450));
                let _ = delayed.emit("open-update-sheet", ());
            });
        }
    });
}

fn toggle_popover(app: &AppHandle, rect: tauri::Rect) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        static POPOVER: Mutex<()> = Mutex::new(());
        let _guard = POPOVER.lock().unwrap_or_else(|err| err.into_inner());

        if let Some(existing) = app.get_webview_window("popover") {
            if existing.is_visible().unwrap_or(false) {
                let _ = existing.hide();
                return;
            }
        }

        // Prevent immediate reopen if right-mouse-down just dismissed the popover on blur.
        if let Ok(mut hidden_at) = POPOVER_HIDDEN_AT.lock() {
            if hidden_at.is_some_and(|t| t.elapsed() < Duration::from_millis(280)) {
                *hidden_at = None;
                return;
            }
            *hidden_at = None;
        }

        let popover = match app.get_webview_window("popover") {
            Some(popover) => popover,
            None => {
                let builder = WebviewWindowBuilder::new(
                    &app,
                    "popover",
                    WebviewUrl::App("popover.html".into()),
                )
                .title("NeoKey")
                .inner_size(POPOVER_WIDTH, POPOVER_HEIGHT)
                .resizable(false)
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .shadow(true)
                .visible_on_all_workspaces(true)
                .accept_first_mouse(true);

                #[cfg(target_os = "macos")]
                let builder = {
                    let mode = app
                        .state::<GlassState>()
                        .0
                        .lock()
                        .map(|g| *g)
                        .unwrap_or(GlassMode::Regular);
                    let builder = builder.transparent(true);
                    match macos_effects(mode, Some(POPOVER_RADIUS)) {
                        Some(effects) => builder.effects(effects),
                        None => builder,
                    }
                };

                match builder.build() {
                    Ok(popover) => popover,
                    Err(error) => {
                        eprintln!("NeoKey 快捷窗口创建失败: {error}");
                        return;
                    }
                }
            }
        };

        if let Some(pos) = popover_position(&app, &rect) {
            let _ = popover.set_position(pos);
        }
        let _ = popover.show();
        let _ = popover.set_focus();
        let _ = popover.emit("popover-shown", ());
    });
}

fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id("neokey")
        .icon(app.default_window_icon().expect("NeoKey 图标").clone())
        .tooltip("NeoKey")
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                match button {
                    MouseButton::Left => open_panel(tray.app_handle(), false),
                    MouseButton::Right => toggle_popover(tray.app_handle(), rect),
                    MouseButton::Middle => {}
                }
            }
        })
        .build(app)?;
    Ok(())
}

/// The window draws its own title bar, so it needs exactly these four operations.
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum WindowAction {
    Drag,
    Minimize,
    Zoom,
    Close,
}

#[tauri::command]
fn window_action(action: WindowAction, window: tauri::WebviewWindow) -> Result<(), String> {
    let result = match action {
        WindowAction::Drag => window.start_dragging(),
        WindowAction::Minimize => window.minimize(),
        WindowAction::Zoom => match window.is_maximized() {
            Ok(true) => window.unmaximize(),
            Ok(false) => window.maximize(),
            Err(error) => Err(error),
        },
        WindowAction::Close => window.close(),
    };
    result.map_err(|error| error.to_string())
}

/// Whether this window is the one in front. The page asks once when it starts, because the
/// focus events fired while it was loading are gone before it can hear them.
#[tauri::command]
fn window_is_focused(window: tauri::WebviewWindow) -> Result<bool, String> {
    window.is_focused().map_err(|error| error.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            open_panel(app, false)
        }))
        .setup(|app| {
            bluetooth::init_storage(app.path().app_local_data_dir().ok());
            let (jobs, receiver) = mpsc::channel();
            app.manage(jobs);
            app.manage(LatestReading(Mutex::new(None)));
            app.manage(GlassState(Mutex::new(GlassMode::Regular)));
            app.manage(UpdateState {
                latest: Mutex::new(None),
                installing: Mutex::new(false),
            });
            match install_tray(app.handle()) {
                Ok(()) => {
                    #[cfg(target_os = "macos")]
                    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
                Err(error) => {
                    eprintln!("NeoKey 托盘不可用: {error}");
                    open_panel(app.handle(), false);
                }
            }
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("keyboard".into())
                .spawn(move || monitor(handle, receiver))?;
            // One-shot quiet GitHub release check shortly after launch; exits immediately after 1 request.
            let update_handle = app.handle().clone();
            std::thread::Builder::new()
                .name("update-check".into())
                .spawn(move || {
                    std::thread::sleep(Duration::from_secs(18));
                    let state = update_handle.state::<UpdateState>();
                    if state.latest.lock().ok().is_some_and(|g| g.is_some()) {
                        return;
                    }
                    let current = update_handle.package_info().version.to_string();
                    if let Ok(info) = updater::check_latest(&current) {
                        if let Ok(mut slot) = state.latest.lock() {
                            if slot.is_none() {
                                *slot = Some(info.clone());
                            }
                        }
                        if info.available {
                            emit_visible(&update_handle, "update-available", &info);
                        }
                    }
                })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            inspect,
            latest_reading,
            list_devices,
            set_glass,
            open_main,
            open_main_update,
            hide_popover,
            exit_app,
            app_version,
            cached_update,
            check_update,
            install_update,
            open_release_page,
            logbook::history,
            window_action,
            window_is_focused
        ])
        // The page greys out its window buttons while another window is frontmost.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.app_handle().tray_by_id("neokey").is_some() && window.hide().is_ok() {
                    api.prevent_close();
                }
            }
            if let tauri::WindowEvent::Focused(focused) = event {
                if window.label() == "popover" {
                    if !focused && window.is_visible().unwrap_or(false) {
                        if let Ok(mut slot) = POPOVER_HIDDEN_AT.lock() {
                            *slot = Some(Instant::now());
                        }
                        let _ = window.hide();
                    }
                } else if let Some(webview) = window.get_webview_window(window.label()) {
                    let _ = webview.eval(format!(
                        "document.documentElement.classList.toggle('inactive', {})",
                        !focused
                    ));
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("NeoKey 启动失败")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                bluetooth::shutdown();
            }
            // Finder may reopen the running app without starting a second process.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                open_panel(_app, false);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popover_anchors_below_macos_menu_bar_and_clamps_right_edge() {
        let work = Area {
            x: 0.0,
            y: 76.0,
            w: 3024.0,
            h: 1888.0,
        };
        let icon = Area {
            x: 2900.0,
            y: 0.0,
            w: 48.0,
            h: 76.0,
        };
        let (x, y) = popover_coords(icon, work, 616.0, 672.0, 2.0);
        // Right-clamped: 3024 - 616 - 16 = 2392
        assert_eq!(x, 2392);
        // 6pt (=12px) below menu bar
        assert_eq!(y, 88);
    }

    #[test]
    fn popover_anchors_above_windows_bottom_taskbar() {
        let work = Area {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1032.0,
        };
        let icon = Area {
            x: 1740.0,
            y: 1032.0,
            w: 24.0,
            h: 48.0,
        };
        let (x, y) = popover_coords(icon, work, 308.0, 336.0, 1.0);
        // Centered under icon: 1740 + (24 - 308)/2 = 1598 (within 1920 - 308 - 8 = 1604)
        assert_eq!(x, 1598);
        // 6px above taskbar: 1032 - 336 - 6 = 690
        assert_eq!(y, 690);
    }

    #[test]
    fn background_offline_polling_backs_off_gradually() {
        assert_eq!(offline_backoff_secs(1, true), 60);
        assert_eq!(offline_backoff_secs(2, true), 120);
        assert_eq!(offline_backoff_secs(3, true), 300);
        assert_eq!(offline_backoff_secs(10, true), 300);
        assert_eq!(offline_backoff_secs(5, false), 60);
    }
}
