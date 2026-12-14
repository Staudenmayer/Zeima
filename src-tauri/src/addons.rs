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
use zeima_core::addon::{display_safe, AddonManifest, Hook, OAuthConfig, Permission, SettingType};
use zeima_core::entry_fields::{self, EntryFields};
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
/// Most results taken from one entry-field search.
const MAX_FIELD_OPTIONS: usize = 20;
/// Longest search text given to an add-on.
const MAX_QUERY_CHARS: usize = 200;
/// Quick-switch suggestions and entry-field searches must not hold up typing.
const SUGGEST_TIMEOUT: Duration = Duration::from_millis(800);
/// Timeline items are read while the timesheet loads.
const TIMELINE_TIMEOUT: Duration = Duration::from_secs(2);
/// Most timeline items taken from one addon per request.
const MAX_TIMELINE_ITEMS: usize = 500;
/// Most outside answers taken from one addon for one meeting.
const MAX_EXTERNAL_RESPONSES: usize = 300;
/// Focusing the window syncs an addon at most this often.
const FOCUS_PAUSE_MS: i64 = 60_000;
/// The tick an add-on wants after an event: how long events are collected, and the pause since its last tick.
const EVENT_TICK_DELAY_MS: i64 = 2_000;
const EVENT_TICK_PAUSE_MS: i64 = 15_000;
/// Longest secret key.
const MAX_SECRET_KEY_BYTES: usize = 256;
/// 64 KiB pages: 1024 = 64 MiB per plugin.
const MEMORY_PAGES: u32 = 1024;

pub const MANIFEST_FILE: &str = "addon.toml";

struct Loaded {
    /// The personal core, which says whether the add-on may still run.
    core: Arc<zeima_core::Core>,
    manifest: AddonManifest,
    /// The settings and permissions the plugin was loaded with.
    record: AddonRecord,
    plugin: Arc<Mutex<Plugin>>,
}

/// The one gate every use of an add-on passes: it is the device's own, or the signed-in account's. Closed when
/// that cannot be told.
async fn active(core: &zeima_core::Core, id: &str) -> bool {
    core.addon_active(id).await.unwrap_or(false)
}

/// What a paused add-on is told.
const OTHER_ACCOUNT: &str = "addon_other_account: this add-on belongs to an account that is not signed in";

/// Addon state of the running app.
#[derive(Default)]
pub struct Addons {
    /// Add-ons that lost events and have not heard so in a tick yet.
    lost_events: Mutex<std::collections::HashSet<String>>,
    /// Add-ons with a tick scheduled after an event.
    waiting_ticks: Mutex<std::collections::HashSet<String>>,
    loaded: Mutex<HashMap<String, Arc<Loaded>>>,
    /// Last error per addon, shown on the Addons page.
    errors: Mutex<HashMap<String, String>>,
    /// Last `schedule.tick` per addon (unix ms).
    last_tick: Mutex<HashMap<String, i64>>,
    /// OAuth access tokens (refresh tokens are in the keychain).
    pub tokens: Arc<TokenCache>,
    /// Running account sign-ins by addon id; sending cancels.
    sign_ins: Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
    /// Held while the signed-in account is recorded.
    pub identity_lock: Arc<tokio::sync::Mutex<()>>,
    /// The signed-in account the add-ons were last loaded for.
    applied_identity: tokio::sync::Mutex<Option<Option<String>>>,
    /// Held while a secret setting, the address it is bound to or the add-on's files change.
    pub secret_lock: tokio::sync::Mutex<()>,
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
        // Per account: what one may see of a directory is not for the next.
        let user = crate::account::user_from_token(&token)
            .ok_or_else(|| "sign in to read the people of the organization".to_string())?;
        let key = format!("{server}|{}|{org_id}", user.id);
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
    /// The manifest and settings the plugin was loaded with.
    manifest: AddonManifest,
    loaded_record: AddonRecord,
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

    fn require_active(&self) -> Result<(), extism::Error> {
        if block_on(active(&self.services.core, &self.addon_id)) {
            Ok(())
        } else {
            Err(extism::Error::msg(OTHER_ACCOUNT))
        }
    }
}

/// Converts between the core's and the SDK's JSON-compatible types.
fn convert<A: Serialize, B: DeserializeOwned>(value: A) -> Result<B, extism::Error> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

/// An entry as one add-on sees it: of the add-on fields only its own.
fn sdk_entry(entry: zeima_core::model::TimeEntry, addon_id: &str) -> Result<sdk::Entry, extism::Error> {
    let fields = convert(entry_fields::of_addon(&entry.addon_fields, addon_id))?;
    let mut out: sdk::Entry = convert(entry)?;
    out.fields = fields;
    out.workspace_kind = "personal".into();
    Ok(out)
}

/// An organization's workspace whose entries an add-on may receive, as the person agreed to for this address.
struct OrgView {
    core: Arc<zeima_core::Core>,
    name: String,
    /// The notes go along.
    notes: bool,
    /// The signed-in account, which allowed it and owns the add-on.
    owner: String,
}

/// The organizations whose entries the add-on may receive now, by workspace id. The signed-in account must own the
/// add-on, have given the consent and be the one the workspace is used as; the consent, the address the plugin was
/// loaded with and the one saved now must agree; the add-on's own settings are never enough.
async fn org_views(
    core: &Arc<zeima_core::Core>,
    manifest: &AddonManifest,
    loaded: &AddonRecord,
) -> BTreeMap<String, OrgView> {
    let none = BTreeMap::new();
    let Some(org) = &manifest.org_entries else {
        return none;
    };
    let Ok(current) = core.get_addon(&manifest.id).await else {
        return none;
    };
    let Ok(Some(identity)) = core.addon_identity().await else {
        return none;
    };
    if current.owner.as_ref() != Some(&identity) {
        return none;
    }
    let granted = |p| current.granted.contains(&p) && loaded.granted.contains(&p);
    let origin = |record| crate::addon_secrets::origin_of(manifest, record, &org.bound_to).ok();
    let Some(origin) = origin(&current).filter(|o| origin(loaded).as_ref() == Some(o)) else {
        return none;
    };
    if !granted(Permission::EntriesRead) {
        return none;
    }
    let (Ok(consents), Ok(workspaces)) = (
        core.addon_org_consents(&manifest.id, &identity).await,
        core.workspaces().await,
    ) else {
        return none;
    };
    let on = |record: &AddonRecord| {
        org.note_setting.as_ref().is_some_and(|key| {
            config(manifest, &record.settings).get(key).map(String::as_str) == Some("true")
        })
    };
    let setting = on(&current) && on(loaded);
    crate::workspaces::identity_cores(core, &identity)
        .await
        .into_iter()
        .filter_map(|c| {
            let consent = consents.get(&c.ctx().workspace_id)?;
            // The setting alone never sends notes: the consent must cover them too.
            (consent.origin == origin).then_some((c, setting && consent.notes))
        })
        .map(|(c, notes)| {
            let id = c.ctx().workspace_id.clone();
            let name = workspaces
                .iter()
                .find(|w| w.id == id)
                .map(|w| display_safe(&w.name))
                .unwrap_or_default();
            let owner = identity.clone();
            (
                id,
                OrgView {
                    core: c,
                    name,
                    notes,
                    owner,
                },
            )
        })
        .collect()
}

/// An organization's entry with no more than the person agreed to: its times and the add-on's own fields (and the
/// note if they turned that on).
fn org_entry(entry: sdk::Entry, view: &OrgView) -> sdk::Entry {
    let linked = !entry.fields.is_empty();
    sdk::Entry {
        id: entry.id,
        workspace_id: entry.workspace_id,
        workspace_kind: "organization".into(),
        workspace_name: Some(view.name.clone()),
        start_at: entry.start_at,
        end_at: entry.end_at,
        local_start: entry.local_start,
        local_end: entry.local_end,
        tz: entry.tz,
        created_at: entry.created_at,
        locked: entry.locked,
        note: if linked && view.notes {
            entry.note
        } else {
            String::new()
        },
        fields: entry.fields,
        ..Default::default()
    }
}

/// Entries for an addon, with local start and end in `tz`.
pub fn sdk_entries(
    entries: Vec<zeima_core::model::TimeEntry>,
    tz: chrono_tz::Tz,
    addon_id: &str,
) -> Vec<sdk::Entry> {
    let local = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|d| d.with_timezone(&tz).format("%Y-%m-%dT%H:%M").to_string())
    };
    entries
        .into_iter()
        .filter_map(|e| {
            let (start, end) = (local(e.start_at), e.end_at.and_then(local));
            let mut out = sdk_entry(e, addon_id).ok()?;
            out.local_start = start;
            out.local_end = end;
            Some(out)
        })
        .collect()
}

/// What an add-on says about its entry fields (by field key) under their full names. Keys the manifest does not
/// declare are returned as the error.
fn namespaced(
    manifest: &AddonManifest,
    fields: BTreeMap<String, sdk::FieldValue>,
) -> Result<EntryFields, String> {
    fields
        .into_iter()
        .map(|(key, v)| {
            if !manifest.entry_fields.iter().any(|f| f.key == key) {
                return Err(key);
            }
            let value = entry_fields::EntryFieldValue {
                value: v.value,
                label: v.label,
                reference: v.reference,
            };
            Ok((format!("{}/{key}", manifest.id), value))
        })
        .collect()
}

/// A domain event as one add-on gets it, or `None` if it is not for that add-on: an entry in it carries only the
/// add-on's own fields (`fields`), an organization's entry only what the person agreed to.
async fn event_for(personal: &Arc<zeima_core::Core>, addon: &Loaded, event: &DomainEvent) -> Option<String> {
    let workspace = match event {
        DomainEvent::EntryStarted { entry }
        | DomainEvent::EntryStopped { entry }
        | DomainEvent::EntryCreated { entry }
        | DomainEvent::EntryUpdated { entry, .. } => Some(&entry.workspace_id),
        DomainEvent::EntryDeleted { workspace_id, .. } => Some(workspace_id),
        DomainEvent::DayClosed { .. } => None,
    };
    let mut view = None;
    if let Some(workspace) = workspace.filter(|w| **w != personal.ctx().workspace_id) {
        let found = org_views(personal, &addon.manifest, &addon.record)
            .await
            .remove(workspace)?;
        // A deletion: only of the person's own entry (its tombstone says so) that has to do with the add-on.
        if let DomainEvent::EntryDeleted { entry_id, .. } = event {
            let own = found
                .core
                .deleted_entries(std::slice::from_ref(entry_id))
                .await
                .ok()?
                .pop()?;
            if !linked_to(personal, &addon.manifest.id, &found, &own).await.ok()? {
                return None;
            }
        }
        view = Some(found);
    }
    let mut value = serde_json::to_value(event).ok()?;
    let entry = match event {
        DomainEvent::EntryStarted { entry }
        | DomainEvent::EntryStopped { entry }
        | DomainEvent::EntryCreated { entry }
        | DomainEvent::EntryUpdated { entry, .. } => Some(entry),
        _ => None,
    };
    if let Some(entry) = entry {
        // Only the person's own entries of an organization.
        if view
            .as_ref()
            .is_some_and(|v| v.core.ctx().user_id != entry.user_id)
        {
            return None;
        }
        let mut seen = sdk_entry(entry.clone(), &addon.manifest.id).ok()?;
        if let Some(view) = &view {
            let (id, workspace) = (&addon.manifest.id, &entry.workspace_id);
            if seen.fields.is_empty() {
                // Only to say that a link the add-on knew of is gone.
                let known = personal.addon_org_linked(id, &view.owner, workspace, &entry.id);
                if known.await.ok()? != Some(false) {
                    return None;
                }
            } else {
                personal
                    .set_addon_org_linked(id, &view.owner, workspace, &entry.id, true)
                    .await
                    .ok()?;
            }
            seen = org_entry(seen, view);
        }
        let seen = match view {
            // The whole entry as before, with the add-on's fields in place of everybody's.
            None => {
                let mut all = serde_json::to_value(entry).ok()?;
                let object = all.as_object_mut()?;
                object.remove("addonFields");
                object.insert("fields".into(), serde_json::to_value(seen.fields).ok()?);
                object.insert("workspaceKind".into(), "personal".into());
                all
            }
            Some(_) => serde_json::to_value(seen).ok()?,
        };
        value.as_object_mut()?.insert("entry".into(), seen);
    }
    serde_json::to_string(&value).ok()
}

/// Search results as the app shows them: plain text within the limits, at most [`MAX_FIELD_OPTIONS`].
fn clean_options(options: Vec<sdk::FieldOption>) -> Vec<sdk::FieldOption> {
    let clean = |text: &str| -> String {
        display_safe(text)
            .trim()
            .chars()
            .take(entry_fields::MAX_LABEL_CHARS)
            .collect()
    };
    options
        .into_iter()
        .filter_map(|o| {
            let value = display_safe(&o.value).trim().to_string();
            if value.is_empty() || value.chars().count() > entry_fields::MAX_VALUE_CHARS {
                return None;
            }
            let label = clean(&o.label);
            Some(sdk::FieldOption {
                label: if label.is_empty() { value.clone() } else { label },
                detail: o.detail.map(|d| clean(&d)).filter(|d| !d.is_empty()),
                value,
            })
        })
        .take(MAX_FIELD_OPTIONS)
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
    // A call that was already running when the account changed gets and changes nothing more.
    ctx.require_active()?;
    if let Some(p) = permission {
        ctx.require(p)?;
    }
    let output = f(&ctx, input)?;
    ctx.require_active()?;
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
            block_on(entries_for(
                ctx,
                Range {
                    from: range.from,
                    to: range.to,
                },
            ))
        },
    )
}

/// The personal entries, and those of consented organizations that carry one of the add-on's fields.
async fn entries_for(ctx: &HostCtx, range: Range) -> Result<Vec<sdk::Entry>, extism::Error> {
    let mut out = ctx
        .services
        .core
        .list_entries(range)
        .await?
        .into_iter()
        .map(|e| sdk_entry(e, &ctx.addon_id))
        .collect::<Result<Vec<_>, _>>()?;
    for view in org_views(&ctx.services.core, &ctx.manifest, &ctx.loaded_record)
        .await
        .values()
    {
        for entry in view.core.list_entries(range).await? {
            let entry = sdk_entry(entry, &ctx.addon_id)?;
            if !entry.fields.is_empty() {
                ctx.services
                    .core
                    .set_addon_org_linked(&ctx.addon_id, &view.owner, &entry.workspace_id, &entry.id, true)
                    .await?;
                out.push(org_entry(entry, view));
            }
        }
    }
    out.sort_by(|a, b| (a.start_at, &a.id).cmp(&(b.start_at, &b.id)));
    Ok(out)
}

/// Most ids one `deleted_entries` call may ask about.
const MAX_DELETED_IDS: usize = 10_000;

fn zeima_deleted_entries(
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
        Some(Permission::EntriesRead),
        |ctx, ids: Vec<String>| {
            if ids.len() > MAX_DELETED_IDS {
                return Err(extism::Error::msg(format!("at most {MAX_DELETED_IDS} ids")));
            }
            block_on(deleted_for(ctx, &ids))
        },
    )
}

/// Which of `ids` are known to be deleted: tombstones of the person's own entries, in the personal workspace and in
/// consented organizations (there only of entries the add-on was given with one of its fields). Nothing else counts
/// as deleted.
async fn deleted_for(ctx: &HostCtx, ids: &[String]) -> Result<Vec<sdk::DeletedEntry>, extism::Error> {
    let found = |d: zeima_core::DeletedEntry| sdk::DeletedEntry {
        id: d.id,
        deleted_at: d.deleted_at,
    };
    let core = &ctx.services.core;
    let mut out: Vec<_> = core.deleted_entries(ids).await?.into_iter().map(found).collect();
    for view in org_views(core, &ctx.manifest, &ctx.loaded_record).await.values() {
        for d in view.core.deleted_entries(ids).await? {
            if linked_to(core, &ctx.addon_id, view, &d).await? {
                out.push(found(d));
            }
        }
    }
    Ok(out)
}

fn zeima_get_entries(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(
        p,
        i,
        o,
        u,
        Some(Permission::EntriesRead),
        |ctx, ids: Vec<String>| {
            if ids.len() > MAX_DELETED_IDS {
                return Err(extism::Error::msg(format!("at most {MAX_DELETED_IDS} ids")));
            }
            block_on(by_id(&ctx.services.core, &ctx.manifest, &ctx.loaded_record, &ids))
        },
    )
}

/// The entries among `ids` that exist and the add-on may read now.
async fn by_id(
    core: &Arc<zeima_core::Core>,
    manifest: &AddonManifest,
    loaded: &AddonRecord,
    ids: &[String],
) -> Result<Vec<sdk::Entry>, extism::Error> {
    let addon_id = &manifest.id;
    let views = org_views(core, manifest, loaded).await;
    let tz = core.tz()?;
    let mut out = Vec::new();
    for id in ids {
        match core.get_entry(id).await {
            Ok(entry) => out.extend(sdk_entries(vec![entry], tz, addon_id)),
            Err(zeima_core::Error::NotFound { .. }) => {
                for (workspace, view) in &views {
                    let entry = match view.core.get_entry(id).await {
                        Ok(entry) => sdk_entry(entry, addon_id)?,
                        Err(zeima_core::Error::NotFound { .. }) => continue,
                        Err(e) => return Err(e.into()),
                    };
                    let owner = &view.owner;
                    let known = core.addon_org_linked(addon_id, owner, workspace, id).await?;
                    if !entry.fields.is_empty() {
                        core.set_addon_org_linked(addon_id, owner, workspace, id, true)
                            .await?;
                    } else if known.is_none() {
                        continue;
                    }
                    out.push(org_entry(entry, view));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(out)
}

/// Whether the add-on has to do with a deleted entry of an organization.
async fn linked_to(
    personal: &zeima_core::Core,
    addon_id: &str,
    view: &OrgView,
    entry: &zeima_core::DeletedEntry,
) -> zeima_core::Result<bool> {
    Ok(!entry_fields::of_addon(&entry.addon_fields, addon_id).is_empty()
        || personal
            .addon_org_linked(addon_id, &view.owner, &view.core.ctx().workspace_id, &entry.id)
            .await?
            .is_some())
}

fn zeima_set_entry_field(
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
        Some(Permission::EntryFieldsWrite),
        |ctx, w: sdk::EntryFieldWrite| {
            if !ctx.manifest.entry_fields.iter().any(|f| f.key == w.field) {
                return Err(extism::Error::msg(format!(
                    "'{}' is not one of the entry_fields",
                    w.field
                )));
            }
            block_on(async {
                let mut target = None;
                if ctx.services.core.get_entry(&w.entry_id).await.is_ok() {
                    target = Some(ctx.services.core.clone());
                } else {
                    for view in org_views(&ctx.services.core, &ctx.manifest, &ctx.loaded_record)
                        .await
                        .into_values()
                    {
                        // In an organization only an entry that already carries one of the add-on's fields.
                        if view
                            .core
                            .get_entry(&w.entry_id)
                            .await
                            .is_ok_and(|e| !entry_fields::of_addon(&e.addon_fields, &ctx.addon_id).is_empty())
                        {
                            target = Some(view.core);
                            break;
                        }
                    }
                }
                let core = target.ok_or_else(|| extism::Error::msg("no such entry"))?;
                let value = w.value.map(|v| entry_fields::EntryFieldValue {
                    value: v.value,
                    label: v.label,
                    reference: v.reference,
                });
                core.set_addon_field(&w.entry_id, &ctx.addon_id, &w.field, value)
                    .await?;
                Ok::<_, extism::Error>(())
            })?;
            (ctx.services.entries_changed)();
            Ok(())
        },
    )
}

fn zeima_now(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, (): ()| Ok(ctx.services.core.now_ms()))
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

/// The organizations' workspaces whose meetings, absences and people an add-on may read now. They must be the
/// signed-in account's, and an add-on that can reach the network must belong to that account: one of nobody holds
/// whatever connection was made on this device, and organization data only goes to an account's own.
async fn org_data_cores(
    personal: &Arc<zeima_core::Core>,
    addon_id: &str,
    granted: &[Permission],
) -> Vec<Arc<zeima_core::Core>> {
    let (Ok(Some(identity)), Ok(record)) = (
        personal.addon_identity().await,
        personal.get_addon(addon_id).await,
    ) else {
        return Vec::new();
    };
    let allowed = match &record.owner {
        Some(owner) => *owner == identity,
        None => ![granted, &record.granted]
            .iter()
            .any(|g| g.contains(&Permission::Network)),
    };
    if !allowed {
        return Vec::new();
    }
    crate::workspaces::identity_cores(personal, &identity).await
}

/// Every workspace the add-on can read: personal, then the organizations' it may.
fn cores(ctx: &HostCtx) -> Vec<Arc<zeima_core::Core>> {
    let personal = &ctx.services.core;
    let mut out = vec![personal.clone()];
    out.extend(block_on(org_data_cores(personal, &ctx.addon_id, &ctx.granted)));
    out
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
            let fields = namespaced(&ctx.manifest, n.fields)
                .map_err(|key| extism::Error::msg(format!("'{key}' is not one of the entry_fields")))?;
            let input = EntryInput {
                task_id: None,
                activity_id: n.activity_id,
                project_id: n.project_id,
                start_at: n.start_at,
                end_at: Some(n.end_at),
                tz: None,
                note: n.note,
                billable: n.billable,
                tag_ids: n.tag_ids,
                cost_center_id: n.cost_center_id,
                addon_fields: (!fields.is_empty()).then_some(fields),
            };
            // Recorded as the addon's, so its own events are not sent back to it.
            let entry = block_on(ctx.core().create_entry_from(
                input,
                EntrySource::Addon,
                Some(ctx.addon_id.clone()),
            ))?;
            (ctx.services.entries_changed)();
            sdk_entry(entry, &ctx.addon_id)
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

fn zeima_setting_secret(p: &mut CurrentPlugin, i: &[Val], o: &mut [Val], u: UserData<HostCtx>) -> HostResult {
    host(p, i, o, u, None, |ctx, key: String| {
        let Some(host_key) = crate::addon_secrets::bound_to(&ctx.manifest, &key) else {
            return Err(extism::Error::msg(format!("no secret setting '{key}'")));
        };
        // The address this plugin was loaded with and the one saved now must both be the secret's: a call
        // that started before a change of address must not get a secret entered for the new one.
        let loaded = crate::addon_secrets::origin_of(&ctx.manifest, &ctx.loaded_record, host_key).ok();
        let record = block_on(ctx.core().get_addon(&ctx.addon_id))?;
        let current = crate::addon_secrets::origin_of(&ctx.manifest, &record, host_key).ok();
        let Some(origin) = current.filter(|c| Some(c) == loaded.as_ref()) else {
            return Ok(None);
        };
        let recorded = block_on(ctx.core().addon_setting_secrets(&ctx.addon_id))?;
        crate::addon_secrets::read(
            &ctx.services.secrets,
            &ctx.addon_id,
            &key,
            recorded.get(&key).and_then(Option::as_deref),
            &origin,
        )
        .map_err(extism::Error::msg)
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

/// Settings as Extism config: saved values over manifest defaults. Secrets are never among them.
pub(crate) fn config(manifest: &AddonManifest, saved: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    manifest
        .settings
        .iter()
        .filter(|field| field.kind != SettingType::Secret)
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
pub(crate) fn private_hosts(manifest: &AddonManifest, saved: &BTreeMap<String, String>) -> Vec<String> {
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
        .with_config_key("zeima.private_hosts", typed.join(","))
        // Changes whenever the add-on's settings, secrets or consents do.
        .with_config_key("zeima.revision", record.updated_at.to_string());
    for (what, at) in &record.switched_on {
        let key = match what.strip_prefix("setting:") {
            Some(setting) => format!("zeima.on_since.{setting}"),
            None => "zeima.enabled_at".into(),
        };
        wasm_manifest = wasm_manifest.with_config_key(key, at.to_string());
    }
    if record.granted.contains(&Permission::Network) {
        let hosts = manifest.runtime_hosts(&config(manifest, &record.settings));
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
        manifest: manifest.clone(),
        loaded_record: record.clone(),
    });
    let gate = (services.core.clone(), manifest.id.clone());
    let mut plugin = PluginBuilder::new(wasm_manifest)
        .with_wasi(false)
        // `Retry-After` and the like.
        .with_http_response_headers(true)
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
            sdk::host_fns::SETTING_SECRET,
            [PTR],
            [PTR],
            data.clone(),
            zeima_setting_secret,
        )
        .with_function(
            sdk::host_fns::SET_ENTRY_FIELD,
            [PTR],
            [PTR],
            data.clone(),
            zeima_set_entry_field,
        )
        .with_function(sdk::host_fns::NOW, [PTR], [PTR], data.clone(), zeima_now)
        .with_function(
            sdk::host_fns::LIST_WORKSPACES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_list_workspaces,
        )
        .with_function(
            sdk::host_fns::DELETED_ENTRIES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_deleted_entries,
        )
        .with_function(
            sdk::host_fns::GET_ENTRIES,
            [PTR],
            [PTR],
            data.clone(),
            zeima_get_entries,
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
        .map_err(|e| format!("could not load {}: {e}", manifest.wasm))?;
    // HTTP is Extism's own host function: it asks before every request.
    plugin.zeima_set_http_gate(Arc::new(move || block_on(active(&gate.0, &gate.1))));
    Ok(plugin)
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
        let core = app.state::<AppState>().core.clone();
        if !active(&core, &record.id).await {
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
                core: core.clone(),
                record: record.clone(),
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
        let id = &addon.manifest.id;
        if !active(&addon.core, id).await {
            return None;
        }
        let plugin = addon.plugin.clone();
        let gate = (addon.core.clone(), id.clone());
        let task = tauri::async_runtime::spawn_blocking(move || {
            let mut plugin = plugin.lock().unwrap_or_else(|e| e.into_inner());
            // Asked again: the call may have waited for another one.
            if !block_on(active(&gate.0, &gate.1)) {
                return Err(OTHER_ACCOUNT.to_string());
            }
            if !plugin.function_exists(function) {
                return Err(format!("the addon does not export `{function}`"));
            }
            plugin
                .call::<&str, String>(function, &input)
                .map_err(|e| format!("{function}: {}", e.root_cause()))
        });
        let result = tokio::time::timeout(timeout, task).await;
        // The account changed meanwhile: neither the answer nor an error of a paused add-on is shown.
        if !active(&addon.core, id).await {
            return None;
        }
        match result {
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

    /// The enabled add-ons a domain event may concern: those that declared its hook.
    fn interested(&self, event: &DomainEvent) -> Vec<String> {
        let hook = event.hook();
        // An addon does not get events about entries it created itself,
        // which would invite endless loops, nor about its own change of a field.
        let (created_by, changed_by) = match event {
            DomainEvent::EntryCreated { entry } => (entry.source_ref.as_deref(), None),
            DomainEvent::EntryUpdated { entry, by_addon } => {
                (entry.source_ref.as_deref(), by_addon.as_deref())
            }
            _ => (None, None),
        };
        self.loaded()
            .into_iter()
            .filter(|a| a.manifest.hooks.iter().any(|h| h.as_str() == hook))
            .map(|a| a.manifest.id.clone())
            .filter(|id| {
                let id = Some(id.as_str());
                created_by != id && changed_by != id
            })
            .collect()
    }

    /// Hands a domain event to one add-on. An entry of an organization reaches it only as far as the person allowed
    /// (`personal` is the personal core), and no event that waited while the account changed (`queued.identity`).
    /// Returns whether the add-on wants a tick soon.
    async fn deliver(&self, personal: &Arc<zeima_core::Core>, id: &str, queued: &Queued) -> bool {
        let Some(addon) = self.loaded().into_iter().find(|a| a.manifest.id == id) else {
            return false;
        };
        if personal.addon_identity().await.ok() != Some(queued.identity.clone()) {
            self.events_lost(id);
            return false;
        }
        let event = &queued.event;
        let Some(input) = event_for(personal, &addon, event).await else {
            return false;
        };
        let heard = self.call(&addon, "on_event", input, CALL_TIMEOUT).await.is_some();
        if !heard {
            self.events_lost(id);
        }
        if heard {
            // It heard that the link is gone: nothing more about this entry.
            if let DomainEvent::EntryUpdated { entry, .. } | DomainEvent::EntryStopped { entry } = event {
                if let Some(owner) = queued.identity.as_ref().filter(|_| {
                    entry.workspace_id != personal.ctx().workspace_id
                        && entry_fields::of_addon(&entry.addon_fields, id).is_empty()
                }) {
                    if let Err(e) = personal
                        .set_addon_org_linked(id, owner, &entry.workspace_id, &entry.id, false)
                        .await
                    {
                        eprintln!("addon {id}: {e}");
                    }
                }
            }
        }
        addon.manifest.tick_after_events && event.hook().starts_with("entry.")
    }

    /// Hands an event to every add-on it concerns, one after the other (the app queues them, see [`start`]).
    #[cfg(test)]
    pub async fn dispatch(&self, personal: &Arc<zeima_core::Core>, event: &DomainEvent) {
        let queued = Queued::now(personal, event.clone()).await;
        for id in self.interested(event) {
            self.deliver(personal, &id, &queued).await;
        }
    }

    /// The next tick of the add-on tells it that events were lost.
    fn events_lost(&self, id: &str) {
        self.lost_events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string());
    }

    /// The add-ons that tick after events: they look for what they missed when events were lost.
    fn reconciling(&self) -> Vec<String> {
        self.loaded()
            .into_iter()
            .filter(|a| a.manifest.tick_after_events)
            .map(|a| a.manifest.id.clone())
            .collect()
    }

    /// How long to wait before the tick an add-on wants after an event; `None` while one is already waiting.
    fn soon_after(&self, id: &str, now: i64) -> Option<Duration> {
        let mut waiting = self.waiting_ticks.lock().unwrap_or_else(|e| e.into_inner());
        if !waiting.insert(id.to_string()) {
            return None;
        }
        let last = self.last_tick.lock().unwrap_or_else(|e| e.into_inner());
        let rest = last
            .get(id)
            .map_or(0, |at| at.saturating_add(EVENT_TICK_PAUSE_MS).saturating_sub(now));
        let wait = rest.clamp(EVENT_TICK_DELAY_MS, EVENT_TICK_PAUSE_MS);
        Some(Duration::from_millis(wait.unsigned_abs()))
    }

    /// Sends an event the app raises itself (not a core domain event) to every
    /// enabled addon that declared the hook: `meeting.changed`, `absence.changed`.
    /// `fields` are added next to `type`.
    /// It happened in `workspace`: an organization's only reaches add-ons that may read its data.
    pub async fn dispatch_app_event(
        &self,
        personal: &Arc<zeima_core::Core>,
        workspace: &str,
        hook: &str,
        fields: serde_json::Value,
    ) {
        let identity = personal.addon_identity().await.ok();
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
            if workspace != personal.ctx().workspace_id
                && !org_data_cores(personal, &addon.manifest.id, &addon.record.granted)
                    .await
                    .iter()
                    .any(|c| c.ctx().workspace_id == workspace)
            {
                continue;
            }
            // Not across a change of account while an earlier add-on was busy.
            if personal.addon_identity().await.ok() != identity {
                break;
            }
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
                let id = &addon.manifest.id;
                let events_lost = self
                    .lost_events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(id);
                let tick = sdk::Tick {
                    events_lost,
                    now,
                    timezone: tz.name().to_string(),
                    local_date: local
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_default(),
                    local_time: local.map(|d| d.format("%H:%M").to_string()).unwrap_or_default(),
                };
                let input = serde_json::to_string(&tick).unwrap_or_default();
                let heard = self.call(&addon, "on_schedule_tick", input, CALL_TIMEOUT).await;
                if heard.is_none() && events_lost {
                    self.events_lost(id);
                }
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

    /// The entry fields of the enabled add-ons: (addon id, addon name, field), by add-on name.
    pub fn entry_fields(&self) -> Vec<(String, String, zeima_core::addon::EntryFieldDef)> {
        let mut addons: Vec<_> = self
            .loaded()
            .into_iter()
            .filter(|a| a.manifest.hooks.contains(&Hook::EntryFieldSearch))
            .collect();
        addons.sort_by(|a, b| (&a.manifest.name, &a.manifest.id).cmp(&(&b.manifest.name, &b.manifest.id)));
        addons
            .iter()
            .flat_map(|a| {
                a.manifest
                    .entry_fields
                    .iter()
                    .map(|f| (a.manifest.id.clone(), a.manifest.name.clone(), f.clone()))
            })
            .collect()
    }

    /// Searches one add-on's entry field. The error is the add-on's message (not set up is no error: it
    /// returns nothing).
    pub async fn field_search(
        &self,
        addon_id: &str,
        field: &str,
        query: &str,
        project_id: Option<String>,
    ) -> Result<Vec<sdk::FieldOption>, String> {
        let addon = self
            .loaded()
            .into_iter()
            .find(|a| {
                a.manifest.id == addon_id
                    && a.manifest.hooks.contains(&Hook::EntryFieldSearch)
                    && a.manifest.entry_fields.iter().any(|f| f.key == field)
            })
            .ok_or_else(|| format!("addon {addon_id} is not enabled"))?;
        let request = sdk::FieldSearchRequest {
            field: field.into(),
            query: query.chars().take(MAX_QUERY_CHARS).collect(),
            project_id,
        };
        let input = serde_json::to_string(&request).map_err(|e| e.to_string())?;
        let Some(json) = self
            .call(&addon, "entry_field_search", input, SUGGEST_TIMEOUT)
            .await
        else {
            let error = self.error(addon_id).unwrap_or_else(|| "search failed".into());
            let error = error.strip_prefix("entry_field_search: ").unwrap_or(&error);
            return Err(display_safe(error).chars().take(300).collect());
        };
        match serde_json::from_str::<Vec<sdk::FieldOption>>(&json) {
            Ok(list) => Ok(clean_options(list)),
            Err(e) => {
                let message = format!("entry_field_search: {e}");
                self.set_error(addon_id, Some(message.clone()));
                Err(message)
            }
        }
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
                    Ok(list) => out.extend(list.into_iter().take(20).map(|mut s| {
                        s.fields
                            .retain(|key, _| addon.manifest.entry_fields.iter().any(|f| &f.key == key));
                        (addon.manifest.id.clone(), s)
                    })),
                    Err(e) => self.set_error(&addon.manifest.id, Some(format!("quickswitch_suggest: {e}"))),
                }
            }
        }
        out
    }
}

/// A domain event waiting for an add-on, with who was signed in when it happened.
struct Queued {
    event: DomainEvent,
    identity: Option<String>,
}

impl Queued {
    async fn now(personal: &zeima_core::Core, event: DomainEvent) -> Self {
        // Unknown counts as nobody.
        let identity = personal.addon_identity().await.ok().flatten();
        Self { event, identity }
    }
}

/// Events waiting for one add-on at most.
const EVENT_QUEUE: usize = 1_024;

type Handled = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;
type Handler = Box<dyn Fn(Arc<Queued>) -> Handled + Send>;

/// A queue and a worker per add-on: a slow one delays only itself, and the shared event channel is drained at once.
#[derive(Default)]
struct EventQueues(HashMap<String, tokio::sync::mpsc::Sender<Arc<Queued>>>);

impl EventQueues {
    /// Queues an event for add-on `id`; `handler` makes its worker's function the first time. `false`: the queue
    /// is full and the event is lost for this add-on.
    fn push(&mut self, id: &str, event: Arc<Queued>, handler: impl FnOnce() -> Handler) -> bool {
        let queue = self.0.entry(id.to_string()).or_insert_with(|| {
            let (queue, mut waiting) = tokio::sync::mpsc::channel(EVENT_QUEUE);
            let handle = handler();
            tauri::async_runtime::spawn(async move {
                while let Some(event) = waiting.recv().await {
                    handle(event).await;
                }
            });
            queue
        });
        queue.try_send(event).is_ok()
    }
}

/// Runs the tick an add-on wants after an event, shortly and not too often.
fn tick_after_event(app: &AppHandle, id: &str) {
    let now = app.state::<AppState>().core.now_ms();
    let Some(wait) = app.state::<Addons>().soon_after(id, now) else {
        return;
    };
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(wait).await;
        let (state, addons) = (app.state::<AppState>(), app.state::<Addons>());
        addons
            .waiting_ticks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        addons.tick_soon(&id);
        let tz = state.core.tz().unwrap_or(chrono_tz::UTC);
        if addons.tick(state.core.now_ms(), tz).await {
            crate::background::timeline_changed(&app);
        }
    });
}

/// Loads and unloads add-ons after the signed-in account changed (nothing happens if it did not).
pub fn apply_identity(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let addons = app.state::<Addons>();
        let mut applied = addons.applied_identity.lock().await;
        let Ok(identity) = state.core.addon_identity().await else {
            return;
        };
        if applied.as_ref() == Some(&identity) {
            return;
        }
        *applied = Some(identity);
        let Ok(records) = state.core.list_addons().await else {
            return;
        };
        for record in records {
            let was_loaded = addons.is_loaded(&record.id);
            if !active(&state.core, &record.id).await {
                addons.cancel_sign_in(&record.id);
            }
            addons.reload(&app, &record).await;
            // Back after a pause: it looks for what it missed.
            if !was_loaded && addons.is_loaded(&record.id) {
                addons.events_lost(&record.id);
                addons.tick_soon(&record.id);
            }
        }
        crate::background::timeline_changed(&app);
    });
}

/// Loads enabled addons and forwards domain events to them.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let addons = app.state::<Addons>();
        *addons.applied_identity.lock().await = state.core.addon_identity().await.ok();
        match state.core.list_addons().await {
            Ok(records) => {
                for record in records {
                    addons.reload(&app, &record).await;
                }
            }
            Err(err) => eprintln!("could not list addons: {err}"),
        }
        let mut events = state.core.subscribe();
        let mut queues = EventQueues::default();
        loop {
            match events.recv().await {
                Ok(event) => {
                    let event = Arc::new(Queued::now(&state.core, event).await);
                    for id in addons.interested(&event.event) {
                        let handler = || -> Handler {
                            let (app, id) = (app.clone(), id.clone());
                            Box::new(move |event| {
                                let (app, id) = (app.clone(), id.clone());
                                Box::pin(async move {
                                    let core = app.state::<AppState>().core.clone();
                                    if app.state::<Addons>().deliver(&core, &id, &event).await {
                                        tick_after_event(&app, &id);
                                    }
                                })
                            })
                        };
                        if !queues.push(&id, event.clone(), handler) {
                            eprintln!("addon {id} is too far behind: an event was dropped");
                            addons.events_lost(&id);
                            tick_after_event(&app, &id);
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    eprintln!("addons missed {n} events");
                    // Which events, and for whom, is unknown.
                    for addon in addons.loaded() {
                        addons.events_lost(&addon.manifest.id);
                    }
                    for id in addons.reconciling() {
                        tick_after_event(&app, &id);
                    }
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

    const ALICE: &str = "https://id.example.com|alice";
    const BOB: &str = "https://id.example.com|bob";

    /// Signs in (`None`: out), as recording a token does.
    async fn sign_in(f: &Fixture, identity: Option<&str>) {
        f.core
            .set_addon_identity(identity.map(|i| (i, "someone@example.com")))
            .await
            .unwrap();
    }

    /// What syncing as `identity` leaves behind for the organization's workspace.
    async fn adopt(f: &Fixture, identity: &str) {
        let user = identity.split_once('|').unwrap().1;
        f.core
            .adopt_org_workspace(ORG_WS, "org-1", "Acme", user, user)
            .await
            .unwrap();
        f.core
            .set_meta(crate::workspaces::ACCOUNT_USER_KEY, user)
            .await
            .unwrap();
        f.core.set_org_identity(ORG_WS, Some(identity)).await.unwrap();
    }

    /// The signed-in `ALICE` allows (or with `None` disallows) the organization, which makes the add-on hers.
    async fn allow(f: &Fixture, id: &str, consent: Option<&zeima_core::AddonOrgConsent>) {
        assert!(f.core.claim_addon(id, Some(ALICE)).await.unwrap());
        f.core
            .set_addon_org_consent(id, ALICE, ORG_WS, consent)
            .await
            .unwrap();
    }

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
                core: core.clone(),
                record: record.clone(),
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

    /// Saves a secret for the add-on's current address, as `addon_secret_set` does after asking.
    async fn save_secret(f: &Fixture, id: &str, value: &str) -> String {
        let manifest = f.addons.manifest(id).unwrap();
        let record = f.core.get_addon(id).await.unwrap();
        let origin = crate::addon_secrets::origin_of(&manifest, &record, "base_url").unwrap();
        let secrets: Secrets = f.secrets.clone();
        crate::addon_secrets::store(&f.core, &secrets, id, "token", &origin, value)
            .await
            .unwrap();
        origin
    }

    async fn searched(f: &Fixture, query: &str) -> Vec<String> {
        f.addons
            .field_search("dev.zeima.host-test", "ticket", query, None)
            .await
            .unwrap()
            .into_iter()
            .map(|o| o.value)
            .collect()
    }

    const HOST_TEST_GRANTS: [Permission; 3] = [
        Permission::Network,
        Permission::EntriesRead,
        Permission::EntriesWrite,
    ];

    async fn set_address(f: &Fixture, address: &str) {
        let values = [("base_url".to_string(), address.to_string())].into();
        f.core
            .set_addon_settings("dev.zeima.host-test", &values)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_setting_secret_is_given_only_for_the_address_it_was_saved_for() {
        let id = "dev.zeima.host-test";
        let address = [("base_url", "https://tracker.example.com/one")];
        let Some(f) = load_with(HOST_TEST, &HOST_TEST_GRANTS, &address).await else {
            return;
        };
        assert_eq!(searched(&f, "secret").await, ["none"]);
        let origin = save_secret(&f, id, "s3cret").await;
        assert_eq!(origin, "https://tracker.example.com:443");
        assert_eq!(searched(&f, "secret").await, ["s3cret"]);
        // Only the name and the address are in the database.
        let record = f.core.get_addon(id).await.unwrap();
        assert!(!serde_json::to_string(&record).unwrap().contains("s3cret"));
        assert_eq!(f.core.addon_secret_names(id).await.unwrap(), ["setting:token"]);
        assert_eq!(
            f.core.addon_setting_secrets(id).await.unwrap()["token"],
            Some(origin)
        );
        let manifest = f.addons.manifest(id).unwrap();
        assert!(!config(&manifest, &record.settings).contains_key("token"));
        // A plain value under the secret's key never reaches the config either.
        let stray = [("token".to_string(), "plain".to_string())].into();
        assert!(!config(&manifest, &stray).contains_key("token"));

        // The same server, another path: still the same address.
        set_address(&f, "https://tracker.example.com/two").await;
        assert_eq!(searched(&f, "secret").await, ["s3cret"]);
        for other in [
            "https://evil.example.com/one",
            "http://tracker.example.com/one",
            "https://tracker.example.com:8443/one",
            "",
        ] {
            set_address(&f, other).await;
            assert_eq!(searched(&f, "secret").await, ["none"], "{other}");
        }
        // Saved for the new address while this plugin still runs with the old one: not given.
        set_address(&f, "https://evil.example.com").await;
        save_secret(&f, id, "other").await;
        assert_eq!(searched(&f, "secret").await, ["none"]);

        set_address(&f, "https://tracker.example.com/one").await;
        save_secret(&f, id, "s3cret").await;
        let secrets: Secrets = f.secrets.clone();
        crate::addon_secrets::clear(&f.core, &secrets, id, "token")
            .await
            .unwrap();
        assert_eq!(searched(&f, "secret").await, ["none"]);
        assert!(f.secrets.0.lock().unwrap().is_empty());
        assert!(f.core.addon_secret_names(id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn plain_http_takes_a_secret_only_on_the_persons_own_network() {
        let id = "dev.zeima.host-test";
        let Some(f) = load(HOST_TEST, &HOST_TEST_GRANTS).await else {
            return;
        };
        let manifest = f.addons.manifest(id).unwrap();
        for (address, ok) in [
            ("http://tracker.example.com", false),
            ("http://8.8.8.8", false),
            ("http://192.168.1.5:8080/jira", true),
            ("http://jira.corp.local", true),
            ("https://tracker.example.com", true),
        ] {
            set_address(&f, address).await;
            let record = f.core.get_addon(id).await.unwrap();
            let origin = crate::addon_secrets::origin_of(&manifest, &record, "base_url");
            assert_eq!(origin.is_ok(), ok, "{address}");
        }
    }

    #[tokio::test]
    async fn field_searches_are_capped_cleaned_and_time_limited() {
        let Some(f) = load(HOST_TEST, &HOST_TEST_GRANTS).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        let fields = f.addons.entry_fields();
        assert_eq!((fields[0].0.as_str(), fields[0].2.key.as_str()), (id, "ticket"));
        let found = f.addons.field_search(id, "ticket", "many", None).await.unwrap();
        assert_eq!(found.len(), MAX_FIELD_OPTIONS);
        assert_eq!(found[0].value, "A-0");
        assert_eq!(found[0].label, "twolines");
        assert_eq!(found[0].detail.as_ref().unwrap().len(), 200);
        assert!(f.addons.field_search(id, "other", "many", None).await.is_err());
        let started = std::time::Instant::now();
        let error = f
            .addons
            .field_search(id, "ticket", "slow", None)
            .await
            .unwrap_err();
        assert!(error.contains("longer than 800 ms"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn an_addon_reads_and_writes_only_its_own_entry_fields() {
        let Some(f) = load(HOST_TEST, &HOST_TEST_GRANTS).await else {
            return;
        };
        let project = project(&f.core).await;
        let mut input = entry_input(&f.core, &project, "x").await;
        let value = |v: &str| entry_fields::EntryFieldValue {
            value: v.into(),
            label: v.into(),
            reference: None,
        };
        input.addon_fields = Some(
            [
                ("dev.zeima.host-test/ticket".to_string(), value("mine")),
                ("dev.zeima.jira/issue".to_string(), value("theirs")),
            ]
            .into(),
        );
        let entry = f.core.create_entry(input).await.unwrap();
        assert_eq!(searched(&f, "seen").await, ["ticket=mine:"]);
        // Events carry only the add-on's own fields.
        let event = DomainEvent::EntryCreated { entry: entry.clone() };
        let loaded = f.addons.loaded().remove(0);
        let sent = event_for(&f.core, &loaded, &event).await.unwrap();
        assert!(sent.contains("mine") && !sent.contains("theirs") && !sent.contains("addonFields"));
        let exported = sdk_entries(vec![entry.clone()], chrono_tz::UTC, "com.example.none");
        assert!(exported[0].fields.is_empty());
        f.core.delete_entry(&entry.id).await.unwrap();

        assert_eq!(searched(&f, "create").await, ["ticket"]);
        let created = f.core.list_entries(Range { from: 0, to: T0 }).await.unwrap();
        let stored = &created[0].addon_fields["dev.zeima.host-test/ticket"];
        assert_eq!(
            (stored.value.as_str(), stored.reference.as_deref()),
            ("T-1", Some("id-1"))
        );
        let error = f
            .addons
            .field_search("dev.zeima.host-test", "ticket", "foreign", None)
            .await
            .unwrap_err();
        assert!(error.contains("entry_fields"), "{error}");
    }

    /// The Jira package against a local stand-in: its address and token as set in the app.
    #[tokio::test]
    async fn the_jira_addon_searches_with_the_saved_token() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, requests) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = seen.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let body = r#"{"sections":[{"issues":[{"key":"ABC-1","summaryText":"Fix login"}]}]}"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let address = format!("http://127.0.0.1:{port}/jira");
        let id = "dev.zeima.jira";
        let Some(f) = load_with(
            "dev.zeima.jira-1.0.0.zip",
            &[Permission::Network],
            &[("base_url", address.as_str())],
        )
        .await
        else {
            return;
        };
        // Not set up yet: nothing, and no error.
        assert!(f
            .addons
            .field_search(id, "issue", "login", None)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(f.addons.error(id), None);
        save_secret(&f, id, "pat-1").await;
        // The first call may take longer than a search is given on a slow machine; the answer is then cached.
        let mut found = f.addons.field_search(id, "issue", "login", None).await;
        for _ in 0..20 {
            if found.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            found = f.addons.field_search(id, "issue", "login", None).await;
        }
        let found = found.unwrap();
        assert_eq!(
            (found[0].value.as_str(), found[0].label.as_str()),
            ("ABC-1", "Fix login")
        );
        let request = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            request.starts_with("GET /jira/rest/api/2/issue/picker?query=login&currentJQL= "),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer pat-1"),
            "{request}"
        );
        let suggested = f.addons.suggest("login").await;
        assert_eq!(suggested[0].1.fields["issue"].value, "ABC-1");
    }

    const ORG_WS: &str = "0192f000-0000-7000-8000-0000000000aa";

    /// An organization "Acme" the person (alice) belongs to, with one entry carrying `fields`.
    async fn org_entry_with(
        f: &Fixture,
        fields: &[(&str, &str)],
        start: i64,
    ) -> (zeima_core::Core, zeima_core::model::TimeEntry) {
        sign_in(f, Some(ALICE)).await;
        adopt(f, ALICE).await;
        let org = f.core.scoped(ORG_WS, "alice");
        let project = project(&org).await;
        let mut input = entry_input(&org, &project, "org secret note").await;
        input.start_at = start;
        input.end_at = Some(start + HOUR);
        input.addon_fields = Some(
            fields
                .iter()
                .map(|(k, v)| {
                    let value = entry_fields::EntryFieldValue {
                        value: v.to_string(),
                        label: "Summary".into(),
                        reference: None,
                    };
                    (k.to_string(), value)
                })
                .collect(),
        );
        let entry = org.create_entry(input).await.unwrap();
        (org, entry)
    }

    #[tokio::test]
    async fn add_ons_without_consent_see_nothing_of_organizations() {
        let Some(f) = load(HOST_TEST, &HOST_TEST_GRANTS).await else {
            return;
        };
        let (_, entry) = org_entry_with(&f, &[("dev.zeima.host-test/ticket", "T-9")], T0).await;
        // It declares no [org_entries]: not even a consent row would let it in.
        allow(
            &f,
            "dev.zeima.host-test",
            Some(&consent("https://x.example:443", false)),
        )
        .await;
        assert!(searched(&f, "seen").await.is_empty());
        let loaded = f.addons.loaded().remove(0);
        let event = DomainEvent::EntryCreated { entry: entry.clone() };
        assert_eq!(event_for(&f.core, &loaded, &event).await, None);
        let deleted = DomainEvent::EntryDeleted {
            entry_id: entry.id,
            workspace_id: ORG_WS.into(),
        };
        assert_eq!(event_for(&f.core, &loaded, &deleted).await, None);
    }

    fn consent(origin: &str, notes: bool) -> zeima_core::AddonOrgConsent {
        zeima_core::AddonOrgConsent {
            origin: origin.into(),
            notes,
        }
    }

    /// The tick the app runs soon after an event.
    async fn sync(f: &Fixture, id: &str) {
        f.addons.tick_soon(id);
        f.addons.tick(T0, chrono_tz::UTC).await;
        assert_eq!(f.addons.error(id), None);
    }

    async fn looked_up(f: &Fixture, entry: &str) -> Vec<sdk::Entry> {
        let loaded = f.addons.loaded().remove(0);
        by_id(&f.core, &loaded.manifest, &loaded.record, &[entry.to_string()])
            .await
            .unwrap()
    }

    /// A stand-in Jira Data Center; returns its address and the requests (head and body) it gets.
    fn fake_jira() -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (seen, requests) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // What was posted, as the worklog `7` is read back.
            let mut posted = String::new();
            for mut stream in listener.incoming().flatten() {
                let mut data = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).to_ascii_lowercase();
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        body.len() >= length
                    });
                    if complete || n == 0 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&data).into_owned();
                let (status, body) = if request.starts_with("POST") {
                    posted = request
                        .split_once("\r\n\r\n")
                        .map(|(_, b)| b.to_string())
                        .unwrap_or_default();
                    ("201 Created", r#"{"id":"7"}"#.to_string())
                } else if request.contains("/myself") {
                    ("200 OK", r#"{"key":"me","name":"me"}"#.to_string())
                } else if request.starts_with("DELETE") {
                    ("204 No Content", String::new())
                } else if request.contains("/worklog/7") {
                    let mut worklog: serde_json::Value = serde_json::from_str(&posted).unwrap_or_default();
                    worklog["id"] = "7".into();
                    worklog["author"] = serde_json::json!({ "key": "me", "name": "me" });
                    ("200 OK", worklog.to_string())
                } else {
                    ("200 OK", r#"{"total":0,"worklogs":[]}"#.to_string())
                };
                let _ = seen.send(request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (address, requests)
    }

    #[tokio::test]
    async fn organization_worklogs_need_the_scope_and_the_consent() {
        let id = "dev.zeima.jira";
        let grants = [
            Permission::Network,
            Permission::EntriesRead,
            Permission::EntryFieldsWrite,
            Permission::Notify,
        ];
        for scope in ["personal", "all"] {
            let (address, requests) = fake_jira();
            let settings = [
                ("base_url", address.as_str()),
                ("worklogs", "true"),
                ("worklog_scope", scope),
            ];
            let Some(f) = load_with("dev.zeima.jira-1.0.0.zip", &grants, &settings).await else {
                return;
            };
            let origin = save_secret(&f, id, "pat").await;
            let (org, entry) = org_entry_with(&f, &[("dev.zeima.jira/issue", "ABC-1")], T0).await;
            let event = DomainEvent::EntryCreated { entry: entry.clone() };
            let loaded = f.addons.loaded().remove(0);
            // No consent: the add-on's setting alone is never enough.
            assert_eq!(event_for(&f.core, &loaded, &event).await, None);
            f.addons.dispatch(&f.core, &event).await;
            f.addons.tick(T0, chrono_tz::UTC).await;
            assert!(requests.try_recv().is_err());
            // A consent for another address is none.
            allow(&f, id, Some(&consent("https://elsewhere.example:443", false))).await;
            assert_eq!(event_for(&f.core, &loaded, &event).await, None);
            allow(&f, id, Some(&consent(&origin, false))).await;
            // What it gets: times and its field, no note, project or activity.
            let sent = event_for(&f.core, &loaded, &event).await.unwrap();
            assert!(sent.contains("ABC-1") && sent.contains("Acme"), "{sent}");
            assert!(!sent.contains("org secret note"), "{sent}");
            assert!(!sent.contains(entry.project_id.as_deref().unwrap()), "{sent}");
            // Somebody else's entry of the organization never.
            let mut theirs = entry.clone();
            theirs.user_id = "bob".into();
            let theirs = DomainEvent::EntryCreated { entry: theirs };
            assert_eq!(event_for(&f.core, &loaded, &theirs).await, None);

            f.addons.dispatch(&f.core, &event).await;
            assert_eq!(f.addons.error(id), None);
            // The event only queues: nothing is sent inside it.
            assert!(requests.try_recv().is_err());
            sync(&f, id).await;
            let sent: Vec<String> = requests.try_iter().collect();
            if scope == "personal" {
                assert!(sent.is_empty(), "{sent:?}");
                continue;
            }
            let post = sent.iter().find(|r| r.starts_with("POST")).expect("a worklog");
            assert!(
                post.starts_with("POST /rest/api/2/issue/ABC-1/worklog?adjustEstimate=auto "),
                "{post}"
            );
            assert!(post.contains(&format!("[zeima:{}]", entry.id)), "{post}");
            assert!(
                post.contains("\"timeSpentSeconds\":3600") && !post.contains("secret note"),
                "{post}"
            );
            let stored = org.get_entry(&entry.id).await.unwrap();
            assert_eq!(
                stored.addon_fields["dev.zeima.jira/issue"].reference.as_deref(),
                Some(format!("7@{address}").as_str())
            );
            // Revoked: nothing more.
            allow(&f, id, None).await;
            f.addons
                .dispatch(
                    &f.core,
                    &DomainEvent::EntryUpdated {
                        entry: stored,
                        by_addon: None,
                    },
                )
                .await;
            // Nor is a deletion that cannot be seen any more taken for one: the consent is gone.
            sync(&f, id).await;
            assert!(requests.try_recv().is_err());
            allow(&f, id, Some(&consent(&origin, false))).await;
            sync(&f, id).await;
            assert!(requests.try_iter().all(|r| r.starts_with("GET")));
            // Deleted, and the event is lost: the tick finds the tombstone.
            org.delete_entry(&entry.id).await.unwrap();
            allow(&f, id, None).await;
            sync(&f, id).await;
            assert!(requests.try_recv().is_err(), "without consent nothing is known");
            allow(&f, id, Some(&consent(&origin, false))).await;
            sync(&f, id).await;
            let sent: Vec<String> = requests.try_iter().collect();
            assert!(
                sent.iter()
                    .any(|r| r.starts_with("DELETE /rest/api/2/issue/ABC-1/worklog/7")),
                "{sent:?}"
            );
        }
    }

    #[tokio::test]
    async fn organization_notes_need_a_consent_that_covers_them() {
        let id = "dev.zeima.jira";
        let settings = [("base_url", "https://jira.example.com"), ("send_note", "true")];
        let grants = [Permission::Network, Permission::EntriesRead];
        let Some(f) = load_with("dev.zeima.jira-1.0.0.zip", &grants, &settings).await else {
            return;
        };
        let (_, entry) = org_entry_with(&f, &[("dev.zeima.jira/issue", "ABC-1")], T0).await;
        let event = DomainEvent::EntryCreated { entry };
        let loaded = f.addons.loaded().remove(0);
        for notes in [false, true] {
            allow(&f, id, Some(&consent("https://jira.example.com:443", notes))).await;
            let sent = event_for(&f.core, &loaded, &event).await.unwrap();
            assert_eq!(sent.contains("org secret note"), notes, "{sent}");
        }
    }

    #[tokio::test]
    async fn unlinked_and_foreign_organization_entries_stay_unknown() {
        let id = "dev.zeima.jira";
        let settings = [("base_url", "https://jira.example.com")];
        let grants = [Permission::Network, Permission::EntriesRead];
        let Some(f) = load_with("dev.zeima.jira-1.0.0.zip", &grants, &settings).await else {
            return;
        };
        let (org, plain) = org_entry_with(&f, &[], T0).await;
        allow(&f, id, Some(&consent("https://jira.example.com:443", false))).await;
        let loaded = f.addons.loaded().remove(0);
        let updated = |entry: &zeima_core::model::TimeEntry| DomainEvent::EntryUpdated {
            entry: entry.clone(),
            by_addon: None,
        };
        let deleted = |entry_id: &str| DomainEvent::EntryDeleted {
            entry_id: entry_id.into(),
            workspace_id: ORG_WS.into(),
        };
        // Never linked: neither its changes nor its deletion.
        assert_eq!(event_for(&f.core, &loaded, &updated(&plain)).await, None);
        org.delete_entry(&plain.id).await.unwrap();
        assert_eq!(event_for(&f.core, &loaded, &deleted(&plain.id)).await, None);
        // Unknown, or somebody else's: not the person's own deletion.
        assert_eq!(event_for(&f.core, &loaded, &deleted("nobody")).await, None);
        let mut input = entry_input(&org, plain.project_id.as_deref().unwrap(), "n").await;
        input.start_at = T0 + 2 * HOUR;
        input.end_at = Some(T0 + 3 * HOUR);
        let value = entry_fields::EntryFieldValue {
            value: "ABC-1".into(),
            label: "Summary".into(),
            reference: None,
        };
        input.addon_fields = Some([("dev.zeima.jira/issue".to_string(), value)].into());
        let linked = org.create_entry(input).await.unwrap();
        assert!(event_for(&f.core, &loaded, &updated(&linked)).await.is_some());
        assert!(looked_up(&f, &plain.id).await.is_empty());
        assert_eq!(looked_up(&f, &linked.id).await.len(), 1);
        // The link goes: told once.
        let mut gone = linked.clone();
        gone.addon_fields.clear();
        f.addons.dispatch(&f.core, &updated(&gone)).await;
        assert_eq!(f.addons.error(id), None);
        assert_eq!(event_for(&f.core, &loaded, &updated(&gone)).await, None);
        // It can still look the entry up, without the note.
        org.set_addon_field(&linked.id, id, "issue", None).await.unwrap();
        let found = looked_up(&f, &linked.id).await;
        assert_eq!(
            (found.len(), found[0].fields.len(), found[0].note.as_str()),
            (1, 0, "")
        );
        let theirs = f.core.scoped(ORG_WS, "bob");
        org.delete_entry(&linked.id).await.unwrap();
        assert!(event_for(&f.core, &loaded, &deleted(&linked.id)).await.is_some());
        assert!(theirs
            .deleted_entries(std::slice::from_ref(&linked.id))
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn a_redirect_from_the_allowed_host_is_not_followed() {
        use std::io::{Read, Write};
        let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let target = format!("http://{}/stolen", elsewhere.local_addr().unwrap());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (seen, requests) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = seen.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let _ = write!(
                    stream,
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        let settings = [("base_url", address.as_str())];
        let Some(f) = load_with("dev.zeima.jira-1.0.0.zip", &[Permission::Network], &settings).await else {
            return;
        };
        let id = "dev.zeima.jira";
        save_secret(&f, id, "pat").await;
        let found = f.addons.field_search(id, "issue", "login", None).await;
        assert!(found.is_err(), "{found:?}");
        assert!(requests.recv_timeout(Duration::from_secs(5)).is_ok());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(elsewhere.accept().is_err(), "the redirect was followed");
    }

    #[test]
    fn a_tick_after_events_waits_a_moment_and_is_not_repeated_at_once() {
        let addons = Addons::default();
        assert_eq!(addons.soon_after("a", T0), Some(Duration::from_secs(2)));
        // One is waiting already: more events add none.
        assert_eq!(addons.soon_after("a", T0), None);
        addons.waiting_ticks.lock().unwrap().clear();
        addons.last_tick.lock().unwrap().insert("a".into(), T0);
        assert_eq!(addons.soon_after("a", T0 + 5_000), Some(Duration::from_secs(10)));
        assert_eq!(addons.soon_after("b", T0), Some(Duration::from_secs(2)));
    }

    #[tokio::test]
    async fn a_slow_add_on_delays_only_itself_and_overflows_alone() {
        let mut queues = EventQueues::default();
        let (done, mut got) = tokio::sync::mpsc::unbounded_channel();
        let event = Arc::new(Queued {
            event: DomainEvent::EntryDeleted {
                entry_id: "e".into(),
                workspace_id: "w".into(),
            },
            identity: None,
        });
        let slow = || -> Handler { Box::new(|_| Box::pin(std::future::pending::<()>())) };
        let mut dropped = 0;
        for _ in 0..EVENT_QUEUE + 10 {
            dropped += usize::from(!queues.push("slow", event.clone(), slow));
        }
        assert!(dropped >= 9, "{dropped}");
        let fast = move || -> Handler {
            Box::new(move |_| {
                let done = done.clone();
                Box::pin(async move {
                    let _ = done.send(());
                })
            })
        };
        assert!(queues.push("fast", event, fast));
        tokio::time::timeout(Duration::from_secs(5), got.recv())
            .await
            .expect("not held up by the slow one");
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
            task_id: None,
            activity_id: Some(activity.id),
            project_id: Some(project.into()),
            start_at: T0,
            end_at: Some(T0 + HOUR + HOUR / 2),
            tz: None,
            note: note.into(),
            billable: None,
            tag_ids: vec![],
            cost_center_id: None,
            addon_fields: None,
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
            entries: sdk_entries(entries, chrono_tz::UTC, "dev.zeima.csv-export"),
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

        f.addons
            .dispatch(&f.core, &DomainEvent::EntryStopped { entry })
            .await;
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
        f.addons
            .dispatch(&f.core, &DomainEvent::DayClosed { date, day })
            .await;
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
        f.addons
            .dispatch(&f.core, &DomainEvent::DayClosed { date, day })
            .await;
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
                    start_time: None,
                    end_time: None,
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
                &f.core,
                &f.core.ctx().workspace_id,
                "meeting.changed",
                serde_json::json!({ "change": "cancelled", "meetingId": "m1", "meeting": { "id": "m1", "title": "Planning" } }),
            )
            .await;
        f.addons
            .dispatch_app_event(
                &f.core,
                &f.core.ctx().workspace_id,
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
                &f.core,
                &f.core.ctx().workspace_id,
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
                &f.core,
                &f.core.ctx().workspace_id,
                "meeting.changed",
                serde_json::json!({ "change": "cancelled", "meetingId": "m1", "meeting": { "title": "Planning" } }),
            )
            .await;
        f.addons
            .dispatch_app_event(
                &f.core,
                &f.core.ctx().workspace_id,
                "absence.changed",
                serde_json::json!({ "change": "approved", "absenceId": "a1", "absence": { "startDate": "2026-10-12", "endDate": "2026-10-12" } }),
            )
            .await;
        assert!(f.notifications.lock().unwrap().is_empty());
    }

    /// A signed-in person (`alice`) with an organization's workspace holding a meeting
    /// organized by `bob`; returns the handle on that workspace and the meeting's id.
    async fn organization(f: &Fixture) -> (zeima_core::Core, String) {
        sign_in(f, Some(ALICE)).await;
        adopt(f, ALICE).await;
        f.core.set_org_identity("ws-org", Some(ALICE)).await.unwrap();
        f.core
            .adopt_org_workspace("ws-org", "org-1", "Acme", "alice", "Alice")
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
        // It can reach the network: only an account's own add-on is given organization data.
        assert!(f
            .core
            .claim_addon("dev.zeima.host-test", Some(ALICE))
            .await
            .unwrap());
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
        assert!(f.core.claim_addon(id, Some(ALICE)).await.unwrap());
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
                &f.core,
                &f.core.ctx().workspace_id,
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

    // ----------------------------------------------------------------------
    // Add-on state belongs to the account that set it up
    // ----------------------------------------------------------------------

    const JIRA: &str = "dev.zeima.jira";
    /// `alice`'s user id at another sign-in service.
    const ALICE_ELSEWHERE: &str = "https://id.other.example|alice";

    /// Jira with organization worklogs, a token saved and the organization allowed by `ALICE`.
    async fn jira_of_alice() -> Option<(Fixture, std::sync::mpsc::Receiver<String>, String)> {
        let (address, requests) = fake_jira();
        let settings = [
            ("base_url", address.as_str()),
            ("worklogs", "true"),
            ("worklog_scope", "all"),
        ];
        let grants = [
            Permission::Network,
            Permission::EntriesRead,
            Permission::EntryFieldsWrite,
            Permission::Notify,
        ];
        let f = load_with("dev.zeima.jira-1.0.0.zip", &grants, &settings).await?;
        sign_in(&f, Some(ALICE)).await;
        let origin = save_secret(&f, JIRA, "pat").await;
        allow(&f, JIRA, Some(&consent(&origin, true))).await;
        Some((f, requests, origin))
    }

    /// An entry of `user` in the organization, linked to a Jira issue.
    async fn linked_entry(f: &Fixture, user: &str, start: i64) -> zeima_core::model::TimeEntry {
        let org = f.core.scoped(ORG_WS, user);
        let project = match org.list_projects(true).await.unwrap().pop() {
            Some(existing) => existing.id,
            None => project(&org).await,
        };
        let mut input = entry_input(&org, &project, "org secret note").await;
        input.start_at = start;
        input.end_at = Some(start + HOUR);
        let value = entry_fields::EntryFieldValue {
            value: "ABC-1".into(),
            label: "Summary".into(),
            reference: None,
        };
        input.addon_fields = Some([(format!("{JIRA}/issue"), value)].into());
        org.create_entry(input).await.unwrap()
    }

    /// What the add-on can be given of the organization now.
    async fn given(f: &Fixture, entry: &zeima_core::model::TimeEntry) -> bool {
        let loaded = f.addons.loaded().remove(0);
        let event = DomainEvent::EntryCreated { entry: entry.clone() };
        let by_event = event_for(&f.core, &loaded, &event).await.is_some();
        let by_id = !looked_up(f, &entry.id).await.is_empty();
        assert_eq!(by_event, by_id);
        by_id
    }

    #[tokio::test]
    async fn another_account_gets_nothing_from_an_add_on_set_up_by_the_first() {
        let Some((f, requests, origin)) = jira_of_alice().await else {
            return;
        };
        adopt(&f, ALICE).await;
        let first = linked_entry(&f, "alice", T0).await;
        assert!(given(&f, &first).await);
        // Queued, not yet sent, when the account changes.
        f.addons
            .dispatch(&f.core, &DomainEvent::EntryCreated { entry: first.clone() })
            .await;
        assert!(requests.try_recv().is_err());

        // Signed out: paused. Nothing runs, nothing is searched.
        sign_in(&f, None).await;
        assert!(!f.core.addon_active(JIRA).await.unwrap());
        f.addons.tick_soon(JIRA);
        f.addons.tick(T0, chrono_tz::UTC).await;
        assert!(f.addons.field_search(JIRA, "issue", "ABC", None).await.is_err());
        assert!(!given(&f, &first).await);
        assert!(requests.try_recv().is_err());

        // Another account, the workspace not yet adopted (the app still acts in it as alice).
        sign_in(&f, Some(BOB)).await;
        f.addons.tick_soon(JIRA);
        f.addons.tick(T0, chrono_tz::UTC).await;
        assert!(!given(&f, &first).await);
        assert!(requests.try_recv().is_err());

        // Adopted: the same workspace, shared by both.
        adopt(&f, BOB).await;
        let theirs = linked_entry(&f, "bob", T0 + 2 * HOUR).await;
        assert!(!given(&f, &theirs).await);
        let event = DomainEvent::EntryCreated { entry: theirs };
        f.addons.dispatch(&f.core, &event).await;
        sync(&f, JIRA).await;
        assert!(requests.try_recv().is_err());
        // Nor may bob's account take it over.
        assert!(!f.core.claim_addon(JIRA, Some(BOB)).await.unwrap());

        // Alice is back: her consent is still there and the queue drains.
        sign_in(&f, Some(ALICE)).await;
        adopt(&f, ALICE).await;
        assert!(f
            .core
            .addon_org_consents(JIRA, ALICE)
            .await
            .unwrap()
            .contains_key(ORG_WS));
        sync(&f, JIRA).await;
        let sent: Vec<String> = requests.try_iter().collect();
        assert!(
            sent.iter()
                .any(|r| r.starts_with("POST") && r.contains(&format!("[zeima:{}]", first.id))),
            "{sent:?}"
        );
        assert_eq!(
            origin,
            f.core.addon_org_consents(JIRA, ALICE).await.unwrap()[ORG_WS].origin
        );
    }

    /// Calls the plugin without the host's own check before a hook, as a call that was already running would go on.
    async fn running_call(f: &Fixture, function: &'static str, input: String) -> String {
        let plugin = f.addons.loaded().remove(0).plugin.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = plugin.lock().unwrap().call::<&str, String>(function, &input);
            result.unwrap_or_else(|e| format!("{e:?}"))
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_running_call_reaches_no_secret_or_token_after_the_account_changed() {
        let Some(f) = load(HOST_TEST, &[Permission::Network]).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        sign_in(&f, Some(ALICE)).await;
        f.secrets
            .set("addon:dev.zeima.host-test:oauth:demo", "rt-1")
            .unwrap();
        assert!(f.core.claim_addon(id, Some(ALICE)).await.unwrap());
        let request = serde_json::to_string(&sdk::TimelineRequest {
            range: sdk::Range {
                from: T0,
                to: T0 + 24 * HOUR,
            },
            timezone: "UTC".into(),
        })
        .unwrap();
        assert!(running_call(&f, "timeline_events", request.clone())
            .await
            .contains("token=at-1"));
        sign_in(&f, Some(BOB)).await;
        let out = running_call(&f, "timeline_events", request.clone()).await;
        assert!(
            out.contains("addon_other_account") && !out.contains("at-1"),
            "{out}"
        );
        let tick = serde_json::to_string(&sdk::Tick {
            events_lost: false,
            now: T0,
            timezone: "UTC".into(),
            local_date: "2026-10-05".into(),
            local_time: "08:00".into(),
        })
        .unwrap();
        let out = running_call(&f, "on_schedule_tick", tick).await;
        assert!(out.contains("addon_other_account"), "{out}");
        assert!(f.core.addon_secret_names(id).await.unwrap().is_empty());
        // Nor through the app.
        assert!(f
            .addons
            .timeline(&serde_json::from_str(&request).unwrap())
            .await
            .is_empty());
    }

    #[tokio::test]
    async fn a_running_call_sends_nothing_after_the_account_changed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/cal.ics", listener.local_addr().unwrap());
        let Some(f) = load_with(
            "dev.zeima.ics-calendar-1.0.0.zip",
            &[Permission::Network],
            &[("url", url.as_str())],
        )
        .await
        else {
            return;
        };
        sign_in(&f, Some(ALICE)).await;
        assert!(f
            .core
            .claim_addon("dev.zeima.ics-calendar", Some(ALICE))
            .await
            .unwrap());
        sign_in(&f, Some(BOB)).await;
        let tick = serde_json::to_string(&sdk::Tick {
            events_lost: false,
            now: T0,
            timezone: "UTC".into(),
            local_date: "2026-10-05".into(),
            local_time: "08:00".into(),
        })
        .unwrap();
        // The tick's first act is the download: Extism's own host function refuses it.
        let out = running_call(&f, "on_schedule_tick", tick).await;
        assert!(out.contains("is not allowed now"), "{out}");
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
    }

    #[tokio::test]
    async fn a_local_add_on_set_up_signed_out_keeps_working_and_a_consent_claims_it() {
        let (address, requests) = fake_jira();
        let settings = [
            ("base_url", address.as_str()),
            ("worklogs", "true"),
            ("worklog_scope", "all"),
        ];
        let grants = [
            Permission::Network,
            Permission::EntriesRead,
            Permission::EntryFieldsWrite,
        ];
        let Some(f) = load_with("dev.zeima.jira-1.0.0.zip", &grants, &settings).await else {
            return;
        };
        assert!(f.core.claim_addon(JIRA, None).await.unwrap());
        let origin = save_secret(&f, JIRA, "pat").await;
        let project = project(&f.core).await;
        let mut input = entry_input(&f.core, &project, "mine").await;
        let value = entry_fields::EntryFieldValue {
            value: "ABC-2".into(),
            label: "Summary".into(),
            reference: None,
        };
        input.addon_fields = Some([(format!("{JIRA}/issue"), value)].into());

        // First sign-in: the connection stays the device's, personal entries still go.
        sign_in(&f, Some(ALICE)).await;
        assert!(f.core.get_addon(JIRA).await.unwrap().owner.is_none());
        let personal = f.core.create_entry(input).await.unwrap();
        f.addons
            .dispatch(
                &f.core,
                &DomainEvent::EntryCreated {
                    entry: personal.clone(),
                },
            )
            .await;
        sync(&f, JIRA).await;
        assert!(requests.try_iter().any(|r| r.starts_with("POST")));

        // The organization only after the consent, which makes the add-on alice's.
        adopt(&f, ALICE).await;
        let org = linked_entry(&f, "alice", T0 + 3 * HOUR).await;
        assert!(!given(&f, &org).await);
        allow(&f, JIRA, Some(&consent(&origin, false))).await;
        assert_eq!(
            f.core.get_addon(JIRA).await.unwrap().owner.as_deref(),
            Some(ALICE)
        );
        assert!(given(&f, &org).await);
        sign_in(&f, None).await;
        assert!(!f.core.addon_active(JIRA).await.unwrap());
    }

    #[tokio::test]
    async fn the_same_user_id_at_another_sign_in_service_is_someone_else() {
        let Some((f, _requests, origin)) = jira_of_alice().await else {
            return;
        };
        adopt(&f, ALICE).await;
        let entry = linked_entry(&f, "alice", T0).await;
        assert!(given(&f, &entry).await);
        sign_in(&f, Some(ALICE_ELSEWHERE)).await;
        assert!(!f.core.addon_active(JIRA).await.unwrap());
        assert!(!given(&f, &entry).await);
        assert!(!f.core.claim_addon(JIRA, Some(ALICE_ELSEWHERE)).await.unwrap());
        assert!(crate::workspaces::identity_cores(&f.core, ALICE_ELSEWHERE)
            .await
            .is_empty());
        // And a consent under her own account does not reach a workspace listed by the other service.
        sign_in(&f, Some(ALICE)).await;
        f.core
            .set_org_identity(ORG_WS, Some(ALICE_ELSEWHERE))
            .await
            .unwrap();
        f.core
            .set_addon_org_consent(JIRA, ALICE, ORG_WS, Some(&consent(&origin, false)))
            .await
            .unwrap();
        assert!(!given(&f, &entry).await);
    }

    #[tokio::test]
    async fn organization_meetings_and_absences_are_only_for_the_account_that_listed_them() {
        let Some(f) = load(HOST_TEST, &MEETING_PERMISSIONS).await else {
            return;
        };
        let id = "dev.zeima.host-test";
        // Two of them: the fixture's own and the one with the meeting.
        organization(&f).await;
        let org = |granted: &'static [Permission]| {
            let core = f.core.clone();
            async move { org_data_cores(&core, id, granted).await.len() }
        };
        // Nobody's and without the network: nothing can leave, so the person's meetings are read.
        assert_eq!(org(&[]).await, 2);
        let planning =
            |seen: Vec<(String, sdk::Suggestion)>| seen.iter().any(|(_, s)| s.label.starts_with("Planning "));
        assert!(planning(f.addons.suggest("meetings").await));
        // Nobody's but able to send: not before it is an account's.
        assert_eq!(org(&[Permission::Network]).await, 0);
        assert!(f.core.claim_addon(id, Some(ALICE)).await.unwrap());
        assert_eq!(org(&[Permission::Network]).await, 2);
        sign_in(&f, None).await;
        assert_eq!(org(&[]).await, 0);
        // The app itself still sees the workspace.
        assert_eq!(crate::workspaces::cores_of(&f.core).await.len(), 3);
        f.core.delete_addon(id).await.unwrap();
        f.core
            .save_addon(id, "1.0.0", &MEETING_PERMISSIONS)
            .await
            .unwrap();
        // Another account, before its first sync: alice's workspace is not its.
        sign_in(&f, Some(BOB)).await;
        assert_eq!(org(&[]).await, 0);
        assert!(!planning(f.addons.suggest("meetings").await));
    }

    #[tokio::test]
    async fn an_event_that_waited_through_an_account_change_is_not_delivered() {
        let Some(f) = load("dev.zeima.recent-notes-1.0.0.zip", &[Permission::Notify]).await else {
            return;
        };
        let id = "dev.zeima.recent-notes";
        let project = project(&f.core).await;
        let input = entry_input(&f.core, &project, "waited").await;
        let entry = f.core.create_entry(input).await.unwrap();
        sign_in(&f, Some(ALICE)).await;
        let queued = Queued::now(&f.core, DomainEvent::EntryStopped { entry }).await;
        sign_in(&f, Some(BOB)).await;
        f.addons.deliver(&f.core, id, &queued).await;
        assert!(f.core.addon_kv_keys(id, "").await.unwrap().is_empty());
        sign_in(&f, Some(ALICE)).await;
        f.addons.deliver(&f.core, id, &queued).await;
        assert!(!f.core.addon_kv_keys(id, "").await.unwrap().is_empty());
    }
}
