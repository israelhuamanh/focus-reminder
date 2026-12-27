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
        Self::hide_window_overlay(&self.app_handle);

        let mut event = {
            let mut lock = self.active_event.lock().await;
            lock.take()
                .unwrap_or_else(CalendarClient::create_test_event)
        };

        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let sleep_duration = Duration::from_secs(minutes * 60);
            println!(
                "[Scheduler] Posponiendo '{}' por {} min...",
                event.summary, minutes
            );
            tokio::time::sleep(sleep_duration).await;

            event.formatted_time = format!("Pospuesto ({} min)", minutes);
            this.trigger_overlay(event).await;
        });
    }

    /// Runs dual polling sync (Google Calendar + Notion) and schedules exact timers
    pub async fn sync_and_schedule(&self) -> Result<SyncReport, String> {
        let cfg = self.settings_manager.get().await;
        let mut all_events: Vec<CalendarEvent> = Vec::new();
        let mut google_count = 0usize;
        let mut notion_count = 0usize;
        let mut errors: Vec<String> = Vec::new();

        // 1. Fetch from Google Calendar if enabled and authenticated
        if cfg.google_enabled && self.auth_manager.is_authenticated().await {
            match self.auth_manager.get_valid_access_token().await {
                Ok(token) => match self.calendar_client.fetch_upcoming_events(&token).await {
                    Ok(evts) => {
                        google_count = evts.len();
                        all_events.extend(evts);
                    }
                    Err(e) => errors.push(format!("Google Calendar: {}", e)),
                },
                Err(e) => errors.push(format!("Google Auth: {}", e)),
            }
        }

        // 2. Fetch from Notion if enabled and configured
        if cfg.notion_enabled
            && !cfg.notion_token.trim().is_empty()
            && !cfg.notion_database_id.trim().is_empty()
        {
            match self.notion_client.fetch_upcoming_tasks(&cfg).await {
                Ok(evts) => {
                    notion_count = evts.len();
                    all_events.extend(evts);
                }
                Err(e) => errors.push(format!("Notion: {}", e)),
            }
        }

        // 3. Schedule exact millisecond timers for all upcoming events
        let now = Utc::now();
        for event in all_events {
            let delta_ms = (event.start_time - now).num_milliseconds();
            if delta_ms > 0 {
                // Key includes start timestamp so rescheduled tasks also fire at their new time
                let schedule_key = format!("{}:{}", event.id, event.start_time.timestamp());
                let mut keys_lock = self.scheduled_keys.lock().await;
                if keys_lock.insert(schedule_key) {
                    let target_ms = delta_ms as u64;
                    let this = self.clone();

                    println!(
                        "[Scheduler] Programado [{}] '{}' en {} ms",
                        event.calendar_name, event.summary, target_ms
                    );

                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(target_ms)).await;
                        println!(
                            "[Scheduler] DISPARADOR EXACTO: '{}' ({})",
                            event.summary, event.calendar_name
                        );
                        this.trigger_overlay(event).await;
                    });
                }
            }
        }

        Ok(SyncReport {
            total_events: google_count + notion_count,
            google_events: google_count,
            notion_events: notion_count,
            errors,
        })
    }

    /// Background polling loop (every 10 minutes + initial sync shortly after launch)
    pub fn start_polling_loop(self) {
        tauri::async_runtime::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10 * 60));
            loop {
                interval.tick().await;
                println!("[Scheduler] Sincronizando fuentes activas (Google Calendar / Notion)...");
                match self.sync_and_schedule().await {
                    Ok(report) => {
                        println!(
                            "[Scheduler] Sincronización lista: {} Google, {} Notion",
                            report.google_events, report.notion_events
                        );
                    }
                    Err(e) => eprintln!("[Scheduler] Error en sincronización: {}", e),
                }
            }
        });
    }
}
