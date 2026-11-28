//! Addon host (docs/addons.md): loads enabled addons as Extism plugins,
//! exposes the host API with permission checks, and calls their hooks.
//!
//! Plugins run on blocking threads with a time limit per call and a memory
//! cap. HTTP is Extism's built-in client, limited to the manifest's
//! `allowed_hosts` and only with the `network` permission. Host functions
//! read and write through `zeima-core`, so addon writes are validated and
//! change-logged like any other write. Secrets and OAuth refresh tokens go
//! to the OS keychain (`secrets`, `oauth`).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use extism::convert::Json;
use extism::{CurrentPlugin, Manifest, Plugin, PluginBuilder, UserData, Val, Wasm, PTR};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use zeima_addon_sdk as sdk;
use zeima_core::addon::{AddonManifest, Hook, OAuthConfig, Permission, SettingType};
use zeima_core::events::DomainEvent;
use zeima_core::model::{EntryInput, EntrySource};
use zeima_core::summary::Range;
use zeima_core::AddonRecord;

use crate::events::DataKind;
use crate::oauth::{AddonProvider, PostForm, TokenCache};
use crate::secrets::{entry_name, Keychain, Secrets};
use crate::state::AppState;

/// Longest a single hook call may run.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Quick-switch suggestions must not hold up typing.
const SUGGEST_TIMEOUT: Duration = Duration::from_millis(800);
/// Timeline items are read while the timesheet loads.
const TIMELINE_TIMEOUT: Duration = Duration::from_secs(2);
/// Most timeline items taken from one addon per request.
const MAX_TIMELINE_ITEMS: usize = 500;
/// Most outside answers taken from one addon for one meeting.
const MAX_EXTERNAL_RESPONSES: usize = 300;
/// Focusing the window syncs an addon at most this often.
const FOCUS_PAUSE_MS: i64 = 60_000;
/// Longest secret key.
const MAX_SECRET_KEY_BYTES: usize = 256;
/// 64 KiB pages: 1024 = 64 MiB per plugin.
const MEMORY_PAGES: u32 = 1024;

pub const MANIFEST_FILE: &str = "addon.toml";

struct Loaded {
    manifest: AddonManifest,
    plugin: Arc<Mutex<Plugin>>,
}

/// Addon state of the running app.
#[derive(Default)]
pub struct Addons {
    loaded: Mutex<HashMap<String, Arc<Loaded>>>,
    /// Last error per addon, shown on the Addons page.
    errors: Mutex<HashMap<String, String>>,
    /// Last `schedule.tick` per addon (unix ms).
    last_tick: Mutex<HashMap<String, i64>>,
    /// OAuth access tokens (refresh tokens are in the keychain).
    pub tokens: Arc<TokenCache>,
    /// Running account sign-ins by addon id; sending cancels.
    sign_ins: Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
    /// One (re)load at a time, so that none puts back older account settings.
    reloading: tokio::sync::Mutex<()>,
    /// Publishers the server's registry names (their keys are trusted next to the built-in ones).
    publishers: Mutex<Vec<crate::registry::Publisher>>,
    /// What the person's organizations allow.
    rules: Mutex<Vec<crate::registry::OrgRule>>,
}

/// Folder with one sub-folder per installed addon.
pub fn addons_dir(app: &AppHandle) -> std::io::Result<PathBuf> {
    let dir = crate::instance::data_dir(app)
        .map_err(std::io::Error::other)?
        .join("addons");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The installed manifest of an addon.
pub fn read_manifest(dir: &Path) -> Result<AddonManifest, String> {
    let src =
        std::fs::read_to_string(dir.join(MANIFEST_FILE)).map_err(|e| format!("{MANIFEST_FILE}: {e}"))?;
    AddonManifest::parse(&src).map_err(|e| e.to_string())
}

// --------------------------------------------------------------------------
// Host functions
// --------------------------------------------------------------------------

/// Shows a desktop notification (title, body).
pub type NotifyFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// A member of an organization as its server lists them.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct OrgPerson {
    pub id: String,
    pub name: Option<String>,
    /// A server may leave an address out.
    #[serde(default)]
    pub email: Option<String>,
}

/// The members of an organization (by its id), from its server.
pub type PeopleFn = Arc<dyn Fn(&str) -> Result<Vec<OrgPerson>, String> + Send + Sync>;

/// How long a fetched list of members is used again.
const PEOPLE_TTL: Duration = Duration::from_secs(10 * 60);

type PeopleCache = Mutex<HashMap<String, (std::time::Instant, Vec<OrgPerson>)>>;

/// [`PeopleFn`] of the running app: asks the signed-in server, remembering the answer for a while.
fn server_people(app: AppHandle) -> PeopleFn {
    static CACHE: std::sync::OnceLock<PeopleCache> = std::sync::OnceLock::new();
    Arc::new(move |org_id| {
        let (server, token) = block_on(crate::account::current_token(&app))?
            .ok_or_else(|| "sign in to read the people of the organization".to_string())?;
        let key = format!("{server}|{org_id}");
        let cache = CACHE.get_or_init(Default::default);
        if let Some((at, people)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            if at.elapsed() < PEOPLE_TTL {
                return Ok(people.clone());
            }
        }
        // The id comes from this device's database; keep it to one path segment.
        if !org_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("unexpected organization id".into());
        }
        let (discovery, _) = crate::account::discover(&server)?;
        let url = format!(
            "{}/v1/orgs/{org_id}/directory",
            discovery.api_url.trim_end_matches('/')
        );
        let (status, text) = crate::org::call("GET", &url, &token, None)?;
        if status != 200 {
            return Err(format!("the server answered {status} for the directory"));
        }
        let people: Vec<OrgPerson> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (std::time::Instant::now(), people.clone()));
        Ok(people)
    })
}

/// What the host functions use besides the core; the app passes Tauri
/// based ones, tests their own.
#[derive(Clone)]
pub struct HostServices {
    pub core: Arc<zeima_core::Core>,
    pub notify: NotifyFn,
    /// Called after an addon created an entry, so windows reload.
    pub entries_changed: Arc<dyn Fn() + Send + Sync>,
    /// Called after an addon answered a meeting.
    pub meetings_changed: Arc<dyn Fn() + Send + Sync>,
    pub people: PeopleFn,
    pub secrets: Secrets,
    /// HTTP for the account sign-in's token requests.
    pub post_form: PostForm,
    /// HTTP for add-ons' OAuth token requests: public addresses only.
    pub addon_post_form: PostForm,
    pub tokens: Arc<TokenCache>,
}

impl HostServices {
    pub fn for_app(app: &AppHandle) -> Self {
        let notify_app = app.clone();
        let changed_app = app.clone();
        let meetings_app = app.clone();
        Self {
            core: app.state::<AppState>().core.clone(),
            secrets: Arc::new(Keychain),
            post_form: crate::oauth::http_post_form(),
            addon_post_form: crate::oauth::http_post_form_public(),
            tokens: app.state::<Addons>().tokens.clone(),
            notify: Arc::new(move |title, body| {
                let _ = notify_app.notification().builder().title(title).body(body).show();
            }),
            entries_changed: Arc::new(move || {
                let app = changed_app.clone();
                tauri::async_runtime::spawn(async move {
                    crate::commands::changed(&app, &[DataKind::Entry]).await;
                });
            }),
            meetings_changed: Arc::new(move || {
                let app = meetings_app.clone();
                tauri::async_runtime::spawn(async move {
                    crate::commands::changed(&app, &[DataKind::Timeline]).await;
                });
            }),
            people: server_people(app.clone()),
        }
    }
}

/// What a plugin's host calls run with.
struct HostCtx {
    services: HostServices,
    addon_id: String,
    addon_name: String,
    granted: Vec<Permission>,
    /// The accounts that are set up, resolved at load.
    oauth: Vec<AddonProvider>,
    /// Every account the manifest declares.
    oauth_declared: Vec<String>,
}

impl HostCtx {
    fn require(&self, p: Permission) -> Result<(), extism::Error> {
        if self.granted.contains(&p) {
            Ok(())
        } else {
            let name = serde_json::to_value(p)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string));
            Err(extism::Error::msg(format!(
                "permission '{}' was not granted",
                name.unwrap_or_default()
            )))
        }
    }

    fn core(&self) -> Arc<zeima_core::Core> {
        self.services.core.clone()
    }
}

/// Converts between the core's and the SDK's JSON-compatible types.
fn convert<A: Serialize, B: DeserializeOwned>(value: A) -> Result<B, extism::Error> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

/// Entries for addons, with local start and end in `tz`.
pub fn sdk_entries(entries: Vec<zeima_core::model::TimeEntry>, tz: chrono_tz::Tz) -> Vec<sdk::Entry> {
    let local = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|d| d.with_timezone(&tz).format("%Y-%m-%dT%H:%M").to_string())
    };
    entries
        .into_iter()
        .filter_map(|e| {
            let (start, end) = (local(e.start_at), e.end_at.and_then(local));
            let mut out: sdk::Entry = serde_json::from_value(serde_json::to_value(e).ok()?).ok()?;
            out.local_start = start;
            out.local_end = end;
            Some(out)
        })
        .collect()
}

/// Host calls run on the plugin's blocking thread; core calls are async.
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tauri::async_runtime::block_on(f)
}

type HostResult = Result<(), extism::Error>;

/// Runs a host function: decodes the JSON input, checks the permission,
/// calls `f` and writes the JSON output.
fn host<I, O>(
    plugin: &mut CurrentPlugin,
    inputs: &[Val],
    outputs: &mut [Val],
    user_data: UserData<HostCtx>,
    permission: Option<Permission>,
    f: impl FnOnce(&HostCtx, I) -> Result<O, extism::Error>,
) -> HostResult
where
    I: DeserializeOwned,
    O: Serialize,
{
    let Json(input): Json<I> = plugin.memory_get_val(&inputs[0])?;
    let ctx = user_data.get()?;
    let ctx = ctx.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = permission {
        ctx.require(p)?;
    }
    let output = f(&ctx, input)?;
    let handle = plugin.memory_new(Json(output))?;
    outputs[0] = plugin.memory_to_val(handle);
    Ok(())
}

fn zeima_list_entries(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::EntriesRead),
        |ctx, range: sdk::Range| {
            let entries = block_on(ctx.core().list_entries(Range {
                from: range.from,
                to: range.to,
            }))?;
            convert::<_, Vec<sdk::Entry>>(entries)
        },
    )
}

fn zeima_list_projects(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, Some(Permission::ProjectsRead), |ctx, (): ()| {
        convert::<_, Vec<sdk::Project>>(block_on(ctx.core().list_projects(true))?)
    })
}

fn zeima_list_activities(
    p: &mut CurrentPlugin,
    i: &[Val],
    o: &mut [Val],
    u: UserData<HostCtx>,
) -> HostResult {
    host(p, i, o, u, Some(Permission::ActivitiesRead), |ctx, (): ()| {
        convert::<_, Vec<sdk::Activity>>(block_on(ctx.core().list_activities(true))?)
    })
}

/// Most days one `list_work_days` call may ask for.
const MAX_WORK_DAYS: i64 = 366;

fn parse_date(text: &str) -> Result<chrono::NaiveDate, extism::Error> {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| extism::Error::msg(format!("'{text}' is not a date like 2026-10-05")))
}

fn date_range(range: &sdk::DateRange) -> Result<(chrono::NaiveDate, chrono::NaiveDate), extism::Error> {
    let (from, to) = (parse_date(&range.from)?, parse_date(&range.to)?);
    if to < from {
        return Err(extism::Error::msg("the range ends before it starts"));
    }
    Ok((from, to))
}

/// Every workspace the person can read: personal, then the organizations'.
fn cores(ctx: &HostCtx) -> Vec<Arc<zeima_core::Core>> {
    block_on(crate::workspaces::cores_of(&ctx.services.core))
}

fn zeima_list_workspaces(
    p: &mut CurrentPlugin,
    i: &[Val],
    o: &mut [Val],
    u: UserData<HostCtx>,
) -> HostResult {
    host(p, i, o, u, None, |ctx, (): ()| {
        Ok(cores(ctx)
            .iter()
            .map(|c| c.ctx().workspace_id.clone())
            .collect::<Vec<_>>())
    })
}

fn zeima_list_meetings(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::MeetingsRead),
        |ctx, range: sdk::Range| {
            // Meetings exist in organizations' workspaces; the personal one has none.
            let mut all = Vec::new();
            for core in cores(ctx).iter().filter(|c| c.ctx().shared) {
                let list = block_on(core.meetings_between(range.from, range.to))?;
                let mut list = convert::<_, Vec<sdk::MeetingOccurrence>>(list)?;
                for o in &mut list {
                    o.is_organizer = o.meeting.user_id == core.ctx().user_id;
                }
                all.extend(list);
            }
            all.sort_by(|a, b| (a.start_at, &a.meeting.id).cmp(&(b.start_at, &b.meeting.id)));
            Ok(all)
        },
    )
}

/// The organization workspace that holds a meeting the person takes part in.
fn meeting_in(
    ctx: &HostCtx,
    id: &str,
) -> Result<(Arc<zeima_core::Core>, zeima_core::Meeting), extism::Error> {
    for core in cores(ctx).into_iter().filter(|c| c.ctx().shared) {
        match block_on(core.get_meeting(id)) {
            Ok(m) => {
                let me = &core.ctx().user_id;
                if m.user_id != *me && !m.attendee_ids.contains(me) {
                    break;
                }
                return Ok((core, m));
            }
            Err(zeima_core::Error::NotFound { .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(extism::Error::msg("no meeting of yours has that id"))
}

fn zeima_meeting_people(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::PeopleRead),
        |ctx, meeting_id: String| {
            let (core, meeting) = meeting_in(ctx, &meeting_id)?;
            let workspace = &core.ctx().workspace_id;
            let org_id = block_on(core.workspaces())?
                .into_iter()
                .find(|w| w.id == *workspace)
                .and_then(|w| w.org_id)
                .ok_or_else(|| extism::Error::msg("the meeting belongs to no organization"))?;
            let known = (ctx.services.people)(&org_id).map_err(extism::Error::msg)?;
            // Only the people of this meeting, never the whole directory.
            Ok(std::iter::once(&meeting.user_id)
                .chain(&meeting.attendee_ids)
                .map(|id| {
                    let found = known.iter().find(|p| p.id == *id);
                    sdk::Person {
                        user_id: id.clone(),
                        name: found.and_then(|p| p.name.clone()),
                        email: found.and_then(|p| p.email.clone()),
                        is_me: *id == core.ctx().user_id,
                        is_organizer: *id == meeting.user_id,
                    }
                })
                .collect::<Vec<_>>())
        },
    )
}

fn zeima_respond_to_meeting(
    p: &mut CurrentPlugin,
    i: &[Val],
    o: &mut [Val],
    u: UserData<HostCtx>,
) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::MeetingsRespond),
        |ctx, answer: sdk::MeetingAnswer| {
            let (core, _) = meeting_in(ctx, &answer.meeting_id)?;
            let status: zeima_core::RsvpStatus = answer.status.parse()?;
            block_on(core.respond_to_meeting(&answer.meeting_id, status, answer.occurrence_at))?;
            (ctx.services.meetings_changed)();
            Ok(())
        },
    )
}

fn zeima_list_absences(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::AbsencesRead),
        |ctx, range: sdk::DateRange| {
            let (from, to) = date_range(&range)?;
            let mut all = Vec::new();
            for core in cores(ctx) {
                let mut list = convert::<_, Vec<sdk::Absence>>(block_on(core.list_absences(from, to))?)?;
                let types = block_on(core.list_absence_types())?;
                for a in &mut list {
                    a.workspace_id = core.ctx().workspace_id.clone();
                    if let Some(t) = types.iter().find(|t| t.id == a.type_id) {
                        a.type_name = t.name.clone();
                        a.type_key = t.key.clone();
                    }
                }
                all.extend(list);
            }
            all.sort_by(|a, b| (&a.start_date, &a.id).cmp(&(&b.start_date, &b.id)));
            Ok(all)
        },
    )
}

fn zeima_list_work_days(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::WorkRead),
        |ctx, range: sdk::DateRange| {
            let (from, to) = date_range(&range)?;
            if (to - from).num_days() >= MAX_WORK_DAYS {
                return Err(extism::Error::msg(format!(
                    "ask for at most {MAX_WORK_DAYS} days at a time"
                )));
            }
            convert::<_, Vec<sdk::WorkDay>>(block_on(ctx.core().work_days(from, to))?)
        },
    )
}

fn zeima_list_tags(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, Some(Permission::TagsRead), |ctx, (): ()| {
        convert::<_, Vec<sdk::Tag>>(block_on(ctx.core().list_tags())?)
    })
}

fn zeima_list_cost_centers(
    p: &mut CurrentPlugin,
    i: &[Val],
    o: &mut [Val],
    u: UserData<HostCtx>,
) -> HostResult {
    host(p, i, o, u, Some(Permission::CostCentersRead), |ctx, (): ()| {
        convert::<_, Vec<sdk::CostCenter>>(block_on(ctx.core().list_cost_centers())?)
    })
}

fn zeima_create_entry(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::EntriesWrite),
        |ctx, n: sdk::NewEntry| {
            let input = EntryInput {
                activity_id: n.activity_id,
                project_id: n.project_id,
                start_at: n.start_at,
                end_at: Some(n.end_at),
                tz: None,
                note: n.note,
                billable: n.billable,
                tag_ids: n.tag_ids,
                cost_center_id: n.cost_center_id,
            };
            // Recorded as the addon's, so its own events are not sent back to it.
            let entry = block_on(ctx.core().create_entry_from(
                input,
                EntrySource::Addon,
                Some(ctx.addon_id.clone()),
            ))?;
            (ctx.services.entries_changed)();
            convert::<_, sdk::Entry>(entry)
        },
    )
}

/// An addon may show at most this many notifications a minute (a flood is a nuisance and a way to bury real ones).
const NOTIFICATIONS_PER_MINUTE: usize = 5;

fn notification_allowed(addon_id: &str) -> bool {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    static RECENT: OnceLock<Mutex<HashMap<String, VecDeque<Instant>>>> = OnceLock::new();
    let mut all = RECENT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let list = all.entry(addon_id.to_string()).or_default();
    let now = Instant::now();
    while list
        .front()
        .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
    {
        list.pop_front();
    }
    if list.len() >= NOTIFICATIONS_PER_MINUTE {
        return false;
    }
    list.push_back(now);
    true
}

fn zeima_notify(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::Notify),
        |ctx, n: sdk::Notification| {
            if !notification_allowed(&ctx.addon_id) {
                return Err(extism::Error::msg(
                    "too many notifications; try again in a minute",
                ));
            }
            // The addon's name in the title, so users know where it comes from.
            let title = format!("{} · {}", ctx.addon_name, n.title);
            (ctx.services.notify)(&title, &n.body);
            Ok(())
        },
    )
}

fn zeima_kv_get(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, key: String| {
        Ok(block_on(ctx.core().addon_kv_get(&ctx.addon_id, &key))?)
    })
}

fn zeima_kv_set(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, w: sdk::KvWrite| {
        Ok(block_on(ctx.core().addon_kv_set(
            &ctx.addon_id,
            &w.key,
            w.value.as_deref(),
        ))?)
    })
}

fn zeima_kv_keys(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, prefix: String| {
        Ok(block_on(ctx.core().addon_kv_keys(&ctx.addon_id, &prefix))?)
    })
}

fn secret_entry(ctx: &HostCtx, key: &str) -> Result<(String, String), extism::Error> {
    if key.is_empty() || key.len() > MAX_SECRET_KEY_BYTES {
        return Err(extism::Error::msg(format!(
            "secret keys have 1–{MAX_SECRET_KEY_BYTES} bytes"
        )));
    }
    let name = format!("secret:{key}");
    Ok((entry_name(&ctx.addon_id, &name), name))
}

fn zeima_secret_get(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, key: String| {
        let (entry, _) = secret_entry(ctx, &key)?;
        ctx.services.secrets.get(&entry).map_err(extism::Error::msg)
    })
}

fn zeima_secret_set(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, w: sdk::SecretWrite| {
        let (entry, name) = secret_entry(ctx, &w.key)?;
        match &w.value {
            Some(value) => ctx.services.secrets.set(&entry, value),
            None => ctx.services.secrets.delete(&entry),
        }
        .map_err(extism::Error::msg)?;
        // The name, so uninstalling can delete the entry.
        block_on(
            ctx.core()
                .set_addon_secret_name(&ctx.addon_id, &name, w.value.is_some()),
        )?;
        Ok(())
    })
}

fn zeima_oauth_token(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::Network),
        |ctx, provider_id: String| {
            let Some(account) = ctx.oauth.iter().find(|a| a.provider.id == provider_id) else {
                // Not set up yet: like not connected, so the add-on waits quietly.
                if ctx.oauth_declared.contains(&provider_id) {
                    return Ok(None);
                }
                return Err(extism::Error::msg(format!(
                    "no [[oauth]] provider '{provider_id}'"
                )));
            };
            let provider = &account.provider;
            let s = &ctx.services;
            let token = crate::oauth::access_token(
                &ctx.addon_id,
                provider,
                &account.grant,
                s.secrets.as_ref(),
                &s.addon_post_form,
                &s.tokens,
                s.core.now_ms(),
            )
            .map_err(extism::Error::msg)?;
            let name = crate::oauth::secret_name(&provider.id);
            // A grant that is kept belongs to a newer sign-in than this call: leave it recorded.
            if token.is_none()
                && s.secrets
                    .get(&entry_name(&ctx.addon_id, &name))
                    .map_err(extism::Error::msg)?
                    .is_none()
            {
                // Not connected (any more): the Addons page shows it.
                block_on(ctx.core().set_addon_secret_name(&ctx.addon_id, &name, false))?;
            }
            Ok(token)
        },
    )
}

// --------------------------------------------------------------------------
// Loading and calling
// --------------------------------------------------------------------------

/// Settings as Extism config: saved values over manifest defaults.
fn config(manifest: &AddonManifest, saved: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    manifest
        .settings
        .iter()
        .filter_map(|field| {
            let value = saved
                .get(&field.key)
                .cloned()
                .or_else(|| field.default.clone())
                .or_else(|| (field.kind == SettingType::Boolean).then(|| "false".to_string()))?;
            Some((field.key.clone(), value))
        })
        .collect()
}

/// Hosts from `host_settings` that the person saved with a value of their own. A manifest default is the
/// add-on's choice, not theirs, so it never makes a host private.
fn private_hosts(manifest: &AddonManifest, saved: &BTreeMap<String, String>) -> Vec<String> {
    manifest
        .host_settings
        .iter()
        .filter_map(|key| {
            let value = saved.get(key)?;
            let field = manifest.settings.iter().find(|f| &f.key == key)?;
            if field.default.as_deref().is_some_and(|d| d.trim() == value.trim()) {
                return None;
            }
            zeima_core::addon::host_of_address(value)
        })
        .collect()
}

/// Saved values that are only the previous manifest's default for a host setting: the form saves untouched fields
/// too, so such a value was never typed by the person. After an update they are dropped, otherwise a changed or
/// removed default would turn the old one into "typed" and make its host private.
pub(crate) fn without_old_defaults(
    old: &AddonManifest,
    new: &AddonManifest,
    saved: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut kept = saved.clone();
    for key in &new.host_settings {
        let old_default = old
            .settings
            .iter()
            .find(|f| &f.key == key)
            .and_then(|f| f.default.as_deref());
        if let (Some(value), Some(default)) = (saved.get(key), old_default) {
            if value.trim() == default.trim() {
                kept.remove(key);
            }
        }
    }
    kept
}

fn build_plugin(
    services: &HostServices,
    dir: &Path,
    manifest: &AddonManifest,
    record: &AddonRecord,
    accounts: &BTreeMap<String, OAuthConfig>,
) -> Result<Plugin, String> {
    // Hosts the person typed into a setting may be on their own network (a self-hosted server); the names in the
    // manifest may not (vendor/README-ZEIMA.md).
    let settings = config(manifest, &record.settings);
    let typed = private_hosts(manifest, &record.settings);
    let mut wasm_manifest = Manifest::new([Wasm::file(dir.join(&manifest.wasm))])
        .with_timeout(CALL_TIMEOUT)
        .with_memory_max(MEMORY_PAGES)
        .with_config(settings.clone().into_iter())
        .with_config_key("zeima.private_hosts", typed.join(","));
    if record.granted.contains(&Permission::Network) {
        let hosts = manifest.effective_hosts(&config(manifest, &record.settings));
        wasm_manifest = wasm_manifest.with_allowed_hosts(hosts.into_iter());
    }
    let data = UserData::new(HostCtx {
        services: services.clone(),
        addon_id: manifest.id.clone(),
        addon_name: manifest.name.clone(),
        granted: record.granted.clone(),
        oauth: manifest
            .oauth
            .iter()
            .filter_map(|p| AddonProvider::resolve(p, &accounts.get(&p.id).cloned().unwrap_or_default()))
            .collect(),
        oauth_declared: manifest.oauth.iter().map(|p| p.id.clone()).collect(),
    });
    PluginBuilder::new(wasm_manifest)
        .with_wasi(false)
        .with_function(
            sdk::host_fns::LIST_ENTRIES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_entries,
        )
        .with_function(
            sdk::host_fns::LIST_PROJECTS,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_projects,
        )
        .with_function(
            sdk::host_fns::LIST_ACTIVITIES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_activities,
        )
        .with_function(
            sdk::host_fns::LIST_MEETINGS,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_meetings,
        )
        .with_function(
            sdk::host_fns::LIST_ABSENCES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_absences,
        )
        .with_function(
            sdk::host_fns::LIST_WORK_DAYS,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_work_days,
        )
        .with_function(
            sdk::host_fns::LIST_TAGS,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_tags,
        )
        .with_function(
            sdk::host_fns::LIST_COST_CENTERS,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_cost_centers,
        )
        .with_function(
            sdk::host_fns::CREATE_ENTRY,
            [PTR],
            [PTR],
            data.clone(),
            zeima_create_entry,
        )
        .with_function(sdk::host_fns::NOTIFY, [PTR], [PTR], data.clone(), zeima_notify)
        .with_function(sdk::host_fns::KV_GET, [PTR], [PTR], data.clone(), zeima_kv_get)
        .with_function(sdk::host_fns::KV_SET, [PTR], [PTR], data.clone(), zeima_kv_set)
        .with_function(sdk::host_fns::KV_KEYS, [PTR], [PTR], data.clone(), zeima_kv_keys)
        .with_function(
            sdk::host_fns::SECRET_GET,
            [PTR],
            [PTR],
            data.clone(),
            zeima_secret_get,
        )
        .with_function(
            sdk::host_fns::SECRET_SET,
            [PTR],
            [PTR],
            data.clone(),
            zeima_secret_set,
        )
        .with_function(
            sdk::host_fns::OAUTH_TOKEN,
            [PTR],
            [PTR],
            data.clone(),
            zeima_oauth_token,
        )
        .with_function(
            sdk::host_fns::LIST_WORKSPACES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_workspaces,
        )
        .with_function(
            sdk::host_fns::MEETING_PEOPLE,
            [PTR],
            [PTR],
            data.clone(),
            zeima_meeting_people,
        )
        .with_function(
            sdk::host_fns::RESPOND_TO_MEETING,
            [PTR],
            [PTR],
            data,
            zeima_respond_to_meeting,
        )
        .build()
        .map_err(|e| format!("could not load {}: {e}", manifest.wasm))
}

impl Addons {
    pub fn set_trust(
        &self,
        publishers: Vec<crate::registry::Publisher>,
        rules: Vec<crate::registry::OrgRule>,
    ) {
        *self.publishers.lock().unwrap_or_else(|e| e.into_inner()) = publishers;
        *self.rules.lock().unwrap_or_else(|e| e.into_inner()) = rules;
    }

    pub fn set_publishers(&self, publishers: Vec<crate::registry::Publisher>) {
        *self.publishers.lock().unwrap_or_else(|e| e.into_inner()) = publishers;
    }

    pub fn set_rules(&self, rules: Vec<crate::registry::OrgRule>) {
        *self.rules.lock().unwrap_or_else(|e| e.into_inner()) = rules;
    }

    pub fn trust_snapshot(&self) -> (Vec<crate::registry::Publisher>, Vec<crate::registry::OrgRule>) {
        (
            self.publishers.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            self.rules.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        )
    }

    /// Who signed this package, if the app trusts them.
    pub fn signature_of(
        &self,
        package: &crate::commands_addons::Package,
    ) -> zeima_core::addon_sig::SignatureCheck {
        let (publishers, _) = self.trust_snapshot();
        zeima_core::addon_sig::check(
            &package.manifest_src,
            &package.wasm,
            package.signature.as_deref(),
            &crate::registry::trusted_keys(&publishers),
        )
    }

    /// Why an addon may not run here: an organization's rules. `None` if it may.
    pub fn blocked(&self, id: &str, signature: &zeima_core::addon_sig::SignatureCheck) -> Option<String> {
        let (_, rules) = self.trust_snapshot();
        crate::registry::refused_by(&rules, id, signature)
    }

    /// Why this package may not be installed: a signature that does not match, or the rules.
    pub fn install_blocked(
        &self,
        id: &str,
        signature: &zeima_core::addon_sig::SignatureCheck,
    ) -> Option<String> {
        if signature.status == zeima_core::addon_sig::SignatureStatus::Invalid {
            return Some("The signature does not match the files: the addon was changed after it was signed, or it is damaged.".into());
        }
        self.blocked(id, signature)
    }

    fn set_error(&self, id: &str, error: Option<String>) {
        let mut errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        match error {
            Some(e) => {
                eprintln!("addon {id}: {e}");
                errors.insert(id.to_string(), e);
            }
            None => {
                errors.remove(id);
            }
        }
    }

    pub fn error(&self, id: &str) -> Option<String> {
        self.errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    pub fn is_loaded(&self, id: &str) -> bool {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
    }

    fn loaded(&self) -> Vec<Arc<Loaded>> {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn unload(&self, id: &str) {
        self.loaded.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// (Re)loads an addon if it is enabled, otherwise unloads it.
    pub async fn reload(&self, app: &AppHandle, record: &AddonRecord) {
        let _one_at_a_time = self.reloading.lock().await;
        self.unload(&record.id);
        if !record.enabled {
            self.set_error(&record.id, None);
            return;
        }
        let signature = addons_dir(app)
            .map(|d| crate::registry::installed_signature(&d.join(&record.id)))
            .unwrap_or_else(|_| zeima_core::addon_sig::SignatureCheck::unsigned());
        if let Some(reason) = self.blocked(&record.id, &signature) {
            self.set_error(&record.id, Some(reason));
            return;
        }
        let accounts = app.state::<AppState>().core.addon_oauth_config(&record.id).await;
        let result = addons_dir(app).map_err(|e| e.to_string()).and_then(|dir| {
            let dir = dir.join(&record.id);
            let manifest = read_manifest(&dir)?;
            let accounts = accounts.map_err(|e| e.to_string())?;
            let services = HostServices::for_app(app);
            let plugin = build_plugin(&services, &dir, &manifest, record, &accounts)?;
            Ok(Loaded {
                manifest,
                plugin: Arc::new(Mutex::new(plugin)),
            })
        });
        match result {
            Ok(loaded) => {
                self.set_error(&record.id, None);
                self.loaded
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(record.id.clone(), Arc::new(loaded));
            }
            Err(e) => self.set_error(&record.id, Some(e)),
        }
    }

    /// Calls an exported function with JSON input; errors are recorded.
    async fn call(
        &self,
        addon: &Arc<Loaded>,
        function: &'static str,
        input: String,
        timeout: Duration,
    ) -> Option<String> {
        let plugin = addon.plugin.clone();
        let task = tauri::async_runtime::spawn_blocking(move || {
            let mut plugin = plugin.lock().unwrap_or_else(|e| e.into_inner());
            if !plugin.function_exists(function) {
                return Err(format!("the addon does not export `{function}`"));
            }
            plugin
                .call::<&str, String>(function, &input)
                .map_err(|e| format!("{function}: {}", e.root_cause()))
        });
        let id = &addon.manifest.id;
        match tokio::time::timeout(timeout, task).await {
            Ok(Ok(Ok(out))) => Some(out),
            Ok(Ok(Err(e))) => {
                self.set_error(id, Some(e));
                None
            }
            Ok(Err(e)) => {
                self.set_error(id, Some(format!("{function} crashed: {e}")));
                None
            }
            Err(_) => {
                self.set_error(
                    id,
                    Some(format!("{function} took longer than {} ms", timeout.as_millis())),
                );
                None
            }
        }
    }

    /// Sends a domain event to every enabled addon that declared its hook.
    pub async fn dispatch(&self, event: &DomainEvent) {
        let hook = event.hook();
        // An addon does not get events about entries it created itself,
        // which would invite endless loops.
        let created_by = match event {
            DomainEvent::EntryCreated { entry } | DomainEvent::EntryUpdated { entry } => {
                entry.source_ref.as_deref()
            }
            _ => None,
        };
        let addons: Vec<_> = self
            .loaded()
            .into_iter()
            .filter(|a| a.manifest.hooks.iter().any(|h| h.as_str() == hook))
            .filter(|a| created_by != Some(a.manifest.id.as_str()))
            .collect();
        if addons.is_empty() {
            return;
        }
        let Ok(input) = serde_json::to_string(event) else {
            return;
        };
        for addon in addons {
            self.call(&addon, "on_event", input.clone(), CALL_TIMEOUT).await;
        }
    }

    /// Sends an event the app raises itself (not a core domain event) to every
    /// enabled addon that declared the hook: `meeting.changed`, `absence.changed`.
    /// `fields` are added next to `type`.
    pub async fn dispatch_app_event(&self, hook: &str, fields: serde_json::Value) {
        let addons: Vec<_> = self
            .loaded()
            .into_iter()
            .filter(|a| a.manifest.hooks.iter().any(|h| h.as_str() == hook))
            .collect();
        if addons.is_empty() {
            return;
        }
        let mut event = serde_json::json!({ "type": hook });
        if let (Some(base), serde_json::Value::Object(extra)) = (event.as_object_mut(), fields) {
            base.extend(extra);
        }
        let Ok(input) = serde_json::to_string(&event) else {
            return;
        };
        for addon in addons {
            self.call(&addon, "on_event", input.clone(), CALL_TIMEOUT).await;
        }
    }

    /// Manifest of a loaded addon.
    pub fn manifest(&self, id: &str) -> Option<AddonManifest> {
        self.loaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(|a| a.manifest.clone())
    }

    /// The next `tick` calls the addon's `schedule.tick` (e.g. right after
    /// an account was connected).
    pub fn tick_soon(&self, id: &str) {
        self.last_tick
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    /// Registers a sign-in for the addon, cancelling one still running.
    pub fn begin_sign_in(&self, id: &str) -> tokio::sync::oneshot::Receiver<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let old = self
            .sign_ins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), tx);
        if let Some(old) = old {
            let _ = old.send(());
        }
        rx
    }

    /// Cancels the addon's running sign-in; `false` if there is none.
    pub fn cancel_sign_in(&self, id: &str) -> bool {
        let tx = self.sign_ins.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        tx.is_some_and(|tx| tx.send(()).is_ok())
    }

    pub fn end_sign_in(&self, id: &str) {
        let mut map = self.sign_ins.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(id).is_some_and(|tx| tx.is_closed()) {
            map.remove(id);
        }
    }

    /// Participants' answers from other systems for one date of a meeting: (addon id, addon name, answer).
    pub async fn meeting_responses(
        &self,
        request: &sdk::MeetingResponsesRequest,
    ) -> Vec<(String, String, sdk::ExternalResponse)> {
        let input = serde_json::to_string(request).unwrap_or_default();
        let mut out = Vec::new();
        for addon in self.loaded() {
            if !addon.manifest.hooks.contains(&Hook::MeetingResponses) {
                continue;
            }
            let Some(json) = self
                .call(&addon, "meeting_responses", input.clone(), TIMELINE_TIMEOUT)
                .await
            else {
                continue;
            };
            match serde_json::from_str::<Vec<sdk::ExternalResponse>>(&json) {
                Ok(list) => out.extend(
                    list.into_iter()
                        .take(MAX_EXTERNAL_RESPONSES)
                        .map(|r| (addon.manifest.id.clone(), addon.manifest.name.clone(), r)),
                ),
                Err(e) => self.set_error(&addon.manifest.id, Some(format!("meeting_responses: {e}"))),
            }
        }
        out
    }

    /// The app's window got the focus: addons with `sync_on_focus` are due again if their last
    /// tick is at least a minute old. Returns whether any is.
    pub fn focused(&self, now: i64) -> bool {
        let wanting: Vec<_> = self
            .loaded()
            .into_iter()
            .filter(|a| a.manifest.sync_on_focus)
            .collect();
        let mut last = self.last_tick.lock().unwrap_or_else(|e| e.into_inner());
        let mut due = false;
        for addon in wanting {
            let id = &addon.manifest.id;
            if last
                .get(id)
                .is_none_or(|at| now.saturating_sub(*at) >= FOCUS_PAUSE_MS)
            {
                last.remove(id);
                due = true;
            }
        }
        due
    }

    /// `schedule.tick` for addons whose interval has passed; returns
    /// whether any ran (their timeline items may have changed).
    pub async fn tick(&self, now: i64, tz: chrono_tz::Tz) -> bool {
        let mut ran = false;
        for addon in self.loaded() {
            let Some(minutes) = addon.manifest.schedule_minutes else {
                continue;
            };
            if !addon.manifest.hooks.contains(&Hook::ScheduleTick) {
                continue;
            }
            let due = {
                let mut last = self.last_tick.lock().unwrap_or_else(|e| e.into_inner());
                let previous = *last.get(&addon.manifest.id).unwrap_or(&i64::MIN);
                let due = now.saturating_sub(previous) >= i64::from(minutes) * 60_000;
                if due {
                    last.insert(addon.manifest.id.clone(), now);
                }
                due
            };
            if due {
                let local = chrono::DateTime::from_timestamp_millis(now).map(|d| d.with_timezone(&tz));
                let tick = sdk::Tick {
                    now,
                    timezone: tz.name().to_string(),
                    local_date: local
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_default(),
                    local_time: local.map(|d| d.format("%H:%M").to_string()).unwrap_or_default(),
                };
                let input = serde_json::to_string(&tick).unwrap_or_default();
                self.call(&addon, "on_schedule_tick", input, CALL_TIMEOUT).await;
                ran = true;
            }
        }
        ran
    }

    /// Timeline items of all addons for `range`: (addon id, item).
    pub async fn timeline(&self, request: &sdk::TimelineRequest) -> Vec<(String, sdk::TimelineEvent)> {
        let input = serde_json::to_string(request).unwrap_or_default();
        let mut out = Vec::new();
        for addon in self.loaded() {
            if !addon.manifest.hooks.contains(&Hook::TimelineEvents) {
                continue;
            }
            let Some(json) = self
                .call(&addon, "timeline_events", input.clone(), TIMELINE_TIMEOUT)
                .await
            else {
                continue;
            };
            match serde_json::from_str::<Vec<sdk::TimelineEvent>>(&json) {
                Ok(list) => out.extend(
                    list.into_iter()
                        .filter(|e| {
                            e.end_at > e.start_at
                                && e.start_at < request.range.to
                                && e.end_at > request.range.from
                        })
                        .take(MAX_TIMELINE_ITEMS)
                        .map(|e| (addon.manifest.id.clone(), e)),
                ),
                Err(e) => self.set_error(&addon.manifest.id, Some(format!("timeline_events: {e}"))),
            }
        }
        out
    }

    /// Export formats of enabled addons: (addon id, addon name, format).
    pub fn export_formats(&self) -> Vec<(String, String, zeima_core::addon::ExportFormatDef)> {
        let mut out: Vec<_> = self
            .loaded()
            .into_iter()
            .filter(|a| a.manifest.hooks.contains(&Hook::ReportExport))
            .flat_map(|a| {
                a.manifest
                    .export_formats
                    .iter()
                    .map(|f| (a.manifest.id.clone(), a.manifest.name.clone(), f.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        out.sort_by(|a, b| a.2.name.cmp(&b.2.name));
        out
    }

    /// Runs an addon export; returns the file contents.
    pub async fn export(&self, addon_id: &str, request: &sdk::ExportRequest) -> Result<String, String> {
        let addon = self
            .loaded()
            .into_iter()
            .find(|a| a.manifest.id == addon_id && a.manifest.hooks.contains(&Hook::ReportExport))
            .ok_or_else(|| format!("addon {addon_id} is not enabled"))?;
        let input = serde_json::to_string(request).map_err(|e| e.to_string())?;
        let out = self
            .call(&addon, "export_report", input, CALL_TIMEOUT)
            .await
            .ok_or_else(|| self.error(addon_id).unwrap_or_else(|| "export failed".into()))?;
        let result: sdk::ExportResult =
            serde_json::from_str(&out).map_err(|e| format!("export_report returned invalid JSON: {e}"))?;
        Ok(result.content)
    }

    /// Quick-switch options from addons; slow or failing addons are skipped.
    pub async fn suggest(&self, query: &str) -> Vec<(String, sdk::Suggestion)> {
        let input = serde_json::to_string(&sdk::SuggestRequest { query: query.into() }).unwrap_or_default();
        let mut out = Vec::new();
        for addon in self.loaded() {
            if !addon.manifest.hooks.contains(&Hook::QuickswitchSuggest) {
                continue;
            }
            if let Some(json) = self
                .call(&addon, "quickswitch_suggest", input.clone(), SUGGEST_TIMEOUT)
                .await
            {
                match serde_json::from_str::<Vec<sdk::Suggestion>>(&json) {
                    Ok(list) => out.extend(list.into_iter().take(20).map(|s| (addon.manifest.id.clone(), s))),
                    Err(e) => self.set_error(&addon.manifest.id, Some(format!("quickswitch_suggest: {e}"))),
                }
            }
        }
        out
    }
}

/// Loads enabled addons and forwards domain events to them.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let addons = app.state::<Addons>();
        match state.core.list_addons().await {
            Ok(records) => {
                for record in records {
                    addons.reload(&app, &record).await;
                }
            }
            Err(err) => eprintln!("could not list addons: {err}"),
        }
        let mut events = state.core.subscribe();
        loop {
            match events.recv().await {
                Ok(event) => addons.dispatch(&event).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    eprintln!("addons missed {n} events");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

/// Runs the example addons from `addons/` (build them first with
/// `addons/build.sh csv-export` and `addons/build.sh recent-notes`).
#[cfg(test)]
mod tests {
    #[test]
    fn manifest_defaults_do_not_make_hosts_private() {
        let src = "id = \"com.example.feed\"\nname = \"Feed\"\nversion = \"1.0.0\"\nauthor = \"A\"\nwasm = \"a.wasm\"\n\
            permissions = [\"network\"]\nhost_settings = [\"feed\"]\n\n[[settings]]\nkey = \"feed\"\nlabel = \"Feed\"\n\
            type = \"text\"\ndefault = \"http://127.0.0.1/x\"\n";
        let manifest = AddonManifest::parse(src).unwrap();
        let mut saved = BTreeMap::new();
        assert!(super::private_hosts(&manifest, &saved).is_empty());
        saved.insert("feed".to_string(), "http://127.0.0.1/x".to_string());
        assert!(super::private_hosts(&manifest, &saved).is_empty());
        saved.insert("feed".to_string(), "http://192.168.1.5/y".to_string());
        assert_eq!(
            super::private_hosts(&manifest, &saved),
            vec!["192.168.1.5".to_string()]
        );
    }

    #[test]
    fn a_saved_old_default_is_dropped_by_an_update_so_its_host_stays_public() {
        let manifest = |default: &str| {
            let default = if default.is_empty() {
                String::new()
            } else {
                format!("default = \"{default}\"\n")
            };
            AddonManifest::parse(&format!(
                "id = \"com.example.feed\"\nname = \"Feed\"\nversion = \"1.0.0\"\nauthor = \"A\"\nwasm = \"a.wasm\"\n\
                permissions = [\"network\"]\nhost_settings = [\"feed\"]\n\n[[settings]]\nkey = \"feed\"\nlabel = \"Feed\"\n\
                type = \"text\"\n{default}"
            ))
            .unwrap()
        };
        let (v1, v2) = (
            manifest("http://127.0.0.1/x"),
            manifest("https://feeds.example.org/x"),
        );
        // v1: the form saved the untouched default.
        let saved: BTreeMap<String, String> = [("feed".to_string(), "http://127.0.0.1/x".to_string())].into();
        assert!(super::private_hosts(&v1, &saved).is_empty());
        // Without the cleanup, v2 would read it as typed.
        assert_eq!(super::private_hosts(&v2, &saved), vec!["127.0.0.1".to_string()]);
        let kept = super::without_old_defaults(&v1, &v2, &saved);
        assert!(super::private_hosts(&v2, &kept).is_empty());
        assert!(!kept.contains_key("feed"));
        // The default removed in v2: same.
        let v3 = manifest("");
        assert!(super::private_hosts(&v3, &super::without_old_defaults(&v1, &v3, &saved)).is_empty());
        // A value the person typed stays.
        let typed: BTreeMap<String, String> = [("feed".to_string(), "http://10.0.0.5/x".to_string())].into();
        assert_eq!(super::without_old_defaults(&v1, &v2, &typed), typed);
    }

    use zeima_core::clock::ManualClock;
    use zeima_core::model::ProjectInput;

    use crate::secrets::SecretStore;

    use super::*;

    const HOUR: i64 = 3_600_000;
    /// 2026-10-05 08:00 UTC.
    const T0: i64 = 1_791_187_200_000;

    struct Fixture {
        addons: Addons,
        core: Arc<zeima_core::Core>,
        notifications: Arc<Mutex<Vec<(String, String)>>>,
        secrets: Arc<crate::secrets::MemorySecrets>,
        _dir: PathBuf,
    }

    fn test_people() -> Vec<super::OrgPerson> {
        [
            ("alice", "Alice", "alice@example.com"),
            ("bob", "Bob", "bob@example.com"),
        ]
        .into_iter()
        .map(|(id, name, email)| super::OrgPerson {
            id: id.into(),
            name: Some(name.into()),
            email: Some(email.into()),
        })
        .collect()
    }

    /// Loads a built example addon with `granted`; `None` if not built.
    async fn load(package: &str, granted: &[Permission]) -> Option<Fixture> {
        load_with(package, granted, &[]).await
    }

    /// Like [`load`], with the addon's settings filled in.
    async fn load_with(package: &str, granted: &[Permission], settings: &[(&str, &str)]) -> Option<Fixture> {
        let zip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../addons/dist")
            .join(package);
        if !zip.exists() {
            eprintln!("skipped: {} not built (run addons/build.sh)", zip.display());
            return None;
        }
        let core = Arc::new(
            zeima_core::Core::open_in_memory(Arc::new(ManualClock::new(T0)))
                .await
                .unwrap(),
        );
        core.set_default_tz("UTC").unwrap();
        let crate::commands_addons::Package { manifest, wasm, .. } =
            crate::commands_addons::read_package(&zip).unwrap();
        static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        // Tests run in parallel and may load the same addon: one folder each.
        let n = LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "time-addon-test-{}-{}-{n}",
            manifest.id,
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&manifest.wasm), wasm).unwrap();
        core.save_addon(&manifest.id, &manifest.version, granted)
            .await
            .unwrap();
        if !settings.is_empty() {
            let values = settings
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            core.set_addon_settings(&manifest.id, &values).await.unwrap();
        }
        let record = core.set_addon_enabled(&manifest.id, true).await.unwrap();
        let notifications = Arc::new(Mutex::new(Vec::new()));
        let sink = notifications.clone();
        let secrets = Arc::new(crate::secrets::MemorySecrets::default());
        let services = HostServices {
            core: core.clone(),
            notify: Arc::new(move |t, b| sink.lock().unwrap().push((t.to_string(), b.to_string()))),
            entries_changed: Arc::new(|| {}),
            meetings_changed: Arc::new(|| {}),
            // The organization's server in tests: two members with addresses.
            people: Arc::new(|_| Ok(test_people())),
            secrets: secrets.clone(),
            // Every refresh succeeds.
            post_form: Arc::new(|_, _| Err("unused".into())),
            addon_post_form: Arc::new(|_, form| {
                assert!(form.contains(&("grant_type".into(), "refresh_token".into())));
                Ok((200, r#"{"access_token":"at-1","expires_in":3600}"#.into()))
            }),
            tokens: Arc::new(TokenCache::default()),
        };
        let accounts = core.addon_oauth_config(&manifest.id).await.unwrap();
        let plugin = build_plugin(&services, &dir, &manifest, &record, &accounts).unwrap();
        let addons = Addons::default();
        addons.loaded.lock().unwrap().insert(
            manifest.id.clone(),
            Arc::new(Loaded {
                manifest,
                plugin: Arc::new(Mutex::new(plugin)),
            }),
        );
        Some(Fixture {
            addons,
            core,
            notifications,
            secrets,
            _dir: dir,
        })
    }

    /// Built test fixture from `addons/host-test`.
    const HOST_TEST: &str = "dev.zeima.host-test-1.0.0.zip";

    #[tokio::test]
    async fn addon_secrets_live_in_the_keychain_under_the_addon_id() {
        let Some(f) = load(HOST_TEST, &[Permission::Network]).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        assert!(f.addons.tick(T0, chrono_tz::UTC).await);
        assert_eq!(f.addons.error(id), None);
        let stored = f.secrets.0.lock().unwrap().clone();
        assert_eq!(
            stored.into_iter().collect::<Vec<_>>(),
            vec![(
                "addon:dev.zeima.host-test:secret:api_key".to_string(),
                format!("key-{T0}")
            )]
        );
        // Only names are recorded in the database, for uninstalling.
        assert_eq!(
            f.core.addon_secret_names(id).await.unwrap(),
            vec!["secret:api_key"]
        );
        assert_eq!(f.core.addon_kv_keys(id, "").await.unwrap(), Vec::<String>::new());
        // Not due again within the interval.
        assert!(!f.addons.tick(T0 + 60_000, chrono_tz::UTC).await);
    }

    #[tokio::test]
    async fn timeline_items_carry_the_oauth_token_once_connected() {
        let Some(f) = load(HOST_TEST, &[Permission::Network]).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        let request = sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + 24 * HOUR,
            },
            timezone: "Europe/Vienna".into(),
        };
        // Not connected: no token. The broken item is dropped.
        let items = f.addons.timeline(&request).await;
        assert_eq!(f.addons.error(id), None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].0, id);
        assert_eq!(items[0].1.title, "token= key=");
        assert_eq!(items[0].1.start_at, T0 + 9 * HOUR);
        assert_eq!(items[0].1.detail.as_deref(), Some("Europe/Vienna"));

        // Connected (refresh token in the keychain): the host refreshes.
        f.secrets
            .set("addon:dev.zeima.host-test:oauth:demo", "rt-1")
            .unwrap();
        f.addons.tick(T0, chrono_tz::UTC).await;
        let items = f.addons.timeline(&request).await;
        assert_eq!(items[0].1.title, format!("token=at-1 key=key-{T0}"));
    }

    /// A call that cannot use the stored grant, because it is of another registration, leaves the account recorded.
    #[tokio::test]
    async fn a_grant_of_another_registration_stays_connected() {
        let Some(f) = load(HOST_TEST, &[Permission::Network]).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        let stored = r#"{"v":1,"rt":"rt-new","client_id":"newer","token_url":"https://login.example.com/t"}"#;
        f.secrets
            .set("addon:dev.zeima.host-test:oauth:demo", stored)
            .unwrap();
        f.core
            .set_addon_secret_name(id, "oauth:demo", true)
            .await
            .unwrap();
        let request = sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + 24 * HOUR,
            },
            timezone: "UTC".into(),
        };
        assert_eq!(f.addons.timeline(&request).await[0].1.title, "token= key=");
        assert_eq!(f.addons.error(id), None);
        assert!(f
            .core
            .addon_secret_names(id)
            .await
            .unwrap()
            .contains(&"oauth:demo".to_string()));
        let kept = f.secrets.get("addon:dev.zeima.host-test:oauth:demo").unwrap();
        assert_eq!(kept.as_deref(), Some(stored));
    }

    #[tokio::test]
    async fn oauth_tokens_need_the_network_permission() {
        let Some(f) = load(HOST_TEST, &[]).await else {
            return;
        };
        f.secrets
            .set("addon:dev.zeima.host-test:oauth:demo", "rt-1")
            .unwrap();
        let request = sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + HOUR * 24,
            },
            timezone: "UTC".into(),
        };
        assert!(f.addons.timeline(&request).await.is_empty());
        let error = f.addons.error("dev.zeima.host-test").unwrap();
        assert!(error.contains("permission 'network'"), "{error}");
    }

    /// Serves `body` for every request on a free local port; returns the
    /// address.
    fn serve_once(body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/calendar\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        format!("http://127.0.0.1:{port}/me.ics")
    }

    const ICS_FEED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:r1\r\nSUMMARY:Design review\r\nLOCATION:Room 4\r\nDTSTART:20261005T090000Z\r\nDTEND:20261005T100000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[tokio::test]
    async fn ics_addon_fetches_the_address_from_its_settings_and_shows_events() {
        let url = serve_once(ICS_FEED);
        let Some(f) = load_with(
            "dev.zeima.ics-calendar-1.0.0.zip",
            &[Permission::Network],
            &[("url", url.as_str())],
        )
        .await
        else {
            return;
        };
        let id = "dev.zeima.ics-calendar";
        assert!(f.addons.tick(T0, chrono_tz::UTC).await);
        assert_eq!(f.addons.error(id), None);
        let request = sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + 24 * HOUR,
            },
            timezone: "UTC".into(),
        };
        let items = f.addons.timeline(&request).await;
        assert_eq!(f.addons.error(id), None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1.title, "Design review");
        assert_eq!(items[0].1.detail.as_deref(), Some("Room 4"));
        assert_eq!(items[0].1.start_at, T0 + HOUR);
        assert_eq!(items[0].1.end_at, T0 + 2 * HOUR);
    }

    async fn project(core: &zeima_core::Core) -> String {
        core.create_project(ProjectInput {
            name: "Website".into(),
            alias: Some("WEB".into()),
            color: "#3b82f6".into(),
            parent_id: None,
            client: None,
            budget_minutes: None,
            budget_period: zeima_core::model::BudgetPeriod::Total,
            budget_warn_pct: 80,
            billable_default: false,
            status: zeima_core::model::ProjectStatus::Active,
            cost_center_id: None,
            visibility: Default::default(),
            manager_id: None,
            member_ids: Vec::new(),
        })
        .await
        .unwrap()
        .id
    }

    /// A manual entry on `project` with a "Work" activity.
    async fn entry_input(core: &zeima_core::Core, project: &str, note: &str) -> EntryInput {
        let activity = match core.list_activities(false).await.unwrap().into_iter().next() {
            Some(a) => a,
            None => core
                .create_activity(zeima_core::model::ActivityInput {
                    name: "Work".into(),
                    color: "#3b82f6".into(),
                    archived: false,
                })
                .await
                .unwrap(),
        };
        EntryInput {
            activity_id: Some(activity.id),
            project_id: Some(project.into()),
            start_at: T0,
            end_at: Some(T0 + HOUR + HOUR / 2),
            tz: None,
            note: note.into(),
            billable: None,
            tag_ids: vec![],
            cost_center_id: None,
        }
    }

    #[tokio::test]
    async fn csv_export_addon_writes_the_configured_csv() {
        let Some(f) = load("dev.zeima.csv-export-1.0.0.zip", &[]).await else {
            return;
        };
        let pid = project(&f.core).await;
        f.core
            .create_entry(entry_input(&f.core, &pid, "Design; review").await)
            .await
            .unwrap();
        let range = Range {
            from: T0 - HOUR,
            to: T0 + 24 * HOUR,
        };
        let entries = f.core.list_entries(range).await.unwrap();
        let request = sdk::ExportRequest {
            format_id: "entries".into(),
            range: sdk::Range {
                from: range.from,
                to: range.to,
            },
            entries: sdk_entries(entries, chrono_tz::UTC),
            projects: convert(f.core.list_projects(true).await.unwrap()).unwrap(),
            regional: sdk::Regional {
                date_format: "dmy".into(),
                number_format: "comma".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let csv = f.addons.export("dev.zeima.csv-export", &request).await.unwrap();
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(lines[0], "date;start;end;hours;project;alias;tags;note");
        assert_eq!(
            lines[1],
            "05.10.2026;08:00;09:30;1,50;Website;WEB;;\"Design; review\""
        );
    }

    #[tokio::test]
    async fn recent_notes_addon_uses_events_storage_and_suggestions() {
        let Some(f) = load("dev.zeima.recent-notes-1.0.0.zip", &[Permission::ProjectsRead]).await else {
            return;
        };
        let id = "dev.zeima.recent-notes";
        let pid = project(&f.core).await;
        let entry = f
            .core
            .create_entry(entry_input(&f.core, &pid, "Write docs").await)
            .await
            .unwrap();

        f.addons.dispatch(&DomainEvent::EntryStopped { entry }).await;
        assert_eq!(f.addons.error(id), None);
        let stored = f.core.addon_kv_get(id, "recent").await.unwrap().unwrap();
        assert!(stored.contains("Write docs"));

        let suggestions = f.addons.suggest("docs").await;
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].1.label, "Continue: Write docs");
        assert_eq!(suggestions[0].1.detail.as_deref(), Some("Website"));
        assert_eq!(suggestions[0].1.project_id.as_deref(), Some(pid.as_str()));

        // `notify` was not granted: the call fails and nothing is shown.
        let date = "2026-10-05".parse().unwrap();
        let day = f.core.work_days(date, date).await.unwrap().remove(0);
        f.addons.dispatch(&DomainEvent::DayClosed { date, day }).await;
        let error = f.addons.error(id).unwrap();
        assert!(error.contains("permission 'notify'"), "{error}");
        assert!(f.notifications.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn granted_notify_reaches_the_user_with_the_addon_name() {
        let Some(f) = load(
            "dev.zeima.recent-notes-1.0.0.zip",
            &[Permission::ProjectsRead, Permission::Notify],
        )
        .await
        else {
            return;
        };
        let pid = project(&f.core).await;
        f.core
            .create_entry(entry_input(&f.core, &pid, "").await)
            .await
            .unwrap();
        let date = "2026-10-05".parse().unwrap();
        let day = f.core.work_days(date, date).await.unwrap().remove(0);
        f.addons.dispatch(&DomainEvent::DayClosed { date, day }).await;
        assert_eq!(f.addons.error("dev.zeima.recent-notes"), None);
        let shown = f.notifications.lock().unwrap().clone();
        assert_eq!(
            shown,
            vec![(
                "Recent notes · 2026-10-05".to_string(),
                "1:30 h worked".to_string()
            )]
        );
    }

    const DIGEST: &str = "dev.zeima.day-digest";
    const DIGEST_PERMISSIONS: [Permission; 5] = [
        Permission::MeetingsRead,
        Permission::AbsencesRead,
        Permission::WorkRead,
        Permission::ActivitiesRead,
        Permission::Notify,
    ];

    #[tokio::test]
    async fn the_newer_host_calls_need_their_permissions() {
        let Some(f) = load("dev.zeima.day-digest-1.0.0.zip", &[Permission::Notify]).await else {
            return;
        };
        assert!(f.addons.tick(T0, chrono_tz::UTC).await);
        let error = f.addons.error(DIGEST).unwrap();
        assert!(error.contains("permission 'work:read'"), "{error}");
        assert!(f.notifications.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn day_digest_tells_what_the_day_holds_once_a_day() {
        let Some(f) = load("dev.zeima.day-digest-1.0.0.zip", &DIGEST_PERMISSIONS).await else {
            return;
        };
        // A working week with 8 hours a day, Monday to Friday.
        let day = |minutes| zeima_core::worktime::DayPlan {
            target_minutes: minutes,
            core_start: None,
            core_end: None,
        };
        f.core
            .save_schedule(
                None,
                zeima_core::WorkScheduleInput {
                    valid_from: "2026-01-01".parse().unwrap(),
                    model: zeima_core::worktime::ScheduleModel::Fixed,
                    days: vec![day(480), day(480), day(480), day(480), day(480), day(0), day(0)],
                },
            )
            .await
            .unwrap();
        // A morning off.
        let types = f.core.list_absence_types().await.unwrap();
        let vacation = types
            .iter()
            .find(|t| t.key.as_deref() == Some("vacation"))
            .unwrap();
        f.core
            .save_absence(
                None,
                zeima_core::model::AbsenceInput {
                    type_id: vacation.id.clone(),
                    start_date: "2026-10-05".parse().unwrap(),
                    end_date: "2026-10-05".parse().unwrap(),
                    half_day: Some(zeima_core::model::HalfDay::Am),
                    note: String::new(),
                },
            )
            .await
            .unwrap();
        // Before the hour (06:00): nothing yet.
        f.addons.tick(T0 - 2 * HOUR, chrono_tz::UTC).await;
        assert_eq!(f.addons.error(DIGEST), None);
        assert!(f.notifications.lock().unwrap().is_empty());

        // From 08:00 on: one digest with the day's target (Monday, a working day).
        assert!(f.addons.tick(T0 + 20 * 60_000, chrono_tz::UTC).await);
        assert_eq!(f.addons.error(DIGEST), None);
        let shown = f.notifications.lock().unwrap().clone();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].0, "Day digest · Today");
        assert!(shown[0].1.contains("target"), "{}", shown[0].1);
        assert!(
            shown[0].1.contains(&format!("{} (am)", vacation.name)),
            "{}",
            shown[0].1
        );
        assert_eq!(
            f.core
                .addon_kv_get(DIGEST, "last_digest")
                .await
                .unwrap()
                .as_deref(),
            Some("2026-10-05")
        );

        // Later the same day: not again.
        f.addons.tick(T0 + 5 * HOUR, chrono_tz::UTC).await;
        assert_eq!(f.notifications.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn day_digest_reacts_to_cancelled_meetings_and_decided_absences() {
        let Some(f) = load("dev.zeima.day-digest-1.0.0.zip", &DIGEST_PERMISSIONS).await else {
            return;
        };
        f.addons
            .dispatch_app_event(
                "meeting.changed",
                serde_json::json!({ "change": "cancelled", "meetingId": "m1", "meeting": { "id": "m1", "title": "Planning" } }),
            )
            .await;
        f.addons
            .dispatch_app_event(
                "absence.changed",
                serde_json::json!({
                    "change": "rejected",
                    "absenceId": "a1",
                    "absence": { "id": "a1", "startDate": "2026-10-12", "endDate": "2026-10-16", "decisionNote": "busy week" }
                }),
            )
            .await;
        // Answers and other changes are of no interest to it.
        f.addons
            .dispatch_app_event(
                "meeting.changed",
                serde_json::json!({ "change": "answered", "meetingId": "m1", "status": "accepted" }),
            )
            .await;
        assert_eq!(f.addons.error(DIGEST), None);
        assert_eq!(
            f.notifications.lock().unwrap().clone(),
            vec![
                (
                    "Day digest · Meeting cancelled".to_string(),
                    "Planning".to_string()
                ),
                (
                    "Day digest · Absence request".to_string(),
                    "2026-10-12 to 2026-10-16 was rejected: busy week".to_string()
                ),
            ]
        );
    }

    #[tokio::test]
    async fn day_digest_settings_turn_the_notifications_off() {
        let Some(f) = load_with(
            "dev.zeima.day-digest-1.0.0.zip",
            &DIGEST_PERMISSIONS,
            &[("cancelled", "false"), ("decisions", "false")],
        )
        .await
        else {
            return;
        };
        f.addons
            .dispatch_app_event(
                "meeting.changed",
                serde_json::json!({ "change": "cancelled", "meetingId": "m1", "meeting": { "title": "Planning" } }),
            )
            .await;
        f.addons
            .dispatch_app_event(
                "absence.changed",
                serde_json::json!({ "change": "approved", "absenceId": "a1", "absence": { "startDate": "2026-10-12", "endDate": "2026-10-12" } }),
            )
            .await;
        assert!(f.notifications.lock().unwrap().is_empty());
    }

    /// A signed-in person (`alice`) with an organization's workspace holding a meeting
    /// organized by `bob`; returns the handle on that workspace and the meeting's id.
    async fn organization(f: &Fixture) -> (zeima_core::Core, String) {
        f.core
            .adopt_org_workspace("ws-org", "org-1", "Acme", "alice", "Alice")
            .await
            .unwrap();
        f.core
            .set_meta(crate::workspaces::ACCOUNT_USER_KEY, "alice")
            .await
            .unwrap();
        f.core
            .adopt_org_workspace("ws-org", "org-1", "Acme", "bob", "Bob")
            .await
            .unwrap();
        let bob = f.core.scoped("ws-org", "bob");
        let meeting = bob
            .create_meeting(zeima_core::MeetingInput {
                title: "Planning".into(),
                start_at: T0 + HOUR,
                end_at: T0 + 2 * HOUR,
                tz: Some("UTC".into()),
                location: None,
                room_id: None,
                online_url: None,
                project_id: None,
                activity_id: None,
                tag_ids: Vec::new(),
                billable: false,
                cost_center_id: None,
                note: String::new(),
                rrule: None,
                attendee_ids: vec!["alice".into()],
            })
            .await
            .unwrap();
        (f.core.scoped("ws-org", "alice"), meeting.id)
    }

    const MEETING_PERMISSIONS: [Permission; 3] = [
        Permission::MeetingsRead,
        Permission::MeetingsRespond,
        Permission::PeopleRead,
    ];

    #[tokio::test]
    async fn addons_see_and_answer_the_meetings_of_organizations() {
        let Some(f) = load(HOST_TEST, &MEETING_PERMISSIONS).await else {
            return;
        };
        let (alice, meeting) = organization(&f).await;
        let seen = f.addons.suggest("meetings").await;
        assert_eq!(f.addons.error("dev.zeima.host-test"), None);
        assert_eq!(
            seen[0].1.label,
            "Planning organizer=false answer= bob <bob@example.com>, alice <alice@example.com> me"
        );
        f.addons.suggest(&format!("answer {meeting}")).await;
        assert_eq!(f.addons.error("dev.zeima.host-test"), None);
        let after = alice.meetings_between(T0, T0 + 24 * HOUR).await.unwrap();
        assert_eq!(after[0].my_status, Some(zeima_core::RsvpStatus::Accepted));
    }

    #[tokio::test]
    async fn answering_and_reading_people_need_their_permissions() {
        let Some(f) = load(HOST_TEST, &[Permission::MeetingsRead]).await else {
            return;
        };
        let (alice, meeting) = organization(&f).await;
        let id = "dev.zeima.host-test";
        f.addons.suggest("meetings").await;
        assert!(f.addons.error(id).unwrap().contains("permission 'people:read'"));
        f.addons.suggest(&format!("answer {meeting}")).await;
        assert!(f
            .addons
            .error(id)
            .unwrap()
            .contains("permission 'meetings:respond'"));
        let after = alice.meetings_between(T0, T0 + 24 * HOUR).await.unwrap();
        assert_eq!(after[0].my_status, None);
    }

    #[tokio::test]
    async fn the_microsoft_addon_loads_and_waits_for_an_account() {
        let id = "dev.zeima.microsoft-calendar";
        let Some(f) = load("dev.zeima.microsoft-calendar-1.0.0.zip", &[Permission::Network]).await else {
            return;
        };
        // The package has no app registration, so the account is not set up: the add-on gets no token (a grant
        // that is still there is not used) and waits without an error.
        let grant = "addon:dev.zeima.microsoft-calendar:oauth:microsoft";
        f.secrets.set(grant, "rt-1").unwrap();
        assert!(f.addons.tick(T0, chrono_tz::UTC).await);
        assert_eq!(f.addons.error(id), None);
        f.addons
            .dispatch_app_event(
                "absence.changed",
                serde_json::json!({ "change": "deleted", "absenceId": "a" }),
            )
            .await;
        let request = sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + 24 * HOUR,
            },
            timezone: "UTC".into(),
        };
        assert!(f.addons.timeline(&request).await.is_empty());
        let request = sdk::MeetingResponsesRequest {
            meeting_id: "m".into(),
            occurrence_at: T0,
        };
        assert!(f.addons.meeting_responses(&request).await.is_empty());
        assert_eq!(f.addons.error(id), None);
        // Focusing the window makes it due again, but not within a minute.
        assert!(!f.addons.focused(T0 + 30_000));
        assert!(f.addons.focused(T0 + 61_000));
        assert!(f.addons.tick(T0 + 61_000, chrono_tz::UTC).await);
        assert_eq!(f.addons.error(id), None);
        assert_eq!(f.secrets.get(grant).unwrap().as_deref(), Some("rt-1"));
    }
}
