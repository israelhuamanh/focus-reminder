use crate::calendar::{CalendarEvent, EventSource};
use crate::settings::{AppSettings, SettingsManager};
use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tiny_http::{Response, Server};
use url::Url;

const NOTION_API_BASE: &str = "https://api.notion.com/v1";
const NOTION_VERSION: &str = "2022-06-28";
const NOTION_OAUTH_AUTH_URL: &str = "https://api.notion.com/v1/oauth/authorize";
const NOTION_OAUTH_TOKEN_URL: &str = "https://api.notion.com/v1/oauth/token";
const NOTION_REDIRECT_URI: &str = "http://localhost:8990/notion/callback";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotionDatabaseSummary {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotionPropertyInfo {
    pub name: String,
    pub prop_type: String, // "title", "date", "status", "checkbox", etc.
    pub suggested_done_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotionDatabaseSchema {
    pub id: String,
    pub title: String,
    pub properties: Vec<NotionPropertyInfo>,
}

pub struct NotionClient {
    http_client: reqwest::Client,
}

impl NotionClient {
    pub fn new() -> Self {
        Self {
            http_client: reqwest::Client::new(),
        }
    }

    /// Extracts a 32-character Notion UUID from either a full Notion URL or raw ID
    pub fn extract_database_id(input: &str) -> Option<String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }

        // Strip query string (?v=...) and fragment (#...)
        let without_query = trimmed.split('?').next().unwrap_or(trimmed);
        let without_frag = without_query.split('#').next().unwrap_or(without_query);

        // Take the last path segment if it's a URL
        let last_segment = without_frag
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(without_frag);

        // Remove hyphens and look at the trailing 32 hex chars (e.g. My-Tasks-1234567890abcdef...)
        let clean: String = last_segment.chars().filter(|c| *c != '-').collect();
        if clean.len() >= 32 {
            let candidate = &clean[clean.len() - 32..];
            if candidate.chars().all(|c| c.is_ascii_hexdigit()) {
                return Some(Self::format_uuid(candidate));
            }
        }

        None
    }

    fn format_uuid(hex32: &str) -> String {
        format!(
            "{}-{}-{}-{}-{}",
            &hex32[0..8],
            &hex32[8..12],
            &hex32[12..16],
            &hex32[16..20],
            &hex32[20..32]
        )
    }

    /// Lists all Databases shared with the user's Notion integration token
    pub async fn list_databases(&self, token: &str) -> Result<Vec<NotionDatabaseSummary>, String> {
        if token.trim().is_empty() {
            return Err("Ingresa primero tu Token de Notion o conecta con OAuth.".to_string());
        }

        let url = format!("{}/search", NOTION_API_BASE);
        let body = json!({
            "filter": {
                "value": "database",
                "property": "object"
            },
            "page_size": 50
        });

        let resp = self
            .http_client
            .post(&url)
            .bearer_auth(token.trim())
            .header("Notion-Version", NOTION_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Error conectando con Notion API: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Notion rechazó la conexión (HTTP {}): {}", status, txt));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| format!("Error leyendo respuesta de Notion: {}", e))?;

        let mut list = Vec::new();
        if let Some(results) = data.get("results").and_then(|r| r.as_array()) {
            for db in results {
                let id = db.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let title = Self::extract_plain_text_array(db.get("title"))
                    .unwrap_or_else(|| "Base de datos sin título".to_string());
                list.push(NotionDatabaseSummary {
                    id: id.to_string(),
                    title,
                });
            }
        }

        Ok(list)
    }

    /// Inspects a Notion Database to auto-detect Title, Date, and Status/Checkbox columns
    pub async fn get_database_schema(
        &self,
        token: &str,
        raw_db_id_or_url: &str,
    ) -> Result<NotionDatabaseSchema, String> {
        if token.trim().is_empty() {
            return Err("Token de Notion vacío.".to_string());
        }
        let db_id = Self::extract_database_id(raw_db_id_or_url).ok_or_else(|| {
            "No se reconoció un enlace o ID válido de base de datos de Notion.".to_string()
        })?;

        let url = format!("{}/databases/{}", NOTION_API_BASE, db_id);
        let resp = self
            .http_client
            .get(&url)
            .bearer_auth(token.trim())
            .header("Notion-Version", NOTION_VERSION)
            .send()
            .await
            .map_err(|e| format!("Error consultando esquema en Notion: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!(
                "No se pudo acceder a la base de datos (HTTP {}). Asegúrate de haber compartido la plantilla con tu integración en Notion. Detalle: {}",
                status, txt
            ));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| format!("Error procesando esquema de Notion: {}", e))?;

        let title = Self::extract_plain_text_array(data.get("title"))
            .unwrap_or_else(|| "Notion Database".to_string());

        let mut properties = Vec::new();
        if let Some(props_obj) = data.get("properties").and_then(|p| p.as_object()) {
            for (prop_name, prop_val) in props_obj {
                let prop_type = prop_val
                    .get("type")
                    .and_then(|t| t.as_str())
                    .unwrap_or("unknown")
                    .to_string();

                // Detect completed status option name if type == "status"
                let mut suggested_done = None;
                if prop_type == "status" {
                    suggested_done = Self::detect_done_status_option(prop_val);
                }

                properties.push(NotionPropertyInfo {
                    name: prop_name.clone(),
                    prop_type,
                    suggested_done_value: suggested_done,
                });
            }
        }

        // Sort deterministically by name
        properties.sort_by(|a, b| a.name.cmp(&b.name));

        Ok(NotionDatabaseSchema {
            id: db_id,
            title,
            properties,
        })
    }

    fn detect_done_status_option(prop_val: &Value) -> Option<String> {
        let status_obj = prop_val.get("status")?;
        let options = status_obj.get("options")?.as_array()?;

        // Check groups for "Complete" group first
        if let Some(groups) = status_obj.get("groups").and_then(|g| g.as_array()) {
            for grp in groups {
                let grp_name = grp
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                if grp_name.contains("complete") || grp_name.contains("done") {
                    if let Some(first_opt_id) = grp
                        .get("option_ids")
                        .and_then(|ids| ids.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|v| v.as_str())
                    {
                        for opt in options {
                            if opt.get("id").and_then(|v| v.as_str()) == Some(first_opt_id) {
                                if let Some(name) = opt.get("name").and_then(|n| n.as_str()) {
                                    return Some(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        // Fallback: look for common names
        for opt in options {
            if let Some(name) = opt.get("name").and_then(|n| n.as_str()) {
                let lower = name.to_lowercase();
