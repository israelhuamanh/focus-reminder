// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod calendar;
mod notion;
mod scheduler;
mod settings;

use auth::AuthManager;
use calendar::CalendarClient;
use notion::{NotionClient, NotionDatabaseSchema, NotionDatabaseSummary};
use scheduler::{SchedulerState, SyncReport};
use serde::Serialize;
use settings::{AppSettings, SettingsManager};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder,
};

struct AppState {
    settings: SettingsManager,
    auth: AuthManager,
    scheduler: SchedulerState,
}

#[derive(Debug, Serialize)]
struct ConnectionStatusPayload {
    settings: AppSettings,
    google_connected: bool,
    notion_connected: bool,
}

/// Opens (or focuses if already open) the lightweight Apple HIG Settings window on demand.
/// When closed by the user, the WebView is destroyed so background RAM usage stays minimal.
fn open_settings_window(app: &AppHandle) {
    if let Some(existing) = app.get_webview_window("settings") {
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        return;
    }

    let builder = WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("settings.html".into()),
    )
    .title("Configuración de Focus Reminder")
    .inner_size(640.0, 620.0)
    .min_inner_size(540.0, 520.0)
    .resizable(true)
    .maximizable(false) // Apple HIG settings.md: Settings windows dim/disable maximize
    .center()
    .focused(true);

    if let Err(e) = builder.build() {
        eprintln!("[Settings] Error creando ventana de configuración: {}", e);
    }
}

// -----------------------------------------------------------------------------
// Tauri IPC Commands — Overlay Actions
// -----------------------------------------------------------------------------

#[tauri::command]
async fn dismiss_reminder(state: State<'_, AppState>, _id: Option<String>) -> Result<(), String> {
    println!("[IPC] Descartar / Completar recordatorio recibido.");
    state.scheduler.dismiss_active().await
}

#[tauri::command]
async fn snooze_reminder(
    state: State<'_, AppState>,
    _id: Option<String>,
    minutes: Option<u64>,
) -> Result<(), String> {
    let mins = minutes.unwrap_or(10);
    println!("[IPC] Posponer recordatorio por {} minutos.", mins);
    state.scheduler.snooze_active(mins).await;
    Ok(())
}

#[tauri::command]
async fn test_trigger(state: State<'_, AppState>, source: Option<String>) -> Result<(), String> {
    let mut test_event = CalendarClient::create_test_event();
    if source.as_deref() == Some("notion") {
        test_event.summary = "Entregar propuesta de arquitectura en Notion".to_string();
        test_event.calendar_name = "Notion • Mis Tareas".to_string();
        test_event.location = Some("notion.so/Mis-Tareas".to_string());
        test_event.color = "#ff9f0a".to_string();
    }
    state.scheduler.trigger_overlay(test_event).await;
    Ok(())
}

// -----------------------------------------------------------------------------
// Tauri IPC Commands — Settings, Google Calendar & Notion Connections
// -----------------------------------------------------------------------------

#[tauri::command]
async fn get_connection_status(
    state: State<'_, AppState>,
) -> Result<ConnectionStatusPayload, String> {
    let current = state.settings.get().await;
    let google_connected = state.auth.is_authenticated().await;
    let notion_connected =
        !current.notion_token.trim().is_empty() && !current.notion_database_id.trim().is_empty();

    Ok(ConnectionStatusPayload {
        settings: current,
        google_connected,
        notion_connected,
    })
}

#[tauri::command]
async fn save_app_settings(
    state: State<'_, AppState>,
    new_settings: AppSettings,
) -> Result<SyncReport, String> {
    state.settings.update(new_settings).await?;
    state.scheduler.sync_and_schedule().await
}

#[tauri::command]
async fn connect_google(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<String, String> {
    // Save updated OAuth credentials first if provided in the UI
    if let (Some(cid), Some(csec)) = (client_id, client_secret) {
        if !cid.trim().is_empty() && !csec.trim().is_empty() {
            let mut cfg = state.settings.get().await;
            cfg.google_client_id = cid.trim().to_string();
            cfg.google_client_secret = csec.trim().to_string();
            cfg.google_enabled = true;
            state.settings.update(cfg).await?;
        }
    }

    state.auth.start_oauth_flow(app).await?;
    Ok("Se abrió tu navegador para iniciar sesión con Google.".to_string())
}

#[tauri::command]
async fn disconnect_google(state: State<'_, AppState>) -> Result<(), String> {
    state.auth.disconnect().await;
    Ok(())
}

#[tauri::command]
async fn connect_notion_oauth(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<String, String> {
    if let (Some(cid), Some(csec)) = (client_id, client_secret) {
        if !cid.trim().is_empty() && !csec.trim().is_empty() {
            let mut cfg = state.settings.get().await;
            cfg.notion_oauth_client_id = cid.trim().to_string();
            cfg.notion_oauth_client_secret = csec.trim().to_string();
            state.settings.update(cfg).await?;
        }
    }

    NotionClient::start_oauth_flow(app, state.settings.clone()).await?;
    Ok("Se abrió tu navegador para autorizar Notion.".to_string())
}

#[tauri::command]
async fn list_notion_databases(
    state: State<'_, AppState>,
    token: String,
) -> Result<Vec<NotionDatabaseSummary>, String> {
    state
        .scheduler
        .notion_client()
        .list_databases(&token)
        .await
}

#[tauri::command]
async fn inspect_notion_database(
    state: State<'_, AppState>,
    token: String,
    database_input: String,
) -> Result<NotionDatabaseSchema, String> {
    state
        .scheduler
        .notion_client()
        .get_database_schema(&token, &database_input)
        .await
}

#[tauri::command]
async fn sync_calendar(state: State<'_, AppState>) -> Result<SyncReport, String> {
    println!("[IPC] Sincronización manual solicitada.");
    state.scheduler.sync_and_schedule().await
}

// -----------------------------------------------------------------------------
// Main Application Setup & System Tray Orchestration
// -----------------------------------------------------------------------------

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let app_handle = app.handle().clone();

            // 1. Initialize unified Settings, Auth & Dual Scheduler
            let settings_manager = SettingsManager::new();
            let auth_manager = AuthManager::new(settings_manager.clone());
            let scheduler_state = SchedulerState::new(
                app_handle.clone(),
                settings_manager.clone(),
                auth_manager.clone(),
            );

            // Start Tokio background polling loop
            scheduler_state.clone().start_polling_loop();

            app.manage(AppState {
                settings: settings_manager.clone(),
                auth: auth_manager.clone(),
                scheduler: scheduler_state.clone(),
            });

            // 2. Main Overlay Window Configuration (Hidden on launch, frameless, transparent)
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.hide();
                let _ = window.set_fullscreen(false);
                let _ = window.set_always_on_top(false);

                #[cfg(target_os = "windows")]
                {
                    use window_vibrancy::apply_acrylic;
                    let _ = apply_acrylic(&window, Some((20, 20, 20, 120)));
                }

                #[cfg(target_os = "macos")]
                {
                    use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial};
                    let _ = apply_vibrancy(&window, NSVisualEffectMaterial::HudWindow, None, None);
                }
            }

            // 3. System Tray Menu setup (with Settings Window launcher)
            let item_status = MenuItem::with_id(
                app,
                "status",
                "Focus Reminder • Activo en segundo plano",
                false,
                None::<&str>,
            )?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let item_settings = MenuItem::with_id(
                app,
                "settings",
                "Configurar Conexiones (Google / Notion)...",
                true,
                None::<&str>,
            )?;
            let item_sync = MenuItem::with_id(
                app,
                "sync",
                "Sincronizar Ahora",
                true,
                None::<&str>,
            )?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let item_test = MenuItem::with_id(
                app,
                "test",
                "Probar Recordatorio (Fullscreen)",
                true,
                None::<&str>,
            )?;
            let sep3 = PredefinedMenuItem::separator(app)?;
            let item_quit = MenuItem::with_id(
                app,
                "quit",
                "Salir de Focus Reminder",
                true,
                None::<&str>,
            )?;

            let tray_menu = Menu::with_items(
                app,
                &[
                    &item_status,
                    &sep1,
                    &item_settings,
                    &item_sync,
                    &sep2,
                    &item_test,
                    &sep3,
                    &item_quit,
                ],
            )?;

            // 4. Build System Tray (explicitly attaching the app icon so it renders clearly on Windows)
            let scheduler_for_tray = scheduler_state.clone();
            let app_handle_for_tray = app_handle.clone();

            let mut tray_builder = TrayIconBuilder::with_id("focus-reminder-tray")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .tooltip("Focus Reminder • Google Calendar & Notion");

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }

            let _tray = tray_builder
                .on_menu_event(move |_app, event| match event.id.as_ref() {
                    "settings" => {
                        open_settings_window(&app_handle_for_tray);
                    }
                    "sync" => {
                        let sched = scheduler_for_tray.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = sched.sync_and_schedule().await;
                        });
                    }
                    "test" => {
                        let sched = scheduler_for_tray.clone();
                        tauri::async_runtime::spawn(async move {
                            let test_event = CalendarClient::create_test_event();
                            sched.trigger_overlay(test_event).await;
                        });
                    }
                    "quit" => {
                        std::process::exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    // Left-click on tray icon opens Settings directly for common users!
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_settings_window(tray.app_handle());
                    }
                })
                .build(app)?;

            // 5. Auto-open Settings window on startup when neither Google nor Notion is connected yet
            let settings_check = settings_manager.clone();
            let auth_check = auth_manager.clone();
            let app_for_launch = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                let cfg = settings_check.get().await;
                let google_ready = cfg.google_enabled && auth_check.is_authenticated().await;
                let notion_ready = cfg.notion_enabled
                    && !cfg.notion_token.trim().is_empty()
                    && !cfg.notion_database_id.trim().is_empty();

                if !google_ready && !notion_ready {
                    open_settings_window(&app_for_launch);
                }
            });

            println!("[Focus Reminder] Inicializado en segundo plano (Google Calendar + Notion).");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            dismiss_reminder,
            snooze_reminder,
            test_trigger,
            get_connection_status,
            save_app_settings,
            connect_google,
            disconnect_google,
            connect_notion_oauth,
            list_notion_databases,
            inspect_notion_database,
            sync_calendar
        ])
        .run(tauri::generate_context!())
        .expect("Error al ejecutar la aplicación Focus Reminder");
}
