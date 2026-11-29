// Prism desktop app: a thin Tauri shell around `prism-core`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as _};
use tauri_plugin_updater::UpdaterExt;

/// Passed by the autostart entry: start hidden in the tray, already hosting.
const LOGIN_ARG: &str = "--minimized";

use prism_core::{config::pretty_id, security::fingerprint_hex, Core, HistoryEntry, HostStatus, Peer, SessionInfo, Settings};
use prism_proto::{Os, Quality, StreamSettings};

struct AppState {
    core: Arc<Core>,
    sessions: Mutex<HashMap<u64, SessionInfo>>,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
struct Overview {
    id: String,
    id_pretty: String,
    name: String,
    os: &'static str,
    password: String,
    has_permanent_password: bool,
    fingerprint: String,
    address: Option<String>,
    host: HostStatus,
    settings: SettingsView,
    permissions: prism_platform::Permissions,
    version: &'static str,
}

/// Settings as shown to the UI (the permanent password itself stays in Rust).
#[derive(Serialize)]
struct SettingsView {
    port: u16,
    hosting_enabled: bool,
    rotate_password: bool,
    discoverable: bool,
    default_quality: Quality,
    default_fps: u8,
    auto_swap_ctrl_cmd: bool,
    sync_clipboard: bool,
    device_name: Option<String>,
    ask_before_accept: bool,
    keep_in_tray: bool,
    keep_awake: bool,
    relay_server: Option<String>,
    /// Lives in the OS (login item), not in our config.
    open_at_login: bool,
}

impl From<Settings> for SettingsView {
    fn from(s: Settings) -> Self {
        Self {
            port: s.port,
            hosting_enabled: s.hosting_enabled,
            rotate_password: s.rotate_password,
            discoverable: s.discoverable,
            default_quality: s.default_quality,
            default_fps: s.default_fps,
            auto_swap_ctrl_cmd: s.auto_swap_ctrl_cmd,
            sync_clipboard: s.sync_clipboard,
            device_name: s.device_name,
            ask_before_accept: s.ask_before_accept,
            keep_in_tray: s.keep_in_tray,
            keep_awake: s.keep_awake,
            relay_server: s.relay_server,
            open_at_login: false,
        }
    }
}

fn settings_view(app: &AppHandle, s: Settings) -> SettingsView {
    SettingsView { open_at_login: app.autolaunch().is_enabled().unwrap_or(false), ..s.into() }
}

#[derive(Deserialize)]
struct SettingsPatch {
    port: Option<u16>,
    hosting_enabled: Option<bool>,
    rotate_password: Option<bool>,
    discoverable: Option<bool>,
    default_quality: Option<Quality>,
    default_fps: Option<u8>,
    auto_swap_ctrl_cmd: Option<bool>,
    sync_clipboard: Option<bool>,
    device_name: Option<String>,
    ask_before_accept: Option<bool>,
    keep_in_tray: Option<bool>,
    keep_awake: Option<bool>,
    /// `Some("")` turns internet access off.
    relay_server: Option<String>,
    /// `Some("")` clears the permanent password.
    permanent_password: Option<String>,
    open_at_login: Option<bool>,
}

/// The address other devices on this network would use. Opening a UDP
/// "connection" sends nothing; it only asks the OS which interface it'd use.
fn primary_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

#[tauri::command]
fn get_overview(app: AppHandle, state: State<'_, AppState>) -> Overview {
    let core = &state.core;
    let settings = core.store.settings();
    Overview {
        id: core.store.device_id(),
        id_pretty: pretty_id(&core.store.device_id()),
        name: core.store.device_name(),
        os: Os::current().as_str(),
        password: core.host.otp(),
        has_permanent_password: settings.permanent_password.as_deref().is_some_and(|p| !p.is_empty()),
        fingerprint: fingerprint_hex(&core.store.cert_der),
        address: primary_ip(),
        host: core.host.status(),
        settings: settings_view(&app, settings),
        permissions: prism_platform::permissions(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
fn regenerate_password(state: State<'_, AppState>) -> String {
    state.core.host.regenerate_otp()
}

#[tauri::command]
async fn update_settings(app: AppHandle, state: State<'_, AppState>, patch: SettingsPatch) -> Res<SettingsView> {
    if let Some(pw) = &patch.permanent_password {
        if !pw.is_empty() && pw.chars().count() < 8 {
            return Err("A permanent password needs at least 8 characters.".into());
        }
    }
    if let Some(on) = patch.open_at_login {
        let autolaunch = app.autolaunch();
        if on { autolaunch.enable() } else { autolaunch.disable() }.map_err(|e| format!("Couldn't change the startup setting: {e}"))?;
    }
    let restart_needed =
        patch.port.is_some() || patch.hosting_enabled.is_some() || patch.discoverable.is_some() || patch.device_name.is_some() || patch.relay_server.is_some();
    let power_changed = patch.keep_awake.is_some();
    let s = state
        .core
        .store
        .update_settings(|s| {
            if let Some(v) = patch.port {
                s.port = v;
            }
            if let Some(v) = patch.hosting_enabled {
                s.hosting_enabled = v;
            }
            if let Some(v) = patch.rotate_password {
                s.rotate_password = v;
            }
            if let Some(v) = patch.discoverable {
                s.discoverable = v;
            }
            if let Some(v) = patch.default_quality {
                s.default_quality = v;
            }
            if let Some(v) = patch.default_fps {
                s.default_fps = v.clamp(15, 120);
            }
            if let Some(v) = patch.auto_swap_ctrl_cmd {
                s.auto_swap_ctrl_cmd = v;
            }
            if let Some(v) = patch.sync_clipboard {
                s.sync_clipboard = v;
            }
            if let Some(v) = &patch.device_name {
                s.device_name = Some(v.trim().to_string()).filter(|n| !n.is_empty());
            }
            if let Some(v) = patch.ask_before_accept {
                s.ask_before_accept = v;
            }
            if let Some(v) = patch.keep_in_tray {
                s.keep_in_tray = v;
            }
            if let Some(v) = patch.keep_awake {
                s.keep_awake = v;
            }
            if let Some(v) = &patch.relay_server {
                s.relay_server = Some(v.trim().to_string()).filter(|v| !v.is_empty());
            }
            if let Some(v) = &patch.permanent_password {
                s.permanent_password = Some(v.clone()).filter(|p| !p.is_empty());
            }
        })
        .map_err(err)?;
    if restart_needed {
        state.core.apply_settings().map_err(err)?;
    } else if power_changed {
        state.core.host.refresh_power();
    }
    Ok(settings_view(&app, s))
}

#[derive(Serialize)]
struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Res<Option<UpdateInfo>> {
    let update = app.updater().map_err(err)?.check().await.map_err(|e| format!("Couldn't check for updates: {e}"))?;
    Ok(update.map(|u| UpdateInfo { version: u.version, notes: u.body }))
}

/// Downloads the signed update, installs it and restarts Prism.
#[tauri::command]
async fn install_update(app: AppHandle) -> Res<()> {
    let Some(update) = app.updater().map_err(err)?.check().await.map_err(err)? else {
        return Err("Prism is already up to date.".into());
    };
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| format!("Update failed: {e}"))?;
    if let Some(state) = app.try_state::<AppState>() {
        state.core.shutdown();
    }
    app.restart();
}

#[tauri::command]
fn trust_device(state: State<'_, AppState>, id: String, fingerprint: String) {
    state.core.store.remember_host(&id, &fingerprint);
}

#[tauri::command]
fn get_history(state: State<'_, AppState>) -> Vec<HistoryEntry> {
    state.core.store.history()
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) {
    state.core.store.clear_history();
}

#[tauri::command]
fn get_peers(state: State<'_, AppState>) -> Vec<Peer> {
    state.core.discovery.as_ref().map(|d| d.peers()).unwrap_or_default()
}

#[tauri::command]
async fn connect(app: AppHandle, state: State<'_, AppState>, target: String, password: String, quality: Option<Quality>, fps: Option<u8>) -> Res<SessionInfo> {
    let defaults = state.core.store.settings();
    let settings = StreamSettings {
        display: 0,
        max_fps: fps.unwrap_or(defaults.default_fps).clamp(15, 120),
        quality: quality.unwrap_or(defaults.default_quality),
        swap_ctrl_cmd: false,
        allow_input: true,
    };
    let info = state.core.viewers.connect(&target, &password, settings).await.map_err(|e| format!("{e:#}"))?;
    state.sessions.lock().insert(info.session_id, info.clone());

    let label = format!("session-{}", info.session_id);
    let window = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(format!("session.html?id={}", info.session_id).into()))
        .title(format!("{} — Prism", info.peer_name))
        .inner_size(1440.0, 900.0)
        .min_inner_size(640.0, 400.0)
        .center()
        .focused(true);
    // Same in-app title bar as the main window: frameless on Windows,
    // native traffic lights over the content on macOS.
    #[cfg(target_os = "macos")]
    let window = window.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let window = window.decorations(false);
    let window = window.build().map_err(err)?;
    let core = state.core.clone();
    let id = info.session_id;
    window.on_window_event(move |e| {
        if matches!(e, WindowEvent::Destroyed) {
            core.viewers.disconnect(id);
        }
    });
    Ok(info)
}

#[tauri::command]
fn get_session(state: State<'_, AppState>, id: u64) -> Res<SessionInfo> {
    state.sessions.lock().get(&id).cloned().ok_or_else(|| "Session not found".to_string())
}

#[tauri::command]
fn disconnect_session(state: State<'_, AppState>, id: u64) {
    state.core.viewers.disconnect(id);
}

#[tauri::command]
fn end_incoming(state: State<'_, AppState>) {
    state.core.host.kick();
}

#[tauri::command]
fn wake_device(state: State<'_, AppState>, target: String) -> Res<()> {
    state.core.viewers.wake(&target).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn respond_request(state: State<'_, AppState>, request_id: u64, allow: bool) {
    state.core.host.respond(request_id, allow);
}

#[tauri::command]
fn set_input_blocked(state: State<'_, AppState>, blocked: bool) {
    state.core.host.set_input_blocked(blocked);
}

/// Sends files to the other side: the host of an outgoing session (`id`), or the
/// viewer connected to this device. Without `paths` it asks with a file picker.
/// Async so it runs on the Tokio runtime the transfers are spawned on.
#[tauri::command]
async fn send_files(app: AppHandle, state: State<'_, AppState>, id: Option<u64>, paths: Option<Vec<String>>) -> Res<usize> {
    use tauri_plugin_dialog::DialogExt;
    let paths: Vec<std::path::PathBuf> = match paths {
        Some(p) => p.into_iter().map(Into::into).collect(),
        None => {
            let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_title("Send files").blocking_pick_files()).await.map_err(err)?;
            picked.unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect()
        }
    };
    if paths.is_empty() {
        return Ok(0);
    }
    let n = paths.len();
    match id {
        Some(id) => state.core.viewers.send_files(id, paths),
        None => state.core.host.send_files(paths),
    }
    .map_err(|e| format!("{e:#}"))?;
    Ok(n)
}

/// Shows a received file in Explorer / Finder. Only files Prism saved.
#[tauri::command]
fn reveal_file(path: String) -> Res<()> {
    let path = std::path::PathBuf::from(path);
    if !path.starts_with(prism_core::transfer::download_dir()) {
        return Err("Not a received file".into());
    }
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg("-R").arg(&path).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(&path)).spawn();
    r.map(|_| ()).map_err(err)
}

#[tauri::command]
fn show_main(app: AppHandle) {
    show_main_window(&app);
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn build_tray(app: &tauri::App, core: Arc<Core>) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open = MenuItem::with_id(app, "open", "Open Prism", true, None::<&str>)?;
    let copy = MenuItem::with_id(app, "copy", "Copy my ID", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Prism", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &copy, &sep, &quit])?;
    let mut tray = TrayIconBuilder::with_id("prism")
        .tooltip(format!("Prism — ID {}", pretty_id(&core.store.device_id())))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| match ev.id.as_ref() {
            "open" => show_main_window(app),
            "copy" => {
                let mut cb = prism_platform::Clipboard::new();
                cb.set_text(&pretty_id(&core.store.device_id()));
            }
            "quit" => {
                core.shutdown();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[tauri::command]
fn request_permissions() -> prism_platform::Permissions {
    prism_platform::request_permissions();
    prism_platform::permissions()
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,mdns_sd=warn,quinn=warn".into()))
        .init();

    let core = match Core::new(None) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            eprintln!("Prism failed to start: {e:#}");
            std::process::exit(1);
        }
    };

    tauri::Builder::default()
        // Two instances would fight over the port and the screen capture;
        // a second launch just brings the running window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![LOGIN_ARG])))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState { core: core.clone(), sessions: Mutex::new(HashMap::new()) })
        .setup(move |app| {
            // On macOS, ask for Accessibility up front (shows the system
            // prompt only if it's missing) so the Mac can actually be controlled.
            #[cfg(target_os = "macos")]
            {
                prism_platform::prompt_accessibility();
            }
            let tray_ok = build_tray(app, core.clone()).map_err(|e| tracing::warn!("tray unavailable: {e}")).is_ok();
            // Launched at login: stay in the tray. Without a tray, always show the window.
            if !tray_ok || !std::env::args().any(|a| a == LOGIN_ARG) {
                show_main_window(app.handle());
            }
            let handle = app.handle().clone();
            let core = core.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = core.apply_settings() {
                    tracing::warn!("hosting unavailable: {e:#}");
                }
                let mut rx = core.events.subscribe();
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            if let prism_core::CoreEvent::OutgoingEnded { session_id, .. } = &ev {
                                if let Some(state) = handle.try_state::<AppState>() {
                                    state.sessions.lock().remove(session_id);
                                }
                            }
                            let _ = handle.emit("core", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    // Stay reachable: hide to the tray instead of quitting.
                    if let Some(state) = window.try_state::<AppState>() {
                        let s = state.core.store.settings();
                        if s.keep_in_tray && s.hosting_enabled {
                            api.prevent_close();
                            let _ = window.hide();
                            return;
                        }
                    }
                }
            }
            if window.label() == "main" && matches!(event, WindowEvent::Destroyed) {
                if let Some(state) = window.try_state::<AppState>() {
                    state.core.shutdown();
                }
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_overview,
            regenerate_password,
            update_settings,
            get_history,
            clear_history,
            get_peers,
            connect,
            get_session,
            disconnect_session,
            end_incoming,
            request_permissions,
            respond_request,
            wake_device,
            set_input_blocked,
            show_main,
            check_update,
            install_update,
            trust_device,
            send_files,
            reveal_file,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Prism");
}
