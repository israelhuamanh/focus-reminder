use crate::auth::AuthManager;
use crate::calendar::{CalendarClient, CalendarEvent, EventSource};
use crate::notion::NotionClient;
use crate::settings::SettingsManager;
use chrono::Utc;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    pub total_events: usize,
    pub google_events: usize,
    pub notion_events: usize,
    pub errors: Vec<String>,
}

#[derive(Clone)]
pub struct SchedulerState {
    app_handle: AppHandle,
    settings_manager: SettingsManager,
    auth_manager: AuthManager,
    calendar_client: Arc<CalendarClient>,
    notion_client: Arc<NotionClient>,
    scheduled_keys: Arc<Mutex<HashSet<String>>>,
    active_event: Arc<Mutex<Option<CalendarEvent>>>,
}

impl SchedulerState {
    pub fn new(
        app_handle: AppHandle,
        settings_manager: SettingsManager,
        auth_manager: AuthManager,
    ) -> Self {
        Self {
            app_handle,
            settings_manager,
            auth_manager,
            calendar_client: Arc::new(CalendarClient::new()),
            notion_client: Arc::new(NotionClient::new()),
            scheduled_keys: Arc::new(Mutex::new(HashSet::new())),
            active_event: Arc::new(Mutex::new(None)),
        }
    }

    pub fn notion_client(&self) -> Arc<NotionClient> {
        self.notion_client.clone()
    }

    /// Triggers fullscreen always-on-top window display at the exact millisecond
    pub async fn trigger_overlay(&self, event: CalendarEvent) {
        {
            let mut active_lock = self.active_event.lock().await;
            *active_lock = Some(event.clone());
        }
        Self::show_window_with_event(&self.app_handle, event);
    }

    pub fn show_window_with_event(app_handle: &AppHandle, event: CalendarEvent) {
        if let Some(window) = app_handle.get_webview_window("main") {
            let _ = window.show();
            let _ = window.set_fullscreen(true);
            let _ = window.set_always_on_top(true);
            let _ = window.set_focus();
            let _ = window.emit("reminder-trigger", event);
        }
    }

    /// Hides the window overlay and optionally marks Notion tasks as Done on dismiss
    pub async fn dismiss_active(&self) -> Result<(), String> {
        Self::hide_window_overlay(&self.app_handle);

        let maybe_event = {
            let mut lock = self.active_event.lock().await;
            lock.take()
        };

        if let Some(event) = maybe_event {
            if event.source == EventSource::Notion {
                if let Some(page_id) = event.external_id {
                    let current_settings = self.settings_manager.get().await;
                    self.notion_client
                        .mark_task_completed(&current_settings, &page_id)
                        .await?;
                }
            }
        }
        Ok(())
    }

    /// Hides the window overlay and resets fullscreen state
    pub fn hide_window_overlay(app_handle: &AppHandle) {
        if let Some(window) = app_handle.get_webview_window("main") {
            let _ = window.emit("hide-reminder", ());
            let _ = window.set_fullscreen(false);
            let _ = window.set_always_on_top(false);
            let _ = window.hide();
        }
    }

    /// Snoozes the currently active reminder (or fallback test event) by `minutes`
    pub async fn snooze_active(&self, minutes: u64) {
