//! Jira addon: searches issues for the `issue` entry field and the quick switch ([`search`]) and sends time
//! entries to Jira as worklogs ([`worklog`]).

pub mod search;
pub mod worklog;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use extism_pdk::{config, http, plugin_fn, FnResult, HttpRequest, Json};
    use zeima_addon_sdk::{
        host, DeletedEntry, Entry, Event, FieldOption, FieldSearchRequest, FieldValue, Range, SuggestRequest,
        Suggestion, Tick,
    };

    use crate::search::{self, Env, Settings};
    use crate::worklog::{self, Response, WorklogEnv};

    fn setting(key: &str) -> String {
        config::get(key).ok().flatten().unwrap_or_default()
    }

    fn settings() -> Settings {
        Settings {
            base_url: setting("base_url"),
            deployment: setting("deployment"),
            email: setting("email"),
        }
    }

    fn text(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    struct App;

    impl Env for App {
        fn get(&mut self, url: &str, authorization: &str) -> Result<(u16, String), String> {
            let request = HttpRequest::new(url)
                .with_method("GET")
                .with_header("Authorization", authorization)
                .with_header("Accept", "application/json");
            let response = http::request::<()>(&request, None).map_err(text)?;
            Ok((
                response.status_code(),
                String::from_utf8_lossy(&response.body()).into_owned(),
            ))
        }

        fn token(&mut self) -> Result<Option<String>, String> {
            host::setting_secret("token").map_err(|e| text(e.0))
        }

        fn cache_get(&mut self) -> Option<String> {
            host::kv_get(search::CACHE_KEY).ok().flatten()
        }

        fn cache_set(&mut self, value: &str) {
            // Only a cache: a write that fails changes nothing.
            let _ = host::kv_set(search::CACHE_KEY, value);
        }
    }

    fn failed(message: String) -> extism_pdk::WithReturnCode<extism_pdk::Error> {
        extism_pdk::WithReturnCode::new(extism_pdk::Error::msg(message), 1)
    }

    #[plugin_fn]
    pub fn entry_field_search(Json(request): Json<FieldSearchRequest>) -> FnResult<Json<Vec<FieldOption>>> {
        if request.field != search::FIELD {
            return Ok(Json(Vec::new()));
        }
        search::search(&mut App, &settings(), &request.query)
            .map(Json)
            .map_err(|e| failed(e.to_string()))
    }

    #[plugin_fn]
    pub fn quickswitch_suggest(Json(request): Json<SuggestRequest>) -> FnResult<Json<Vec<Suggestion>>> {
        search::suggest(&mut App, &settings(), &request.query)
            .map(Json)
            .map_err(|e| failed(e.to_string()))
    }

    impl WorklogEnv for App {
        fn send(
            &mut self,
            method: &str,
            url: &str,
            authorization: &str,
            body: Option<&str>,
        ) -> Result<Response, String> {
            let mut request = HttpRequest::new(url)
                .with_method(method)
                .with_header("Authorization", authorization)
                .with_header("Accept", "application/json");
            if body.is_some() {
                request = request.with_header("Content-Type", "application/json");
            }
            let response = http::request::<String>(&request, body.map(str::to_string)).map_err(text)?;
            let retry_after = response
                .headers()
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
                .and_then(|(_, value)| value.trim().parse().ok());
            Ok(Response {
                status: response.status_code(),
                body: String::from_utf8_lossy(&response.body()).into_owned(),
                retry_after,
            })
        }

        fn now(&mut self) -> Result<i64, String> {
            host::now().map_err(|e| text(e.0))
        }

        fn kv_get(&mut self, key: &str) -> Result<Option<String>, String> {
            host::kv_get(key).map_err(|e| text(e.0))
        }

        fn kv_set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
            match value {
                Some(value) => host::kv_set(key, value),
                None => host::kv_delete(key),
            }
            .map_err(|e| text(e.0))
        }

        fn kv_keys(&mut self, prefix: &str) -> Result<Vec<String>, String> {
            host::kv_keys(prefix).map_err(|e| text(e.0))
        }

        fn entries(&mut self, range: Range) -> Result<Vec<Entry>, String> {
            host::list_entries(range).map_err(|e| text(e.0))
        }

        fn entries_by_id(&mut self, ids: &[String]) -> Result<Vec<Entry>, String> {
            host::get_entries(ids).map_err(|e| text(e.0))
        }

        fn deleted_entries(&mut self, ids: &[String]) -> Result<Vec<DeletedEntry>, String> {
            host::deleted_entries(ids).map_err(|e| text(e.0))
        }

        fn set_field(&mut self, entry_id: &str, value: FieldValue) -> Result<(), String> {
            host::set_entry_field(entry_id, search::FIELD, Some(value)).map_err(|e| text(e.0))
        }

        fn notify(&mut self, body: &str) {
            // A notification that cannot be shown changes nothing.
            let _ = host::notify("Worklogs", body);
        }
    }

    fn worklog_settings() -> worklog::Settings {
        worklog::Settings {
            account: settings(),
            on: setting("worklogs") == "true",
            organizations: setting("worklog_scope") == "all",
            send_note: setting("send_note") == "true",
            revision: setting("zeima.revision"),
            activated: ["zeima.enabled_at", "zeima.on_since.worklogs"]
                .iter()
                .filter_map(|key| setting(key).parse().ok())
                .max()
                .unwrap_or(0),
        }
    }

    #[plugin_fn]
    pub fn on_event(Json(event): Json<Event>) -> FnResult<()> {
        let settings = worklog_settings();
        if event.kind == "entry.deleted" {
            if let Some(id) = event.entry_id() {
                worklog::deleted(&mut App, &settings, &id).map_err(failed)?;
            }
        } else if let Some(entry) = event.entry() {
            worklog::changed(&mut App, &settings, &entry).map_err(failed)?;
        }
        Ok(())
    }

    #[plugin_fn]
    pub fn on_schedule_tick(Json(tick): Json<Tick>) -> FnResult<()> {
        App.cache_set("");
        if tick.events_lost {
            worklog::events_lost(&mut App).map_err(failed)?;
        }
        worklog::tick(&mut App, &worklog_settings()).map_err(failed)?;
        Ok(())
    }
}
