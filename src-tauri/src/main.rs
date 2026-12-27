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
