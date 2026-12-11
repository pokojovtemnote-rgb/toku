use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewWindow, Window, WindowEvent, Wry};
use tauri_plugin_global_shortcut::{Code, GlobalShortcut, Modifiers, Shortcut, ShortcutState};

use crate::error::{AppError, AppResult};
use crate::state::AppState;

const WINDOW_ID: &str = "main";
const TRAY_ID: &str = "toku-tray";
const FOCUS_COMPOSER: &str = "toku-desktop-focus-composer";
const NEW_CHAT: &str = "toku-desktop-new-chat";
const TRAY_STATUS: &str = "toku-desktop-tray-status";
const RUNNING: u8 = 0;
const SHUTTING_DOWN: u8 = 1;
const READY_TO_EXIT: u8 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum HotkeyPreset {
    #[default]
    #[serde(rename = "altSpace")]
    Alt,
    #[serde(rename = "ctrlShiftSpace")]
    CtrlShift,
    #[serde(rename = "ctrlAltSpace")]
    CtrlAlt,
}

impl HotkeyPreset {
    fn shortcut(self) -> Shortcut {
        let modifiers = match self {
            Self::Alt => Modifiers::ALT,
            Self::CtrlShift => Modifiers::CONTROL | Modifiers::SHIFT,
            Self::CtrlAlt => Modifiers::CONTROL | Modifiers::ALT,
        };
        Shortcut::new(Some(modifiers), Code::Space)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct DesktopSettings {
    pub hotkey_enabled: bool,
    pub hotkey_preset: HotkeyPreset,
    pub close_to_tray: bool,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            hotkey_enabled: true,
            hotkey_preset: HotkeyPreset::Alt,
            close_to_tray: false,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum HotkeyStatus {
    Registered,
    Conflict,
    Disabled,
    Unavailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopStatus {
    settings: DesktopSettings,
    hotkey_status: HotkeyStatus,
    tray_available: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayLabels {
    toggle: String,
    new_chat: String,
    quit: String,
}

struct TrayMenu {
    toggle: MenuItem<Wry>,
    new_chat: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

#[derive(Default)]
struct DesktopRuntime {
    binding: Mutex<Option<HotkeyPreset>>,
    shortcut_id: AtomicU32,
    tray: Mutex<Option<TrayMenu>>,
    tray_available: AtomicBool,
    exit_phase: AtomicU8,
}

pub(crate) fn initialize(app: &AppHandle) {
    app.manage(DesktopRuntime::default());
    #[cfg(target_os = "linux")]
    if !x11_shortcuts_available(None) {
        return;
    }
    let plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            // X11 dispatches shortcuts from the same worker that registers
            // them. Hand off without waiting for any GUI operation.
            let shortcut_id = shortcut.id();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let state = handle.state::<DesktopRuntime>();
                if state.shortcut_id.load(Ordering::Acquire) == shortcut_id
                    && state.exit_phase.load(Ordering::Acquire) == RUNNING
                {
                    toggle_window(&handle, Some(FOCUS_COMPOSER));
                }
            });
        })
        .build();
    let _ = app.plugin(plugin);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = desktop_settings_get(app).await;
    });
}

#[cfg(target_os = "linux")]
fn x11_shortcuts_available(display: Option<&str>) -> bool {
    use x11rb::protocol::xkb::ConnectionExt;

    let Ok((connection, _)) = x11rb::connect(display) else {
        return false;
    };
    connection
        .xkb_use_extension(1, 0)
        .is_ok_and(|request| request.reply().is_ok_and(|reply| reply.supported))
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    #[test]
    fn unavailable_x11_does_not_enable_global_shortcuts() {
        assert!(!super::x11_shortcuts_available(Some("not-an-x11-display")));
    }
}

fn update_settings(app: &AppHandle, update: Option<DesktopSettings>) -> AppResult<DesktopStatus> {
    let runtime = app.state::<DesktopRuntime>();
    let mut binding = runtime
        .binding
        .lock()
        .map_err(|_| AppError::internal("Desktop shortcut state is unavailable"))?;
    let db = &app.state::<AppState>().db;
    let settings = match update {
        Some(settings) => {
            db.save_desktop_settings(settings)?;
            settings
        }
        None => db.load_desktop_settings()?,
    };
    let hotkey_status = register_hotkey(app, &runtime, &mut binding, settings);
    Ok(DesktopStatus {
        settings,
        hotkey_status,
        tray_available: runtime.tray_available.load(Ordering::Acquire),
    })
}

fn register_hotkey(
    app: &AppHandle,
    runtime: &DesktopRuntime,
    binding: &mut Option<HotkeyPreset>,
    settings: DesktopSettings,
) -> HotkeyStatus {
    let requested = settings.hotkey_enabled.then_some(settings.hotkey_preset);
    if requested.is_some() && requested == *binding {
        if let Some(preset) = requested {
            runtime
                .shortcut_id
                .store(preset.shortcut().id(), Ordering::Release);
        }
        return HotkeyStatus::Registered;
    }
    runtime.shortcut_id.store(0, Ordering::Release);
    let stopped_status = if requested.is_some() {
        HotkeyStatus::Unavailable
    } else {
        HotkeyStatus::Disabled
    };
    let Some(manager) = app.try_state::<GlobalShortcut<Wry>>() else {
        return stopped_status;
    };
    if let Some(old) = binding {
        if manager.unregister(old.shortcut()).is_err() {
            return stopped_status;
        }
        *binding = None;
    }
    let Some(preset) = requested else {
        return HotkeyStatus::Disabled;
    };
    let shortcut = preset.shortcut();
    match manager.register(shortcut) {
        Ok(()) => {
            *binding = Some(preset);
            runtime.shortcut_id.store(shortcut.id(), Ordering::Release);
            HotkeyStatus::Registered
        }
        Err(tauri_plugin_global_shortcut::Error::GlobalHotkey(_)) => HotkeyStatus::Conflict,
        Err(_) => HotkeyStatus::Unavailable,
    }
}

#[tauri::command]
pub(crate) async fn desktop_settings_get(app: AppHandle) -> AppResult<DesktopStatus> {
    update_settings(&app, None)
}

#[tauri::command]
pub(crate) async fn desktop_settings_set(
    app: AppHandle,
    settings: DesktopSettings,
) -> AppResult<DesktopStatus> {
    update_settings(&app, Some(settings))
}

#[tauri::command]
pub(crate) async fn desktop_set_tray_labels(app: AppHandle, labels: TrayLabels) -> AppResult<bool> {
    let runtime = app.state::<DesktopRuntime>();
    let available = configure_tray(&app, &runtime, labels).is_ok();
    runtime.tray_available.store(available, Ordering::Release);
    let _ = app.emit_to(WINDOW_ID, TRAY_STATUS, available);
    Ok(available)
}

fn configure_tray(
    app: &AppHandle,
    runtime: &DesktopRuntime,
    labels: TrayLabels,
) -> tauri::Result<()> {
    let mut tray = runtime
        .tray
        .lock()
        .map_err(|_| tauri::Error::FailedToReceiveMessage)?;
    if let Some(items) = tray.as_ref() {
        items.toggle.set_text(labels.toggle)?;
        items.new_chat.set_text(labels.new_chat)?;
        items.quit.set_text(labels.quit)?;
        return Ok(());
    }

    let toggle = MenuItem::with_id(app, "tray-toggle", labels.toggle, true, None::<&str>)?;
    let new_chat = MenuItem::with_id(app, "tray-new-chat", labels.new_chat, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", labels.quit, true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&toggle, &new_chat, &separator, &quit])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-toggle" => toggle_window(app, None),
            "tray-new-chat" => {
                if let Some(window) = app.get_webview_window(WINDOW_ID) {
                    show_window(&window, Some(NEW_CHAT));
                }
            }
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                if let Some(window) = tray.app_handle().get_webview_window(WINDOW_ID) {
                    show_window(&window, None);
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    *tray = Some(TrayMenu {
        toggle,
        new_chat,
        quit,
    });
    Ok(())
}

fn show_window(window: &WebviewWindow, event: Option<&str>) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    if let Some(event) = event {
        let _ = window.emit(event, ());
    }
}

fn toggle_window(app: &AppHandle, focus_event: Option<&str>) {
    let Some(window) = app.get_webview_window(WINDOW_ID) else {
        return;
    };
    if window.is_visible().unwrap_or(false)
        && !window.is_minimized().unwrap_or(false)
        && (focus_event.is_none() || window.is_focused().unwrap_or(false))
    {
        let _ = window.hide();
    } else {
        show_window(&window, focus_event);
    }
}

#[tauri::command]
pub(crate) fn desktop_quit(app: AppHandle) {
    app.exit(0);
}

pub(crate) fn window_event(window: &Window, event: &WindowEvent) {
    if window.label() != WINDOW_ID {
        return;
    }
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let runtime = window.state::<DesktopRuntime>();
            if runtime.tray_available.load(Ordering::Acquire)
                && state
                    .db
                    .load_desktop_settings()
                    .is_ok_and(|settings| settings.close_to_tray)
                && window.hide().is_ok()
            {
                return;
            }
            window.app_handle().exit(0);
        }
        WindowEvent::Destroyed => state.chat.close_window(window.label()),
        _ => {}
    }
}

pub(crate) fn run_event(app: &AppHandle, event: RunEvent) {
    let RunEvent::ExitRequested { api, code, .. } = event else {
        return;
    };
    let runtime = app.state::<DesktopRuntime>();
    if runtime.exit_phase.load(Ordering::Acquire) == READY_TO_EXIT {
        return;
    }
    api.prevent_exit();
    if runtime
        .exit_phase
        .compare_exchange(RUNNING, SHUTTING_DOWN, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        tokio::join!(
            state.engine.shutdown(),
            state.chat.shutdown(),
            state.tools.shutdown_mcp()
        );
        app.state::<DesktopRuntime>()
            .exit_phase
            .store(READY_TO_EXIT, Ordering::Release);
        app.exit(code.unwrap_or(0));
    });
}
