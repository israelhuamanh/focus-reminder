use chrono::{DateTime, Duration, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventSource {
    Google,
    Notion,
    Demo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub id: String,
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start_time: DateTime<Utc>,
    pub end_time: Option<DateTime<Utc>>,
    pub formatted_time: String,
    pub calendar_name: String,
    pub color: String,
    pub source: EventSource,
    pub external_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleEventsListResponse {
    items: Option<Vec<GoogleEventItem>>,
}

#[derive(Debug, Deserialize)]
struct GoogleEventItem {
    id: String,
    summary: Option<String>,
    description: Option<String>,
    location: Option<String>,
    #[serde(rename = "hangoutLink")]
    hangout_link: Option<String>,
    start: Option<EventDateTime>,
    end: Option<EventDateTime>,
}

#[derive(Debug, Deserialize)]
struct EventDateTime {
    #[serde(rename = "dateTime")]
    date_time: Option<String>,
    date: Option<String>,
}

pub struct CalendarClient {
    http_client: reqwest::Client,
}

impl CalendarClient {
    pub fn new() -> Self {
        Self {
            http_client: reqwest::Client::new(),
        }
    }

    /// Fetch events for the next 24 hours from Google Calendar API
    pub async fn fetch_upcoming_events(&self, access_token: &str) -> Result<Vec<CalendarEvent>, String> {
        let now = Utc::now();
        let in_24_hours = now + Duration::hours(24);

        let url = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
        let resp = self
            .http_client
            .get(url)
            .bearer_auth(access_token)
            .query(&[
                ("timeMin", &now.to_rfc3339()),
                ("timeMax", &in_24_hours.to_rfc3339()),
                ("singleEvents", &"true".to_string()),
                ("orderBy", &"startTime".to_string()),
                ("maxResults", &"50".to_string()),
            ])
            .send()
            .await
            .map_err(|e| format!("Error conectando con Google Calendar API: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(format!("Error en respuesta de Google API (HTTP {}): {}", status, body));
        }

        let data: GoogleEventsListResponse = resp
            .json()
            .await
            .map_err(|e| format!("Error deserializando eventos de Google: {}", e))?;

        let mut events = Vec::new();
        if let Some(items) = data.items {
            for item in items {
                if let Some(start) = item.start {
                    let parsed_start = Self::parse_google_dt(&start);
                    let parsed_end = item.end.as_ref().and_then(Self::parse_google_dt);

                    if let Some(start_time) = parsed_start {
                        let local_start: DateTime<Local> = DateTime::from(start_time);
                        let formatted_time = if let Some(end_time) = parsed_end {
                            let local_end: DateTime<Local> = DateTime::from(end_time);
                            format!("{} – {}", local_start.format("%H:%M"), local_end.format("%H:%M"))
                        } else {
                            local_start.format("%H:%M").to_string()
                        };

                        let location = item.location.or(item.hangout_link);

                        events.push(CalendarEvent {
                            id: format!("google-{}", item.id),
                            summary: item.summary.unwrap_or_else(|| "(Sin título)".to_string()),
                            description: item.description,
                            location,
                            start_time,
                            end_time: parsed_end,
                            formatted_time,
                            calendar_name: "Google Calendar".to_string(),
                            color: "#0a84ff".to_string(),
                            source: EventSource::Google,
                            external_id: Some(item.id),
                        });
                    }
                }
            }
        }

        Ok(events)
    }

    fn parse_google_dt(dt: &EventDateTime) -> Option<DateTime<Utc>> {
        if let Some(dt_str) = &dt.date_time {
            DateTime::parse_from_rfc3339(dt_str)
                .map(|parsed| parsed.with_timezone(&Utc))
                .ok()
        } else if let Some(d_str) = &dt.date {
            chrono::NaiveDate::parse_from_str(d_str, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(9, 0, 0))
                .and_then(|ndt| Local.from_local_datetime(&ndt).single())
                .map(|ldt| ldt.with_timezone(&Utc))
        } else {
            None
        }
    }

    /// Generates a test event for manual testing or demonstration
    pub fn create_test_event() -> CalendarEvent {
        let now = Utc::now();
        let local_now = Local::now();
        let end_time = local_now + Duration::minutes(30);

        CalendarEvent {
            id: format!("test-{}", now.timestamp_millis()),
            summary: "Reunión de Planificación y Enfoque".to_string(),
            description: Some("Revisión de metas trimestrales y bloqueo de tiempo de enfoque profundo.".to_string()),
            location: Some("Google Meet / Sala Focus".to_string()),
            start_time: now,
            end_time: Some(now + Duration::minutes(30)),
            formatted_time: format!("{} – {}", local_now.format("%H:%M"), end_time.format("%H:%M")),
            calendar_name: "Google Calendar (Vista Previa)".to_string(),
            color: "#0a84ff".to_string(),
            source: EventSource::Demo,
            external_id: None,
        }
    }
}
