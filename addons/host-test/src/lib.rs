//! Test fixture: `schedule.tick` stores a secret, `timeline_events` reports
//! what the host returned for the secret and the OAuth token. The quick switch
//! reads (and with `answer <id>` answers) meetings.

use extism_pdk::{plugin_fn, FnResult, Json};
use zeima_addon_sdk::{
    host, DateRange, FieldOption, FieldSearchRequest, FieldValue, MeetingAnswer, NewEntry, Range,
    SuggestRequest, Suggestion, Tick, TimelineEvent, TimelineRequest,
};

const HOUR: i64 = 3_600_000;

#[plugin_fn]
pub fn on_schedule_tick(Json(tick): Json<Tick>) -> FnResult<()> {
    host::secret_set("api_key", &format!("key-{}", tick.now))?;
    host::secret_set("temporary", "x")?;
    host::secret_delete("temporary")
}

#[plugin_fn]
pub fn timeline_events(Json(req): Json<TimelineRequest>) -> FnResult<Json<Vec<TimelineEvent>>> {
    let token = host::oauth_token("demo")?;
    let key = host::secret_get("api_key")?;
    let start = req.range.from + 9 * HOUR;
    Ok(Json(vec![
        TimelineEvent {
            id: "standup".into(),
            title: format!(
                "token={} key={}",
                token.unwrap_or_default(),
                key.unwrap_or_default()
            ),
            start_at: start,
            end_at: start + HOUR / 4,
            detail: Some(req.timezone),
            color: Some("#22c55e".into()),
            ..Default::default()
        },
        // Ends before it starts: the host drops it.
        TimelineEvent {
            id: "broken".into(),
            title: "broken".into(),
            start_at: start,
            end_at: start - 1,
            ..Default::default()
        },
    ]))
}

/// Entry field search, by query: `secret` reports the saved secret, `seen` the fields on entries, `create` and
/// `foreign` create an entry with a declared or undeclared field, `many` returns more than the app shows, `slow`
/// never answers in time.
#[plugin_fn]
pub fn entry_field_search(Json(req): Json<FieldSearchRequest>) -> FnResult<Json<Vec<FieldOption>>> {
    let option = |value: String| FieldOption {
        label: value.clone(),
        value,
        detail: None,
    };
    let all = Range {
        from: 0,
        to: 4_000_000_000_000,
    };
    Ok(Json(match req.query.as_str() {
        "secret" => vec![option(host::setting_secret("token")?.unwrap_or_else(|| "none".into()))],
        "seen" => host::list_entries(all)?
            .into_iter()
            .flat_map(|e| e.fields)
            .map(|(key, v)| option(format!("{key}={}:{}", v.value, v.reference.unwrap_or_default())))
            .collect(),
        "create" | "foreign" => {
            let key = if req.query == "create" { "ticket" } else { "other" };
            let created = host::create_entry(NewEntry {
                start_at: 0,
                end_at: 3_600_000,
                fields: [(
                    key.to_string(),
                    FieldValue {
                        value: "T-1".into(),
                        label: "Made by the add-on".into(),
                        reference: Some("id-1".into()),
                    },
                )]
                .into(),
                ..Default::default()
            })?;
            created.fields.into_keys().map(option).collect()
        }
        "many" => std::iter::once(option("x".repeat(65)))
            .chain(std::iter::once(FieldOption {
                value: "A\u{202E}-0".into(),
                label: "two\nlines".into(),
                detail: Some("d".repeat(500)),
            }))
            .chain((1..40).map(|i| option(format!("A-{i}"))))
            .collect(),
        "slow" => loop {
            host::kv_get("spin")?;
        },
        _ => Vec::new(),
    }))
}

/// `meetings`: one line per meeting with the people asked; `absences`: one per absence
/// with its workspace; `answer <meeting id>`: accepts it.
#[plugin_fn]
pub fn quickswitch_suggest(Json(req): Json<SuggestRequest>) -> FnResult<Json<Vec<Suggestion>>> {
    let line = |label: String| Suggestion {
        label,
        ..Default::default()
    };
    if let Some(id) = req.query.strip_prefix("answer ") {
        host::respond_to_meeting(MeetingAnswer {
            meeting_id: id.into(),
            status: "accepted".into(),
            occurrence_at: None,
        })?;
        return Ok(Json(Vec::new()));
    }
    if req.query == "absences" {
        let readable = host::list_workspaces()?.len();
        let range = DateRange {
            from: "2026-01-01".into(),
            to: "2026-12-31".into(),
        };
        return Ok(Json(
            host::list_absences(range)?
                .into_iter()
                .map(|a| line(format!("{} in {} of {readable}", a.start_date, a.workspace_id)))
                .collect(),
        ));
    }
    let range = Range {
        from: 0,
        to: 4_000_000_000_000,
    };
    let mut out = Vec::new();
    for o in host::list_meetings(range)? {
        let people: Vec<_> = host::meeting_people(&o.meeting.id)?
            .into_iter()
            .map(|p| {
                format!(
                    "{} <{}>{}",
                    p.user_id,
                    p.email.unwrap_or_default(),
                    if p.is_me { " me" } else { "" }
                )
            })
            .collect();
        out.push(line(format!(
            "{} organizer={} answer={} {}",
            o.meeting.title,
            o.is_organizer,
            o.my_status.unwrap_or_default(),
            people.join(", ")
        )));
    }
    Ok(Json(out))
}
