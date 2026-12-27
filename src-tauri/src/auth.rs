use crate::settings::SettingsManager;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tiny_http::{Response, Server};
use tokio::sync::Mutex;
use url::Url;

const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const CALENDAR_READONLY_SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
const REDIRECT_URI: &str = "http://127.0.0.1:8989/oauth/callback";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenStore {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: u64, // Unix timestamp in seconds
    pub token_type: String,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
    token_type: String,
}

#[derive(Clone)]
pub struct AuthManager {
    settings: SettingsManager,
    tokens: Arc<Mutex<Option<TokenStore>>>,
}

impl AuthManager {
    pub fn new(settings: SettingsManager) -> Self {
        let initial_tokens = Self::load_saved_tokens();
        Self {
            settings,
            tokens: Arc::new(Mutex::new(initial_tokens)),
        }
    }

    fn token_file_path() -> Option<PathBuf> {
        let mut path = dirs::config_dir()?;
        path.push("focus-reminder");
        let _ = fs::create_dir_all(&path);
        path.push("google_tokens.json");
        Some(path)
    }

    fn load_saved_tokens() -> Option<TokenStore> {
        let path = Self::token_file_path()?;
        let data = fs::read_to_string(path).ok()?;
        serde_json::from_str(&data).ok()
    }

    fn save_tokens(tokens: &TokenStore) {
        if let Some(path) = Self::token_file_path() {
            if let Ok(data) = serde_json::to_string_pretty(tokens) {
                let _ = fs::write(path, data);
            }
        }
    }

    pub async fn is_authenticated(&self) -> bool {
        let lock = self.tokens.lock().await;
        lock.is_some()
    }

    pub async fn disconnect(&self) {
        let mut lock = self.tokens.lock().await;
        *lock = None;
        if let Some(path) = Self::token_file_path() {
            let _ = fs::remove_file(path);
        }
    }

    /// Retrieve valid access token, refreshing if needed
    pub async fn get_valid_access_token(&self) -> Result<String, String> {
        let current_settings = self.settings.get().await;
        let mut lock = self.tokens.lock().await;
        let token_data = lock
            .as_mut()
            .ok_or_else(|| "No hay sesión iniciada en Google Calendar.".to_string())?;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if token_data.expires_at <= now + 60 {
            if let Some(refresh_token) = &token_data.refresh_token {
                let refreshed = self
                    .refresh_access_token(
                        &current_settings.google_client_id,
                        &current_settings.google_client_secret,
                        refresh_token,
                    )
                    .await?;
                *token_data = refreshed.clone();
                Self::save_tokens(&refreshed);
                return Ok(refreshed.access_token);
            } else {
                return Err("El token expiró y no hay refresh token disponible. Vuelve a conectar Google Calendar.".to_string());
            }
        }

        Ok(token_data.access_token.clone())
    }

    /// Initiate OAuth 2.0 Loopback flow and notify UI when complete
    pub async fn start_oauth_flow(&self, app_handle: AppHandle) -> Result<(), String> {
        let cfg = self.settings.get().await;
        let client_id = cfg.google_client_id.trim().to_string();
        let client_secret = cfg.google_client_secret.trim().to_string();

        if client_id.is_empty() || client_secret.is_empty() {
            return Err("Falta configurar Client ID y Client Secret de Google en Ajustes Avanzados (o en oauth_credentials.json).".to_string());
        }

        let auth_url = format!(
            "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent",
            GOOGLE_AUTH_ENDPOINT,
            urlencoding::encode(&client_id),
            urlencoding::encode(REDIRECT_URI),
            urlencoding::encode(CALENDAR_READONLY_SCOPE)
        );

        open::that(&auth_url)
            .map_err(|e| format!("No se pudo abrir el navegador predeterminado: {}", e))?;

        let tokens_mutex = self.tokens.clone();

        tauri::async_runtime::spawn_blocking(move || {
            let server = match Server::http("127.0.0.1:8989") {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("[OAuth] No se pudo iniciar servidor en 127.0.0.1:8989: {}", e);
                    return;
                }
            };

            println!("[OAuth] Esperando callback en http://127.0.0.1:8989/oauth/callback...");

            for request in server.incoming_requests() {
                let url_str = format!("http://127.0.0.1:8989{}", request.url());
                if let Ok(parsed_url) = Url::parse(&url_str) {
                    if parsed_url.path() == "/oauth/callback" {
                        let query_pairs: std::collections::HashMap<_, _> =
                            parsed_url.query_pairs().into_owned().collect();

                        if let Some(code) = query_pairs.get("code").cloned() {
                            let html_response = r#"<!DOCTYPE html>
                            <html>
                            <head>
                              <meta charset="utf-8">
                              <title>Google Calendar Conectado</title>
                              <style>
                                body { font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif; background: #000; color: #fff; display: flex; align-items: center; justify-content: center; height: 100vh; margin: 0; }
                                .card { text-align: center; padding: 40px; background: rgba(255,255,255,0.1); border-radius: 20px; border: 1px solid rgba(255,255,255,0.2); max-width: 420px; }
                                h1 { font-size: 22px; margin-bottom: 8px; }
                                p { color: rgba(255,255,255,0.7); font-size: 15px; line-height: 1.4; }
                              </style>
                            </head>
                            <body>
                              <div class="card">
                                <h1>Google Calendar Conectado</h1>
                                <p>Focus Reminder ya tiene acceso a tu calendario. Puedes cerrar esta pestaña.</p>
                              </div>
                            </body>
                            </html>"#;

                            let response = Response::from_string(html_response).with_header(
                                tiny_http::Header::from_bytes(
                                    &b"Content-Type"[..],
                                    &b"text/html; charset=utf-8"[..],
                                )
                                .unwrap(),
                            );
                            let _ = request.respond(response);

                            // Exchange code asynchronously via Tokio runtime
                            tauri::async_runtime::spawn(async move {
                                let client = reqwest::Client::new();
                                let params = [
                                    ("code", code.as_str()),
                                    ("client_id", client_id.as_str()),
                                    ("client_secret", client_secret.as_str()),
                                    ("redirect_uri", REDIRECT_URI),
                                    ("grant_type", "authorization_code"),
                                ];

                                if let Ok(resp) =
                                    client.post(GOOGLE_TOKEN_ENDPOINT).form(&params).send().await
                                {
                                    if let Ok(token_resp) = resp.json::<TokenResponse>().await {
                                        let now = SystemTime::now()
                                            .duration_since(UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_secs();
                                        let store = TokenStore {
                                            access_token: token_resp.access_token,
                                            refresh_token: token_resp.refresh_token,
                                            expires_at: now + token_resp.expires_in,
                                            token_type: token_resp.token_type,
                                        };

                                        Self::save_tokens(&store);
                                        {
                                            let mut lock = tokens_mutex.lock().await;
                                            *lock = Some(store);
                                        }
                                        let _ = app_handle.emit("connections-updated", "google");
                                        println!("[OAuth] Tokens de Google almacenados con éxito.");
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

    async fn refresh_access_token(
        &self,
        client_id: &str,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<TokenStore, String> {
        let client = reqwest::Client::new();
        let params = [
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ];

        let resp = client
            .post(GOOGLE_TOKEN_ENDPOINT)
            .form(&params)
            .send()
            .await
            .map_err(|e| format!("Error en solicitud de refresh token: {}", e))?;

        if !resp.status().is_success() {
            let error_txt = resp.text().await.unwrap_or_default();
            return Err(format!("Error refrescando token: {}", error_txt));
        }

        let token_resp: TokenResponse = resp
            .json()
            .await
            .map_err(|e| format!("Error parseando respuesta de refresh: {}", e))?;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Ok(TokenStore {
            access_token: token_resp.access_token,
            refresh_token: token_resp
                .refresh_token
                .or_else(|| Some(refresh_token.to_string())),
            expires_at: now + token_resp.expires_in,
            token_type: token_resp.token_type,
        })
    }
}
