use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    // Google Calendar settings
    pub google_enabled: bool,
    pub google_client_id: String,
    pub google_client_secret: String,

    // Notion settings
    pub notion_enabled: bool,
    pub notion_token: String,
    pub notion_oauth_client_id: String,
    pub notion_oauth_client_secret: String,
    pub notion_database_id: String,
    pub notion_database_name: String,
    pub notion_title_property: String,
    pub notion_date_property: String,
    pub notion_status_property: String,
    pub notion_status_type: String, // "status", "checkbox", or ""
    pub notion_done_value: String,  // e.g. "Done" or "Completado"
    pub notion_mark_done_on_dismiss: bool,
}

#[derive(Debug, Deserialize)]
struct LegacyOAuthFile {
    client_id: String,
    client_secret: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        let (legacy_cid, legacy_secret) = Self::load_legacy_google_oauth();

        Self {
            google_enabled: true,
            google_client_id: option_env!("GOOGLE_CLIENT_ID")
                .map(|s| s.to_string())
                .unwrap_or(legacy_cid),
            google_client_secret: option_env!("GOOGLE_CLIENT_SECRET")
                .map(|s| s.to_string())
                .unwrap_or(legacy_secret),

            notion_enabled: false,
            notion_token: std::env::var("NOTION_TOKEN").unwrap_or_default(),
            notion_oauth_client_id: option_env!("NOTION_CLIENT_ID")
                .map(|s| s.to_string())
                .unwrap_or_else(|| std::env::var("NOTION_CLIENT_ID").unwrap_or_default()),
            notion_oauth_client_secret: option_env!("NOTION_CLIENT_SECRET")
                .map(|s| s.to_string())
                .unwrap_or_else(|| std::env::var("NOTION_CLIENT_SECRET").unwrap_or_default()),
            notion_database_id: String::new(),
            notion_database_name: String::new(),
            notion_title_property: "Name".to_string(),
            notion_date_property: "Date".to_string(),
            notion_status_property: String::new(),
            notion_status_type: String::new(),
            notion_done_value: "Done".to_string(),
            notion_mark_done_on_dismiss: true,
        }
    }
}

impl AppSettings {
    fn load_legacy_google_oauth() -> (String, String) {
        let candidates = [
            PathBuf::from("oauth_credentials.json"),
            PathBuf::from("../oauth_credentials.json"),
            PathBuf::from("src-tauri/oauth_credentials.json"),
            dirs::config_dir()
                .map(|mut p| {
                    p.push("focus-reminder");
                    p.push("oauth_credentials.json");
                    p
                })
                .unwrap_or_default(),
        ];

        for path in &candidates {
            if path.exists() {
                if let Ok(data) = fs::read_to_string(path) {
                    if let Ok(cfg) = serde_json::from_str::<LegacyOAuthFile>(&data) {
                        let is_placeholder = cfg.client_id.starts_with("PEGA_AQUI")
                            || cfg.client_id.starts_with("YOUR_GOOGLE");
                        if !is_placeholder && !cfg.client_id.trim().is_empty() {
                            return (cfg.client_id, cfg.client_secret);
                        }
                    }
                }
            }
        }

        (
            std::env::var("GOOGLE_CLIENT_ID").unwrap_or_default(),
            std::env::var("GOOGLE_CLIENT_SECRET").unwrap_or_default(),
        )
    }

    pub fn settings_file_path() -> Option<PathBuf> {
        let mut path = dirs::config_dir()?;
        path.push("focus-reminder");
        let _ = fs::create_dir_all(&path);
        path.push("settings.json");
        Some(path)
    }

    pub fn load_from_disk() -> Self {
        if let Some(path) = Self::settings_file_path() {
            if path.exists() {
                if let Ok(data) = fs::read_to_string(&path) {
                    if let Ok(mut loaded) = serde_json::from_str::<AppSettings>(&data) {
                        // Fallback to compiled-in env or legacy oauth_credentials.json if still empty
                        if loaded.google_client_id.is_empty() {
                            let (cid, sec) = Self::load_legacy_google_oauth();
                            loaded.google_client_id = option_env!("GOOGLE_CLIENT_ID")
                                .map(|s| s.to_string())
                                .unwrap_or(cid);
                            loaded.google_client_secret = option_env!("GOOGLE_CLIENT_SECRET")
                                .map(|s| s.to_string())
                                .unwrap_or(sec);
                        }
                        if loaded.notion_oauth_client_id.is_empty() {
                            loaded.notion_oauth_client_id = option_env!("NOTION_CLIENT_ID")
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| std::env::var("NOTION_CLIENT_ID").unwrap_or_default());
                            loaded.notion_oauth_client_secret = option_env!("NOTION_CLIENT_SECRET")
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| std::env::var("NOTION_CLIENT_SECRET").unwrap_or_default());
                        }
                        return loaded;
                    }
                }
            }
        }
        Self::default()
    }

    pub fn save_to_disk(&self) -> Result<(), String> {
        let path = Self::settings_file_path()
            .ok_or_else(|| "No se pudo resolver el directorio de configuración.".to_string())?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Error serializando configuración: {}", e))?;
        fs::write(path, json)
            .map_err(|e| format!("Error guardando configuración en disco: {}", e))?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct SettingsManager {
    inner: Arc<Mutex<AppSettings>>,
}

impl SettingsManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(AppSettings::load_from_disk())),
        }
    }

    pub async fn get(&self) -> AppSettings {
        self.inner.lock().await.clone()
    }

    pub async fn update(&self, new_settings: AppSettings) -> Result<(), String> {
        new_settings.save_to_disk()?;
        let mut lock = self.inner.lock().await;
        *lock = new_settings;
        Ok(())
    }

    pub async fn set_notion_token(&self, token: String) -> Result<(), String> {
        let mut lock = self.inner.lock().await;
        lock.notion_token = token;
        lock.notion_enabled = true;
        lock.save_to_disk()
    }
}
