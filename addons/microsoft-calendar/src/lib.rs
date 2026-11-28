//! Microsoft 365 calendar addon: shows Outlook events in the timesheet, keeps
//! meeting answers the same in Zeima and Outlook, writes the person's own
//! meetings and approved absences to Outlook and reports what participants
//! answered there. The work is in [`sync`] and [`graph`].

pub mod graph;
pub mod sync;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use extism_pdk::{config, http, plugin_fn, FnResult, HttpRequest, Json};
    use zeima_addon_sdk::{
        host, Absence, DateRange, Event, ExternalResponse, MeetingAnswer, MeetingOccurrence,
        MeetingResponsesRequest, Person, Range, Tick, TimelineEvent, TimelineRequest,
    };

    use crate::sync::{self, Clock, Env, Settings};

    fn setting(key: &str) -> String {
        config::get(key).ok().flatten().unwrap_or_default()
    }

    fn text(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    /// The app, with the account's access token.
    struct App {
        token: String,
    }

    impl Env for App {
        fn http(&mut self, method: &str, url: &str, body: Option<&str>) -> Result<(u16, String), String> {
            let mut request = HttpRequest::new(url)
                .with_method(method)
                .with_header("Authorization", format!("Bearer {}", self.token))
                .with_header("Prefer", "outlook.timezone=\"UTC\"")
                .with_header("Accept", "application/json");
            // Graph wants a length on every POST.
            let body = match (method, body) {
                (_, Some(b)) => Some(b.to_string()),
                ("POST", None) => Some(String::new()),
                _ => None,
            };
            if body.is_some() {
                request = request.with_header("Content-Type", "application/json");
            }
            let response = http::request::<String>(&request, body).map_err(text)?;
            Ok((
                response.status_code(),
                String::from_utf8_lossy(&response.body()).into_owned(),
            ))
        }

        fn meetings(&mut self, range: Range) -> Result<Vec<MeetingOccurrence>, String> {
            host::list_meetings(range).map_err(|e| text(e.0))
        }

        fn people(&mut self, meeting_id: &str) -> Result<Vec<Person>, String> {
            host::meeting_people(meeting_id).map_err(|e| text(e.0))
        }

        fn respond(&mut self, answer: MeetingAnswer) -> Result<(), String> {
            host::respond_to_meeting(answer).map_err(|e| text(e.0))
        }

        fn absences(&mut self, range: DateRange) -> Result<Vec<Absence>, String> {
            host::list_absences(range).map_err(|e| text(e.0))
        }

        fn workspaces(&mut self) -> Result<Vec<String>, String> {
            host::list_workspaces().map_err(|e| text(e.0))
        }

        fn get(&mut self, key: &str) -> Result<Option<String>, String> {
            host::kv_get(key).map_err(|e| text(e.0))
        }

        fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
            host::kv_set(key, value).map_err(|e| text(e.0))
        }

        fn delete(&mut self, key: &str) -> Result<(), String> {
            host::kv_delete(key).map_err(|e| text(e.0))
        }

        fn keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
            host::kv_keys(prefix).map_err(|e| text(e.0))
        }

        fn notify(&mut self, title: &str, body: &str) -> Result<(), String> {
            host::notify(title, body).map_err(|e| text(e.0))
        }
    }

    fn sync_now(clock: Clock) -> FnResult<()> {
        let Some(token) = host::oauth_token("microsoft")? else {
            // Not connected: nothing to show.
            host::kv_delete(sync::KEY_EVENTS)?;
            host::kv_delete(sync::KEY_ANSWERS_ELSEWHERE)?;
            return Ok(());
        };
        let title = setting("out_of_office_title");
        let settings = Settings {
            sync_answers: setting("sync_answers") != "false",
            push_meetings: setting("push_meetings") == "true",
            out_of_office: setting("out_of_office") == "true",
            out_of_office_title: if title.trim().is_empty() {
                "Out of office".into()
            } else {
                title.trim().into()
            },
        };
        sync::run(&mut App { token }, clock, &settings).map_err(|e| extism_pdk::Error::msg(e).into())
    }

    #[plugin_fn]
    pub fn on_schedule_tick(Json(tick): Json<Tick>) -> FnResult<()> {
        let clock = Clock {
            now: tick.now,
            timezone: tick.timezone,
            today: tick.local_date,
        };
        host::kv_set(sync::KEY_CLOCK, &serde_json::to_string(&clock)?)?;
        sync_now(clock)
    }

    /// A meeting or absence changed here: sync at once, with the time of the last tick
    /// (a few minutes old at most).
    #[plugin_fn]
    pub fn on_event(Json(_event): Json<Event>) -> FnResult<()> {
        let Some(clock) = host::kv_get(sync::KEY_CLOCK)?.and_then(|c| serde_json::from_str(&c).ok()) else {
            return Ok(());
        };
        sync_now(clock)
    }

    #[plugin_fn]
    pub fn timeline_events(Json(req): Json<TimelineRequest>) -> FnResult<Json<Vec<TimelineEvent>>> {
        if setting("show_events") == "false" {
            return Ok(Json(Vec::new()));
        }
        let stored = host::kv_get(sync::KEY_EVENTS)?.unwrap_or_default();
        Ok(Json(sync::timeline(
            &stored,
            &req.range,
            &req.timezone,
            setting("hide_free") == "true",
        )))
    }

    #[plugin_fn]
    pub fn meeting_responses(
        Json(req): Json<MeetingResponsesRequest>,
    ) -> FnResult<Json<Vec<ExternalResponse>>> {
        let stored = host::kv_get(sync::KEY_ANSWERS_ELSEWHERE)?.unwrap_or_default();
        Ok(Json(sync::responses(&stored, &req.meeting_id, req.occurrence_at)))
    }
}
