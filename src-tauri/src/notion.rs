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
                if lower == "done"
                    || lower == "completado"
                    || lower == "completada"
                    || lower == "completed"
                    || lower == "listo"
                {
                    return Some(name.to_string());
                }
            }
        }

        options
            .last()
            .and_then(|o| o.get("name"))
            .and_then(|n| n.as_str())
            .map(|s| s.to_string())
    }

    /// Queries upcoming tasks in the next 24 hours from the configured Notion Database
    pub async fn fetch_upcoming_tasks(
        &self,
        settings: &AppSettings,
    ) -> Result<Vec<CalendarEvent>, String> {
        if settings.notion_token.trim().is_empty() {
            return Err("Token de Notion no configurado.".to_string());
        }
        let db_id = Self::extract_database_id(&settings.notion_database_id)
            .ok_or_else(|| "ID de base de datos de Notion inválido.".to_string())?;

        if settings.notion_date_property.trim().is_empty() {
            return Err("La columna de Fecha no está configurada para Notion.".to_string());
        }

        let now = Utc::now();
        let yesterday = (now - Duration::hours(24)).format("%Y-%m-%d").to_string();
        let tomorrow = (now + Duration::hours(36)).format("%Y-%m-%d").to_string();

        // Build filter: date within window, plus exclude completed tasks if configured
        let mut and_filters = vec![
            json!({
                "property": settings.notion_date_property,
                "date": { "on_or_after": yesterday }
            }),
            json!({
                "property": settings.notion_date_property,
                "date": { "on_or_before": tomorrow }
            }),
        ];

        if !settings.notion_status_property.trim().is_empty() {
            if settings.notion_status_type == "checkbox" {
                and_filters.push(json!({
                    "property": settings.notion_status_property,
                    "checkbox": { "equals": false }
                }));
            } else if settings.notion_status_type == "status"
                && !settings.notion_done_value.trim().is_empty()
            {
                and_filters.push(json!({
                    "property": settings.notion_status_property,
                    "status": { "does_not_equal": settings.notion_done_value }
                }));
            }
        }

        let query_body = json!({
            "filter": { "and": and_filters },
            "sorts": [
                {
                    "property": settings.notion_date_property,
                    "direction": "ascending"
                }
            ],
            "page_size": 50
        });

        let url = format!("{}/databases/{}/query", NOTION_API_BASE, db_id);
        let resp = self
            .http_client
            .post(&url)
            .bearer_auth(settings.notion_token.trim())
            .header("Notion-Version", NOTION_VERSION)
            .json(&query_body)
            .send()
            .await
            .map_err(|e| format!("Error consultando tareas de Notion: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Error de Notion API (HTTP {}): {}", status, txt));
        }

        let data: Value = resp
            .json()
            .await
            .map_err(|e| format!("Error parseando tareas de Notion: {}", e))?;

        let mut events = Vec::new();
        let in_24h = now + Duration::hours(24);
        let badge_label = if settings.notion_database_name.trim().is_empty() {
            "Notion".to_string()
        } else {
            format!("Notion • {}", settings.notion_database_name.trim())
        };

        if let Some(results) = data.get("results").and_then(|r| r.as_array()) {
            for page in results {
                let page_id = match page.get("id").and_then(|v| v.as_str()) {
                    Some(id) => id.to_string(),
                    None => continue,
                };

                let props = match page.get("properties") {
                    Some(p) => p,
                    None => continue,
                };

                // Extract Title
                let title = Self::extract_title_from_props(props, &settings.notion_title_property)
                    .unwrap_or_else(|| "(Tarea sin título)".to_string());

                // Extract Date
                let date_obj = props
                    .get(&settings.notion_date_property)
                    .and_then(|p| p.get("date"));

                let start_str = match date_obj.and_then(|d| d.get("start")).and_then(|s| s.as_str())
                {
                    Some(s) => s,
                    None => continue,
                };

                let end_str = date_obj
                    .and_then(|d| d.get("end"))
                    .and_then(|s| s.as_str());

                if let Some(start_utc) = Self::parse_notion_datetime(start_str) {
                    // Filter strictly for upcoming tasks within [now, now + 24h]
                    if start_utc < now || start_utc > in_24h {
                        continue;
                    }

                    let local_start: DateTime<Local> = DateTime::from(start_utc);
                    let end_utc = end_str.and_then(Self::parse_notion_datetime);
                    let formatted_time = if let Some(e_utc) = end_utc {
                        let local_end: DateTime<Local> = DateTime::from(e_utc);
                        format!("{} – {}", local_start.format("%H:%M"), local_end.format("%H:%M"))
                    } else {
                        local_start.format("%H:%M").to_string()
                    };

                    let page_url = page
                        .get("url")
                        .and_then(|u| u.as_str())
                        .map(|s| s.to_string());

                    events.push(CalendarEvent {
                        id: format!("notion-{}", page_id),
                        summary: title,
                        description: None,
                        location: page_url,
                        start_time: start_utc,
                        end_time: end_utc,
                        formatted_time,
                        calendar_name: badge_label.clone(),
                        color: "#ff9f0a".to_string(), // Apple systemOrange accent to distinguish Notion from Google Blue
                        source: EventSource::Notion,
                        external_id: Some(page_id),
                    });
                }
            }
        }

        Ok(events)
    }

    /// Marks a Notion page/task as Done when the user clicks "Descartar / Completar"
    pub async fn mark_task_completed(
        &self,
        settings: &AppSettings,
        page_id: &str,
    ) -> Result<(), String> {
        if !settings.notion_mark_done_on_dismiss
            || settings.notion_token.trim().is_empty()
            || settings.notion_status_property.trim().is_empty()
        {
            return Ok(());
        }

        let prop_name = settings.notion_status_property.trim();
        let prop_payload = if settings.notion_status_type == "checkbox" {
            json!({ "checkbox": true })
        } else if settings.notion_status_type == "status" {
            let done_val = if settings.notion_done_value.trim().is_empty() {
                "Done"
            } else {
                settings.notion_done_value.trim()
            };
            json!({ "status": { "name": done_val } })
        } else {
            return Ok(());
        };

        let body = json!({
            "properties": {
                prop_name: prop_payload
            }
        });

        let url = format!("{}/pages/{}", NOTION_API_BASE, page_id);
        let resp = self
            .http_client
            .patch(&url)
            .bearer_auth(settings.notion_token.trim())
            .header("Notion-Version", NOTION_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Error actualizando estado en Notion: {}", e))?;

        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Notion no pudo marcar la tarea como completada: {}", txt));
        }

        println!("[Notion] Tarea '{}' marcada como completada en Notion.", page_id);
        Ok(())
    }

    /// Public OAuth 2.0 Loopback flow for Notion (1-click browser login when OAuth credentials exist)
    pub async fn start_oauth_flow(
        app_handle: AppHandle,
        settings_manager: SettingsManager,
    ) -> Result<(), String> {
        let current = settings_manager.get().await;
        if current.notion_oauth_client_id.trim().is_empty()
            || current.notion_oauth_client_secret.trim().is_empty()
        {
            return Err("Para usar OAuth público de Notion configura Client ID y Client Secret, o pega directamente tu Token de Integración Interna (ntn_...).".to_string());
        }

        let auth_url = format!(
            "{}?client_id={}&response_type=code&owner=user&redirect_uri={}",
            NOTION_OAUTH_AUTH_URL,
            urlencoding::encode(current.notion_oauth_client_id.trim()),
            urlencoding::encode(NOTION_REDIRECT_URI)
        );

        open::that(&auth_url)
            .map_err(|e| format!("No se pudo abrir el navegador predeterminado: {}", e))?;

        let client_id = current.notion_oauth_client_id.trim().to_string();
        let client_secret = current.notion_oauth_client_secret.trim().to_string();

        tauri::async_runtime::spawn_blocking(move || {
            let server = match Server::http("127.0.0.1:8990") {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("[Notion OAuth] No se pudo abrir puerto 8990: {}", e);
                    return;
                }
            };

            for request in server.incoming_requests() {
                let url_str = format!("http://127.0.0.1:8990{}", request.url());
                if let Ok(parsed) = Url::parse(&url_str) {
                    if parsed.path() == "/notion/callback" {
                        let pairs: std::collections::HashMap<_, _> =
                            parsed.query_pairs().into_owned().collect();

                        if let Some(code) = pairs.get("code").cloned() {
                            let html = r#"<!DOCTYPE html>
                            <html>
                            <head>
                              <meta charset="utf-8">
                              <title>Notion Conectado</title>
                              <style>
                                body { font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif; background: #000; color: #fff; display: flex; align-items: center; justify-content: center; height: 100vh; margin: 0; }
                                .card { text-align: center; padding: 40px; background: rgba(255,255,255,0.1); border-radius: 20px; border: 1px solid rgba(255,255,255,0.2); max-width: 420px; }
                                h1 { font-size: 22px; margin-bottom: 8px; }
                                p { color: rgba(255,255,255,0.7); font-size: 15px; line-height: 1.4; }
                              </style>
                            </head>
                            <body>
                              <div class="card">
                                <h1>Notion Vinculado</h1>
                                <p>Regresa a la ventana de Configuración de Focus Reminder para elegir tu plantilla o base de datos.</p>
                              </div>
                            </body>
                            </html>"#;

                            let response = Response::from_string(html).with_header(
                                tiny_http::Header::from_bytes(
                                    &b"Content-Type"[..],
                                    &b"text/html; charset=utf-8"[..],
                                )
                                .unwrap(),
                            );
                            let _ = request.respond(response);

                            let mgr = settings_manager.clone();
                            tauri::async_runtime::spawn(async move {
                                let client = reqwest::Client::new();
                                let payload = json!({
                                    "grant_type": "authorization_code",
                                    "code": code,
                                    "redirect_uri": NOTION_REDIRECT_URI
                                });

                                if let Ok(resp) = client
                                    .post(NOTION_OAUTH_TOKEN_URL)
                                    .basic_auth(&client_id, Some(&client_secret))
                                    .header("Notion-Version", NOTION_VERSION)
                                    .json(&payload)
                                    .send()
                                    .await
                                {
                                    if let Ok(val) = resp.json::<Value>().await {
                                        if let Some(access_token) =
                                            val.get("access_token").and_then(|t| t.as_str())
                                        {
                                            let _ = mgr
                                                .set_notion_token(access_token.to_string())
                                                .await;
                                            let _ = app_handle.emit("connections-updated", "notion");
                                        }
                                    }
                                }
                            });
                            break;
                        }
                    }
                }
            }
        });

        Ok(())
    }

    fn extract_plain_text_array(arr_val: Option<&Value>) -> Option<String> {
        let arr = arr_val?.as_array()?;
        let mut combined = String::new();
        for item in arr {
            if let Some(t) = item.get("plain_text").and_then(|v| v.as_str()) {
                combined.push_str(t);
            }
        }
        if combined.trim().is_empty() {
            None
        } else {
            Some(combined)
        }
    }

    fn extract_title_from_props(props: &Value, configured_prop: &str) -> Option<String> {
        if let Some(prop) = props.get(configured_prop) {
            if let Some(txt) = Self::extract_plain_text_array(prop.get("title")) {
                return Some(txt);
            }
        }
        // Fallback: locate whichever property has type == "title"
        if let Some(obj) = props.as_object() {
            for (_k, v) in obj {
                if v.get("type").and_then(|t| t.as_str()) == Some("title") {
                    if let Some(txt) = Self::extract_plain_text_array(v.get("title")) {
                        return Some(txt);
                    }
                }
            }
        }
        None
    }

    fn parse_notion_datetime(raw: &str) -> Option<DateTime<Utc>> {
        if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
            return Some(dt.with_timezone(&Utc));
        }
        // Date-only fallback (YYYY-MM-DD): schedule at 09:00 Local time
        if let Ok(naive_date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
            if let Some(naive_dt) = naive_date.and_hms_opt(9, 0, 0) {
                if let Some(local_dt) = Local.from_local_datetime(&naive_dt).single() {
                    return Some(local_dt.with_timezone(&Utc));
                }
            }
        }
        None
    }
}
