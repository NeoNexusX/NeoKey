#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bluetooth;
mod devices;
mod keyboard;
mod logbook;

use keyboard::{DeviceChoice, Request};
use std::{
    sync::{mpsc, Mutex},
    time::Duration,
};
use tauri::{
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WebviewWindowBuilder,
};

type Reading = Result<logbook::Reading, String>;

enum Work {
    Inspect {
        device_id: Option<String>,
        request: Option<Request>,
        refresh: bool,
        reply: tauri::async_runtime::Sender<Reading>,
    },
    Exit,
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum GlassMode {
    Regular,
    Clear,
    Frosted,
    Solid,
}

#[cfg(target_os = "macos")]
fn macos_effects(mode: GlassMode) -> Option<tauri::utils::config::WindowEffectsConfig> {
    use tauri::window::{Effect, EffectState, EffectsBuilder};
    match mode {
        GlassMode::Regular => Some(
            EffectsBuilder::new()
                .effects([Effect::LiquidGlassRegular, Effect::Sidebar])
                .state(EffectState::Active)
                .build(),
        ),
        GlassMode::Clear => Some(
            EffectsBuilder::new()
                .effects([Effect::LiquidGlassClear, Effect::HudWindow])
                .state(EffectState::Active)
                .build(),
        ),
        GlassMode::Frosted => Some(
            EffectsBuilder::new()
                .effects([Effect::HudWindow, Effect::Sidebar])
                .state(EffectState::Active)
                .build(),
        ),
        GlassMode::Solid => None,
    }
}

// One worker owns all HID & Bluetooth transactions, even before the first panel is opened.
// Each manual read or write starts a fresh sampling interval.
fn monitor(app: AppHandle, jobs: mpsc::Receiver<Work>) {
    let mut wait = Duration::ZERO;
    let mut active_id: Option<String> = None;

    loop {
        let (device_id, request, refresh, reply) = match jobs.recv_timeout(wait) {
            Ok(Work::Inspect {
                device_id,
                request,
                refresh,
                reply,
            }) => {
                if let Some(ref id) = device_id {
                    active_id = Some(id.clone());
                }
                (
                    device_id.or_else(|| active_id.clone()),
                    request,
                    refresh,
                    Some(reply),
                )
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (active_id.clone(), None, true, None),
            Ok(Work::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                app.exit(0);
                return;
            }
        };

        let result = devices::inspect_device(device_id.as_deref(), request, refresh)
            .map(|(choices, device)| logbook::capture(&app, choices, device));

        let (seconds, tooltip) = match &result {
            Ok(reading) => {
                let device = &reading.device;
                active_id = Some(device.id.clone());
                let interval = if device.wireless { 600 } else { 120 };
                let tail = match device.level {
                    Some(level) => format!("{level}%"),
                    None => "已连接".to_owned(),
                };
                (
                    interval,
                    format!("NeoKey · {} · {} · {tail}", device.name, device.transport),
                )
            }
            Err(_) => (60, "NeoKey · 键盘未连接".to_owned()),
        };
        wait = Duration::from_secs(seconds);
        if let Some(tray) = app.tray_by_id("neokey") {
            let _ = tray.set_tooltip(Some(tooltip));
        }
        if let Some(reply) = reply {
            let _ = reply.try_send(result);
        } else if let Some(panel) = app.get_webview_window("main") {
            let _ = panel.emit("keyboard-sample", &result);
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
async fn list_devices() -> Vec<DeviceChoice> {
    tauri::async_runtime::spawn_blocking(|| devices::discover_all(true).2)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn set_glass(mode: GlassMode, window: tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    window
        .set_effects(macos_effects(mode))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (mode, window);
    Ok(())
}

fn open_panel(app: &AppHandle) {
    // Creating WebView2 from a synchronous native menu callback can deadlock.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        static PANEL: Mutex<()> = Mutex::new(());
        let _guard = PANEL.lock().unwrap_or_else(|err| err.into_inner());
        let panel = match app.get_webview_window("main") {
            Some(panel) => panel,
            None => {
                let config = &app.config().app.windows[0];
                let builder = WebviewWindowBuilder::from_config(&app, config);
                #[cfg(target_os = "macos")]
                let builder = builder.map(|builder| {
                    let builder = builder
                        .transparent(true)
                        .title_bar_style(tauri::TitleBarStyle::Overlay)
                        .hidden_title(true)
                        .traffic_light_position(tauri::LogicalPosition::new(18.0, 36.0));
                    match macos_effects(GlassMode::Regular) {
                        Some(effects) => builder.effects(effects),
                        None => builder,
                    }
                });
                match builder.and_then(|builder| builder.build()) {
                    Ok(panel) => panel,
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
    });
}

fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text("open", "打开 NeoKey")
        .separator()
        .text("exit", "退出 NeoKey")
        .build()?;
    TrayIconBuilder::with_id("neokey")
        .icon(app.default_window_icon().expect("NeoKey 图标").clone())
        .tooltip("NeoKey")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => open_panel(app),
            // Let any in-flight configuration write finish before exiting.
            "exit" if app.state::<mpsc::Sender<Work>>().send(Work::Exit).is_err() => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_panel(tray.app_handle());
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
            open_panel(app)
        }))
        .setup(|app| {
            let (jobs, receiver) = mpsc::channel();
            app.manage(jobs);
            match install_tray(app.handle()) {
                Ok(()) => {
                    #[cfg(target_os = "macos")]
                    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
                Err(error) => {
                    eprintln!("NeoKey 托盘不可用: {error}");
                    open_panel(app.handle());
                }
            }
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("keyboard".into())
                .spawn(move || monitor(handle, receiver))?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            inspect,
            list_devices,
            set_glass,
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
                if let Some(webview) = window.get_webview_window(window.label()) {
                    let _ = webview.eval(format!(
                        "document.documentElement.classList.toggle('inactive', {})",
                        !focused
                    ));
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("NeoKey 启动失败")
        .run(|_app, _event| {
            // Finder may reopen the running app without starting a second process.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                open_panel(_app);
            }
        });
}
