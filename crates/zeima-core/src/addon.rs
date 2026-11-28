//! Addon manifest (`addon.toml`): identity, permissions, hooks, export
//! formats and the settings form. Pure parsing and validation; the app
//! loads and runs the WASM module (docs/addons.md).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// What an addon may do. The user grants all requested permissions when
/// installing; host functions check them on every call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum Permission {
    /// Read time entries.
    #[serde(rename = "entries:read")]
    EntriesRead,
    /// Create time entries.
    #[serde(rename = "entries:write")]
    EntriesWrite,
    /// Set the add-on's own `entry_fields` on existing time entries.
    #[serde(rename = "entries:fields")]
    EntryFieldsWrite,
    #[serde(rename = "projects:read")]
    ProjectsRead,
    /// Read the activities (what kind of work an entry is).
    #[serde(rename = "activities:read")]
    ActivitiesRead,
    #[serde(rename = "tags:read")]
    TagsRead,
    #[serde(rename = "cost-centers:read")]
    CostCentersRead,
    /// Read the person's meetings and what they answered (organization workspaces).
    #[serde(rename = "meetings:read")]
    MeetingsRead,
    /// Answer meetings in the person's name.
    #[serde(rename = "meetings:respond")]
    MeetingsRespond,
    /// Read names and email addresses of the people in the person's meetings.
    #[serde(rename = "people:read")]
    PeopleRead,
    /// Read the person's absences and their approval status.
    #[serde(rename = "absences:read")]
    AbsencesRead,
    /// Read work days: target, worked time, balance, holidays.
    #[serde(rename = "work:read")]
    WorkRead,
    /// Show desktop notifications.
    #[serde(rename = "notify")]
    Notify,
    /// HTTP requests, only to `allowed_hosts`.
    #[serde(rename = "network")]
    Network,
}

/// Events and calls an addon reacts to. Each hook maps to an exported
/// WASM function (docs/addons.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub enum Hook {
    #[serde(rename = "entry.started")]
    EntryStarted,
    #[serde(rename = "entry.stopped")]
    EntryStopped,
    #[serde(rename = "entry.created")]
    EntryCreated,
    #[serde(rename = "entry.updated")]
    EntryUpdated,
    #[serde(rename = "entry.deleted")]
    EntryDeleted,
    #[serde(rename = "day.closed")]
    DayClosed,
    /// A meeting of the person was created, changed, cancelled or answered.
    #[serde(rename = "meeting.changed")]
    MeetingChanged,
    /// An absence of the person was requested, changed, decided or deleted.
    #[serde(rename = "absence.changed")]
    AbsenceChanged,
    /// Custom report export formats (`export_formats`).
    #[serde(rename = "report.export")]
    ReportExport,
    /// Extra options in the quick switch.
    #[serde(rename = "quickswitch.suggest")]
    QuickswitchSuggest,
    /// Called every `schedule_minutes`.
    #[serde(rename = "schedule.tick")]
    ScheduleTick,
    /// Items shown in the timesheet calendar, e.g. calendar events.
    #[serde(rename = "timeline.events")]
    TimelineEvents,
    /// Answers participants gave elsewhere, shown beside a meeting.
    #[serde(rename = "meeting.responses")]
    MeetingResponses,
    /// Search behind the add-on's `entry_fields` in the entry dialog.
    #[serde(rename = "entry_field.search")]
    EntryFieldSearch,
}

impl Hook {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EntryStarted => "entry.started",
            Self::EntryStopped => "entry.stopped",
            Self::EntryCreated => "entry.created",
            Self::EntryUpdated => "entry.updated",
            Self::EntryDeleted => "entry.deleted",
            Self::DayClosed => "day.closed",
            Self::MeetingChanged => "meeting.changed",
            Self::AbsenceChanged => "absence.changed",
            Self::ReportExport => "report.export",
            Self::QuickswitchSuggest => "quickswitch.suggest",
            Self::ScheduleTick => "schedule.tick",
            Self::TimelineEvents => "timeline.events",
            Self::MeetingResponses => "meeting.responses",
            Self::EntryFieldSearch => "entry_field.search",
        }
    }

    /// Hooks fed by domain events (`crate::events::DomainEvent`).
    pub fn is_event(self) -> bool {
        !matches!(
            self,
            Self::ReportExport
                | Self::QuickswitchSuggest
                | Self::ScheduleTick
                | Self::TimelineEvents
                | Self::MeetingResponses
                | Self::EntryFieldSearch
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ExportFormatDef {
    /// Unique within the addon.
    pub id: String,
    /// Shown in the report export menu.
    pub name: String,
    /// File extension without dot, e.g. `csv`.
    pub extension: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum SettingType {
    Text,
    Number,
    Boolean,
    /// One of `options`.
    Select,
    /// Text shown masked in the form.
    Password,
    /// Kept in the OS keychain and bound to the address in `bound_to`; entered through its own form control,
    /// never part of the settings or the add-on's config (`host::setting_secret`).
    Secret,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SettingOption {
    pub value: String,
    pub label: String,
}

/// An account the user can connect on the Addons page (OAuth 2
/// authorization code flow with PKCE in the system browser). The app keeps
/// the refresh token in the OS keychain; the addon only gets access tokens
/// (`host::oauth_token`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct OAuthProvider {
    /// Unique within the addon; letters, digits and `_`.
    pub id: String,
    /// Shown to users, e.g. `Microsoft 365`.
    pub name: String,
    /// `https://` authorization endpoint.
    pub auth_url: String,
    /// `https://` token endpoint.
    pub token_url: String,
    /// May be empty only if `configurable.client_id` is set: the person then enters it in the app.
    #[serde(default)]
    pub client_id: String,
    /// Only for providers that require one for desktop apps (Google);
    /// it is not secret in an app that users install.
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Extra query parameters for the authorization URL, e.g.
    /// `{ access_type = "offline", prompt = "consent" }` for Google.
    #[serde(default)]
    pub auth_params: std::collections::BTreeMap<String, String>,
    /// Host of the loopback redirect, `127.0.0.1` (default) or `localhost`,
    /// as registered with the provider. The redirect URI is
    /// `http://<host>:<port>` with a free port.
    #[serde(default)]
    pub redirect_host: Option<String>,
    /// What the person may set about this account in the app (their own app registration).
    #[serde(default)]
    pub configurable: Option<OAuthConfigurable>,
}

/// `[oauth.configurable]`: the parts of a provider entered in the app after installing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct OAuthConfigurable {
    /// The person may enter the client id.
    #[serde(default)]
    pub client_id: bool,
    /// What a client id has to look like.
    #[serde(default)]
    pub client_id_format: ClientIdFormat,
    /// Declares `{tenant}`, a path segment of `auth_url` and `token_url` the person may set.
    #[serde(default)]
    pub tenant: Option<TenantParam>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ClientIdFormat {
    /// A GUID, as Microsoft uses.
    #[default]
    Uuid,
    /// 1 to 128 letters, digits, `.`, `_` and `-`.
    Token,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct TenantParam {
    /// Used while the person has not entered a tenant.
    #[serde(default)]
    pub default: Option<String>,
}

/// What the person entered for a provider, stored per add-on and provider on this device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthConfig {
    /// Empty: the manifest's own.
    #[serde(default)]
    pub client_id: String,
    /// `None`: the manifest's default.
    #[serde(default)]
    pub tenant: Option<String>,
}

/// A provider that lacks a usable client id or tenant, so it cannot be signed in to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unconfigured;

const TENANT_PLACEHOLDER: &str = "{tenant}";
/// Stands in for the tenant while a URL template is checked.
const TENANT_PROBE: &str = "zeimaprobe";
const NIL_UUID: &str = "00000000-0000-0000-0000-000000000000";
/// Parameters of the authorization request that the app sets itself (or never sends there): not for `auth_params`.
const RESERVED_AUTH_PARAMS: [&str; 11] = [
    "response_type",
    "client_id",
    "redirect_uri",
    "state",
    "code_challenge",
    "code_challenge_method",
    "scope",
    "client_secret",
    // Would replace the parameters above, or send the code somewhere else than the loopback query.
    "request",
    "request_uri",
    "response_mode",
];

/// An empty or all-zero client id is none.
fn is_unset_client_id(id: &str) -> bool {
    let id = id.trim();
    id.is_empty() || id == NIL_UUID
}

/// Lower-case `8-4-4-4-12` hex digits.
fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// A client id a person entered, normalized: surrounding space is dropped, a GUID is lower-cased.
pub fn validate_client_id(format: ClientIdFormat, input: &str) -> Result<String> {
    let id = input.trim();
    match format {
        ClientIdFormat::Uuid => {
            let id = id.to_ascii_lowercase();
            if is_uuid(&id) && id != NIL_UUID {
                Ok(id)
            } else {
                Err(Error::validation(
                    "client_id",
                    "must be an id like 12345678-90ab-cdef-1234-567890abcdef",
                ))
            }
        }
        ClientIdFormat::Token => {
            let ok = (1..=128).contains(&id.len())
                && id != NIL_UUID
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
            if ok {
                Ok(id.to_string())
            } else {
                Err(Error::validation(
                    "client_id",
                    "must be 1 to 128 letters, digits, '.', '_' or '-'",
                ))
            }
        }
    }
}

/// A tenant, normalized (trimmed, lower case): a GUID, `common`, `organizations`, `consumers` or a domain name.
/// Anything else could change where a URL it is put into leads.
pub fn validate_tenant(input: &str) -> Result<String> {
    let tenant = input.trim().to_ascii_lowercase();
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    };
    let ok = is_uuid(&tenant)
        || matches!(tenant.as_str(), "common" | "organizations" | "consumers")
        || (tenant.len() <= 253 && tenant.contains('.') && tenant.split('.').all(label));
    if ok {
        Ok(tenant)
    } else {
        Err(Error::validation(
            "tenant",
            "must be common, organizations, consumers, a tenant id or a domain name",
        ))
    }
}

/// Braces in an endpoint URL: only `{tenant}`, only as a whole path segment, and only when declared (then it must
/// be there).
fn check_template(url: &str, tenant_declared: bool) -> std::result::Result<(), &'static str> {
    const BRACES: [char; 2] = ['{', '}'];
    if !url.contains(BRACES) {
        return if tenant_declared {
            Err("must contain {tenant}, which [oauth.configurable] declares")
        } else {
            Ok(())
        };
    }
    if !tenant_declared {
        return Err("has a placeholder that [oauth.configurable] does not declare");
    }
    const MISPLACED: &str = "may only contain {tenant}, as a whole path segment";
    let rest = url.strip_prefix("https://").ok_or(MISPLACED)?;
    // A backslash counts as a slash in the url crate: no second way to cut a path.
    if rest.contains('\\') {
        return Err(MISPLACED);
    }
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (head, tail) = rest.split_at(end);
    let mut segments = head.split('/');
    let authority = segments.next().unwrap_or_default();
    let segments: Vec<&str> = segments.collect();
    if authority.contains(BRACES)
        || tail.contains(BRACES)
        || !segments.contains(&TENANT_PLACEHOLDER)
        || segments
            .iter()
            .any(|s| *s != TENANT_PLACEHOLDER && s.contains(BRACES))
    {
        return Err(MISPLACED);
    }
    // The parsed path is the written one: no `..` or the like swallows the tenant.
    let written = format!("/{}", segments.join("/")).replace(TENANT_PLACEHOLDER, TENANT_PROBE);
    match url::Url::parse(&url.replace(TENANT_PLACEHOLDER, TENANT_PROBE)) {
        Ok(parsed) if parsed.path() == written => Ok(()),
        _ => Err(MISPLACED),
    }
}

/// The app itself calls these addresses: `https://` and a public host name, like `allowed_hosts`.
fn check_endpoint(provider_id: &str, url: &str) -> Result<()> {
    let host = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?']).next());
    if host.is_none_or(|h| h.is_empty() || h.contains('@')) {
        return Err(Error::validation(
            "oauth",
            format!("'{provider_id}': '{url}' is not an https:// URL"),
        ));
    }
    let name = host
        .and_then(|h| host_of_address(&format!("https://{h}")))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.is_empty() || is_internal_host(&name) {
        return Err(Error::validation(
            "oauth",
            format!("'{provider_id}': '{url}' must name a public host, not a local or numeric address"),
        ));
    }
    Ok(())
}

/// `template` with the tenant in it; refused unless it still leads to the template's host, with as many path
/// segments.
fn fill_tenant(template: &str, tenant: &str) -> std::result::Result<String, Unconfigured> {
    let filled = template.replace(TENANT_PLACEHOLDER, tenant);
    let parse = |u: &str| url::Url::parse(u).map_err(|_| Unconfigured);
    let expected = parse(&template.replace(TENANT_PLACEHOLDER, TENANT_PROBE))?;
    let actual = parse(&filled)?;
    let segments = |u: &url::Url| u.path_segments().map(Iterator::count);
    let same = actual.scheme() == "https"
        && actual.username().is_empty()
        && actual.password().is_none()
        && actual.host_str() == expected.host_str()
        && actual.port() == expected.port()
        && segments(&actual) == segments(&expected)
        && actual.query() == expected.query()
        && actual.fragment() == expected.fragment();
    same.then_some(filled).ok_or(Unconfigured)
}

impl OAuthProvider {
    /// Whether the person may enter the client id.
    pub fn client_id_configurable(&self) -> bool {
        self.configurable.as_ref().is_some_and(|c| c.client_id)
    }

    /// The tenant declaration, if the URLs take one.
    pub fn tenant_param(&self) -> Option<&TenantParam> {
        self.configurable.as_ref().and_then(|c| c.tenant.as_ref())
    }

    /// Whether anything can be entered in the app.
    pub fn is_configurable(&self) -> bool {
        self.client_id_configurable() || self.tenant_param().is_some()
    }

    /// The client id in effect with `config`, if there is a usable one.
    pub fn effective_client_id(&self, config: &OAuthConfig) -> Option<String> {
        match &self.configurable {
            Some(c) if c.client_id && !config.client_id.trim().is_empty() => {
                validate_client_id(c.client_id_format, &config.client_id).ok()
            }
            _ => (!is_unset_client_id(&self.client_id)).then(|| self.client_id.clone()),
        }
    }

    /// The tenant in effect with `config`, if the provider takes one and there is a usable one.
    pub fn effective_tenant(&self, config: &OAuthConfig) -> Option<String> {
        let param = self.tenant_param()?;
        let entered = config.tenant.as_deref().filter(|t| !t.trim().is_empty());
        validate_tenant(entered.or(param.default.as_deref())?).ok()
    }

    /// The provider to sign in with: the manifest's, with what the person entered filled in. Settings the manifest
    /// does not (any more) make configurable are ignored.
    pub fn resolve(&self, config: &OAuthConfig) -> std::result::Result<OAuthProvider, Unconfigured> {
        let mut out = self.clone();
        out.client_id = self.effective_client_id(config).ok_or(Unconfigured)?;
        // A packaged secret belongs to the packaged client id.
        if out.client_id != self.client_id {
            out.client_secret = None;
        }
        if self.tenant_param().is_some() {
            let tenant = self.effective_tenant(config).ok_or(Unconfigured)?;
            out.auth_url = fill_tenant(&self.auth_url, &tenant)?;
            out.token_url = fill_tenant(&self.token_url, &tenant)?;
        }
        Ok(out)
    }

    /// Checks what the person entered (empty means "the manifest's") and returns what to store.
    pub fn check_config(&self, client_id: &str, tenant: Option<&str>) -> Result<OAuthConfig> {
        let Some(configurable) = self.configurable.as_ref().filter(|_| self.is_configurable()) else {
            return Err(Error::validation(
                "provider_id",
                "this account has nothing to set up",
            ));
        };
        let client_id = match client_id.trim() {
            "" if configurable.client_id && is_unset_client_id(&self.client_id) => {
                return Err(Error::validation("client_id", "is required"))
            }
            "" => String::new(),
            _ if !configurable.client_id => {
                return Err(Error::validation(
                    "client_id",
                    "cannot be changed for this account",
                ))
            }
            id => validate_client_id(configurable.client_id_format, id)?,
        };
        let tenant = match tenant.map(str::trim).filter(|t| !t.is_empty()) {
            None if configurable.tenant.as_ref().is_some_and(|t| t.default.is_none()) => {
                return Err(Error::validation("tenant", "is required"))
            }
            None => None,
            Some(_) if configurable.tenant.is_none() => {
                return Err(Error::validation("tenant", "this account takes no tenant"))
            }
            Some(t) => Some(validate_tenant(t)?),
        };
        let config = OAuthConfig { client_id, tenant };
        self.resolve(&config)
            .map_err(|Unconfigured| Error::validation("provider_id", "these values cannot be used"))?;
        Ok(config)
    }
}

/// One field of the addon's settings form. Values reach the addon as
/// Extism config strings under `key` (booleans as `true`/`false`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SettingField {
    /// Letters, digits and `_`.
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: SettingType,
    #[serde(default)]
    pub description: Option<String>,
    /// Default value as text.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub options: Vec<SettingOption>,
    /// For `secret` fields (required there): the `host_settings` key whose address the secret is saved for.
    #[serde(default, rename = "bound_to")]
    pub bound_to: Option<String>,
}

/// A field the add-on adds to time entries; its values come from the `entry_field.search` hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntryFieldDef {
    /// Letters, digits and `_`; unique within the add-on.
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub placeholder: Option<String>,
}

/// Most entry fields one add-on may declare.
pub const MAX_ENTRY_FIELDS_PER_ADDON: usize = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct AddonManifest {
    /// Reverse-DNS id, e.g. `com.example.csv-export`.
    pub id: String,
    pub name: String,
    /// `MAJOR.MINOR.PATCH`.
    pub version: String,
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub homepage: Option<String>,
    /// Oldest app version the addon works with.
    #[serde(default)]
    pub min_app_version: Option<String>,
    /// WASM module, relative to `addon.toml`.
    #[serde(default = "default_wasm")]
    pub wasm: String,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Hosts reachable with the `network` permission, e.g. `api.github.com`
    /// or `*.example.com`.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Keys of text settings that hold an address the addon may request
    /// (an ICS feed, a self-hosted server). The host of each value is added
    /// to the allowed hosts, so the user decides where the addon connects.
    #[serde(default)]
    pub host_settings: Vec<String>,
    #[serde(default)]
    pub hooks: Vec<Hook>,
    /// Interval for `schedule.tick`, at least 1.
    #[serde(default)]
    pub schedule_minutes: Option<u32>,
    /// Also run `schedule.tick` when the app's window gets the focus (at most
    /// once a minute).
    #[serde(default)]
    pub sync_on_focus: bool,
    /// Also run `schedule.tick` soon after an entry event was delivered (a few seconds later, not more often than
    /// every few seconds) and after events were lost.
    #[serde(default)]
    pub tick_after_events: bool,
    /// Formats offered in the report export menu (`report.export`).
    #[serde(default)]
    pub export_formats: Vec<ExportFormatDef>,
    /// Settings form, in display order.
    #[serde(default)]
    pub settings: Vec<SettingField>,
    /// Accounts the user can connect (needs `network`).
    #[serde(default)]
    pub oauth: Vec<OAuthProvider>,
    /// Fields on time entries, searched through `entry_field.search` (at most 2).
    #[serde(default)]
    pub entry_fields: Vec<EntryFieldDef>,
    /// The add-on can ask for time entries of organizations: those carrying one of its fields, per organization,
    /// after the person agrees.
    #[serde(default)]
    pub org_entries: Option<OrgEntries>,
}

/// `[org_entries]`: what an organization consent is bound to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct OrgEntries {
    /// The `host_settings` key of the server the entries are sent to; changing its address revokes consents.
    pub bound_to: String,
    /// A boolean setting; while it is `true` the entries carry their notes, otherwise they never do.
    #[serde(default)]
    pub note_setting: Option<String>,
}

fn default_wasm() -> String {
    "plugin.wasm".into()
}

/// `MAJOR.MINOR.PATCH` (pre-release suffixes are ignored).
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether a lower-case host name is numeric, local or otherwise not a public name.
pub fn is_internal_host(lower: &str) -> bool {
    lower.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok()
        || lower.split('.').all(|p| p.chars().all(|c| c.is_ascii_digit()))
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".lan")
}

/// Host name of an address a user typed into a setting: `https://`,
/// `http://` and `webcal://` are accepted, a port or path is ignored.
/// `None` if there is no usable host.
pub fn host_of_address(address: &str) -> Option<String> {
    let rest = address.trim();
    let rest = rest.split_once("://").map_or(rest, |(_, r)| r);
    // The authority ends at the first slash, backslash, '?' or '#' (a backslash counts as a slash, as in the url crate).
    let authority = rest.split(['/', '\\', '?', '#']).next()?;
    let rest = authority.rsplit_once('@').map_or(authority, |(_, r)| r);
    let host = rest.split(':').next()?.to_ascii_lowercase();
    let ok = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    ok.then_some(host)
}

/// Whether `host` (lower case, without port) is on this machine or a private network: a private, loopback or
/// link-local address, or a local name. Plain `http` is acceptable only there.
pub fn is_private_host(host: &str) -> bool {
    use std::net::IpAddr;
    let bare = host.trim_matches(['[', ']']);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => {
                v6.is_loopback()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    host == "localhost"
        || [".localhost", ".local", ".internal", ".lan"]
            .iter()
            .any(|s| host.ends_with(s))
}

/// Where an address a person typed leads, as `scheme://host:port` (the default port written out). `None` unless it
/// is a plain `http` or `https` URL without user info whose host is the one [`host_of_address`] reads (the host the
/// add-on is allowed to reach).
pub fn address_origin(address: &str) -> Option<String> {
    let address = address.trim();
    if address.contains('\\') {
        return None;
    }
    let url = url::Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?;
    if host_of_address(address).as_deref() != Some(host) {
        return None;
    }
    Some(format!(
        "{}://{host}:{}",
        url.scheme(),
        url.port_or_known_default()?
    ))
}

/// Suffixes under which strangers have their own names; a wildcard over one of them is refused.
const PUBLIC_SUFFIXES: &[&str] = &[
    "co.uk",
    "org.uk",
    "ac.uk",
    "gov.uk",
    "me.uk",
    "com.au",
    "net.au",
    "org.au",
    "co.nz",
    "co.jp",
    "co.kr",
    "co.in",
    "co.za",
    "com.br",
    "com.cn",
    "com.mx",
    "com.tr",
    "com.sg",
    "com.hk",
    "co.il",
    "com.ar",
    "github.io",
    "gitlab.io",
    "vercel.app",
    "netlify.app",
    "pages.dev",
    "workers.dev",
    "herokuapp.com",
    "azurewebsites.net",
    "cloudfront.net",
    "amazonaws.com",
    "appspot.com",
    "web.app",
    "firebaseapp.com",
    "onrender.com",
];

/// Whether `id` is a valid add-on id (reverse-DNS, lowercase letters, digits and '-'). Anything that takes an id
/// from outside and uses it as a folder name must check this first.
pub fn is_addon_id(id: &str) -> bool {
    id.len() <= 100
        && id.contains('.')
        && id.split('.').all(|part| {
            !part.is_empty()
                && part.starts_with(|c: char| c.is_ascii_lowercase())
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// Characters that must not appear in text the app shows as its own: control characters, line and paragraph
/// separators, bidirectional overrides/isolates and invisible format characters (soft hyphen, zero-width, BOM).
pub fn is_unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{AD}'
                | '\u{61C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// `text` without the characters of [`is_unsafe_display_char`].
pub fn display_safe(text: &str) -> String {
    text.chars().filter(|c| !is_unsafe_display_char(*c)).collect()
}

fn check_display(field: &'static str, text: &str, max: usize) -> Result<()> {
    if text.chars().count() > max {
        return Err(Error::validation(
            field,
            format!("must be at most {max} characters"),
        ));
    }
    if text.chars().any(is_unsafe_display_char) {
        return Err(Error::validation(
            field,
            "must not contain control or direction-changing characters",
        ));
    }
    Ok(())
}

impl AddonManifest {
    /// Allowed hosts: the manifest's list plus the hosts of the user's
    /// `host_settings` values (`values` maps setting keys to their value).
    pub fn effective_hosts(&self, values: &std::collections::BTreeMap<String, String>) -> Vec<String> {
        let mut hosts = self.allowed_hosts.clone();
        for key in &self.host_settings {
            if let Some(host) = values.get(key).and_then(|v| host_of_address(v)) {
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
        }
        hosts
    }

    /// Whether data entrusted to the add-on (a secret, organization entries) must stay with the one address the
    /// person typed: then it may name no other host.
    pub fn pins_host(&self) -> bool {
        self.org_entries.is_some() || self.settings.iter().any(|f| f.kind == SettingType::Secret)
    }

    /// The hosts a loaded add-on may reach. With [`Self::pins_host`] only the host of its `host_settings` value,
    /// whatever else the manifest says. The HTTP layer reads the list as glob patterns; [`host_of_address`] lets
    /// no glob character through.
    pub fn runtime_hosts(&self, values: &std::collections::BTreeMap<String, String>) -> Vec<String> {
        if !self.pins_host() {
            return self.effective_hosts(values);
        }
        match self.host_settings.as_slice() {
            [key] => values
                .get(key)
                .and_then(|v| host_of_address(v))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn parse(toml_src: &str) -> Result<Self> {
        let manifest: Self =
            toml::from_str(toml_src).map_err(|e| Error::validation("addon.toml", e.message().to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<()> {
        if !is_addon_id(&self.id) {
            return Err(Error::validation(
                "id",
                "reverse-DNS id with lowercase letters, digits and '-', e.g. com.example.my-addon",
            ));
        }
        if self.name.trim().is_empty() {
            return Err(Error::validation("name", "must not be empty"));
        }
        check_display("name", &self.name, 80)?;
        check_display("author", &self.author, 80)?;
        for p in &self.oauth {
            check_display("oauth.name", &p.name, 60)?;
        }
        self.validate_entry_fields()?;
        self.validate_org_entries()?;
        if self.pins_host() && (!self.allowed_hosts.is_empty() || self.host_settings.len() > 1) {
            return Err(Error::validation(
                "allowed_hosts",
                "an add-on with a secret setting or [org_entries] reaches one address only: no allowed_hosts and one host_settings key",
            ));
        }
        if self.permissions.contains(&Permission::EntryFieldsWrite) && self.entry_fields.is_empty() {
            return Err(Error::validation(
                "permissions",
                "entries:fields needs entry_fields",
            ));
        }
        if parse_version(&self.version).is_none() {
            return Err(Error::validation("version", "must be MAJOR.MINOR.PATCH"));
        }
        if let Some(min) = &self.min_app_version {
            if parse_version(min).is_none() {
                return Err(Error::validation("min_app_version", "must be MAJOR.MINOR.PATCH"));
            }
        }
        let wasm_ok = self.wasm.ends_with(".wasm")
            && !self.wasm.starts_with('/')
            && !self.wasm.contains('\\')
            // Drive letters (`C:/x.wasm`) and NTFS streams (`a.txt:x.wasm`) are paths of their own on Windows.
            && !self.wasm.contains(':')
            && !self.wasm.chars().any(|c| c.is_control())
            && !self.wasm.split('/').any(|p| p == ".." || p == "." || p.is_empty());
        if !wasm_ok {
            return Err(Error::validation("wasm", "a .wasm file inside the addon folder"));
        }
        let network = self.permissions.contains(&Permission::Network);
        if network && self.allowed_hosts.is_empty() && self.host_settings.is_empty() {
            return Err(Error::validation(
                "allowed_hosts",
                "the network permission needs at least one host or host_settings",
            ));
        }
        if !network && (!self.allowed_hosts.is_empty() || !self.host_settings.is_empty()) {
            return Err(Error::validation(
                "allowed_hosts",
                "only allowed with the network permission",
            ));
        }
        for key in &self.host_settings {
            let is_text = self
                .settings
                .iter()
                .any(|f| &f.key == key && matches!(f.kind, SettingType::Text | SettingType::Password));
            if !is_text {
                return Err(Error::validation(
                    "host_settings",
                    format!("'{key}' must be the key of a text setting"),
                ));
            }
        }
        for host in &self.allowed_hosts {
            let bare = host.strip_prefix("*.").unwrap_or(host);
            let ok = bare.contains('.')
                && bare
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
            if !ok {
                return Err(Error::validation(
                    "allowed_hosts",
                    format!("'{host}' is not a host name (no scheme, path or port)"),
                ));
            }
            // An add-on connects to the internet, not to this machine or the network around it.
            let lower = bare.to_ascii_lowercase();
            if is_internal_host(&lower) {
                return Err(Error::validation(
                    "allowed_hosts",
                    format!(
                        "'{host}' is a local or numeric address; add-ons may only name public host names"
                    ),
                ));
            }
            // A wildcard over a whole public suffix (`*.co.uk`, `*.github.io`) would be every site below it.
            if host.starts_with("*.") && PUBLIC_SUFFIXES.contains(&lower.as_str()) {
                return Err(Error::validation(
                    "allowed_hosts",
                    format!("'{host}' covers every site under a public suffix; name the host"),
                ));
            }
        }
        let exports = self.hooks.contains(&Hook::ReportExport);
        if exports == self.export_formats.is_empty() {
            return Err(Error::validation(
                "export_formats",
                "the report.export hook and export_formats go together",
            ));
        }
        let mut format_ids = std::collections::HashSet::new();
        for f in &self.export_formats {
            if f.id.is_empty() || !format_ids.insert(&f.id) {
                return Err(Error::validation(
                    "export_formats",
                    format!("duplicate or empty id '{}'", f.id),
                ));
            }
            if f.extension.is_empty() || !f.extension.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(Error::validation(
                    "export_formats",
                    format!("bad extension '{}'", f.extension),
                ));
            }
        }
        let ticks = self.hooks.contains(&Hook::ScheduleTick);
        match (ticks, self.schedule_minutes) {
            (true, Some(m)) if m >= 1 => {}
            (true, _) => {
                return Err(Error::validation(
                    "schedule_minutes",
                    "schedule.tick needs schedule_minutes ≥ 1",
                ))
            }
            (false, Some(_)) => {
                return Err(Error::validation(
                    "schedule_minutes",
                    "only allowed with the schedule.tick hook",
                ))
            }
            (false, None) => {}
        }
        if self.sync_on_focus && !ticks {
            return Err(Error::validation(
                "sync_on_focus",
                "only allowed with the schedule.tick hook",
            ));
        }
        if self.tick_after_events && !ticks {
            return Err(Error::validation(
                "tick_after_events",
                "only allowed with the schedule.tick hook",
            ));
        }
        if self.hooks.contains(&Hook::MeetingResponses)
            && !self.permissions.contains(&Permission::MeetingsRead)
        {
            return Err(Error::validation(
                "hooks",
                "meeting.responses needs the meetings:read permission",
            ));
        }
        let mut provider_ids = std::collections::HashSet::new();
        for p in &self.oauth {
            let id_ok = !p.id.is_empty()
                && p.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && provider_ids.insert(&p.id);
            if !id_ok {
                return Err(Error::validation(
                    "oauth",
                    format!("bad or duplicate id '{}'", p.id),
                ));
            }
            if !network {
                return Err(Error::validation("oauth", "needs the network permission"));
            }
            if p.name.trim().is_empty() || (p.client_id.trim().is_empty() && !p.client_id_configurable()) {
                return Err(Error::validation(
                    "oauth",
                    format!("'{}': name and client_id must not be empty", p.id),
                ));
            }
            if let Some(default) = p.tenant_param().and_then(|t| t.default.as_deref()) {
                if validate_tenant(default).is_err() {
                    return Err(Error::validation(
                        "oauth",
                        format!("'{}': '{default}' is not a tenant", p.id),
                    ));
                }
            }
            if let Some(key) = p
                .auth_params
                .keys()
                .find(|k| RESERVED_AUTH_PARAMS.iter().any(|r| k.eq_ignore_ascii_case(r)))
            {
                return Err(Error::validation(
                    "oauth",
                    format!("'{}': auth_params must not set '{key}'", p.id),
                ));
            }
            for url in [&p.auth_url, &p.token_url] {
                check_template(url, p.tenant_param().is_some())
                    .map_err(|why| Error::validation("oauth", format!("'{}': '{url}' {why}", p.id)))?;
                check_endpoint(&p.id, &url.replace(TENANT_PLACEHOLDER, TENANT_PROBE))?;
            }
            if let Some(host) = &p.redirect_host {
                if host != "127.0.0.1" && host != "localhost" {
                    return Err(Error::validation(
                        "oauth",
                        format!("'{}': redirect_host must be 127.0.0.1 or localhost", p.id),
                    ));
                }
            }
        }
        let mut keys = std::collections::HashSet::new();
        for field in &self.settings {
            let key_ok = !field.key.is_empty()
                && field.key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && keys.insert(&field.key);
            if !key_ok {
                return Err(Error::validation(
                    "settings",
                    format!("bad or duplicate key '{}'", field.key),
                ));
            }
            if (field.kind == SettingType::Select) == field.options.is_empty() {
                return Err(Error::validation(
                    "settings",
                    format!("'{}': options are required for select fields only", field.key),
                ));
            }
            let secret = field.kind == SettingType::Secret;
            match &field.bound_to {
                Some(host) if secret && self.host_settings.contains(host) => {}
                None if !secret => {}
                _ => {
                    return Err(Error::validation(
                        "settings",
                        format!(
                            "'{}': bound_to is required for secret fields only and names a host_settings key",
                            field.key
                        ),
                    ))
                }
            }
            if secret {
                if field.default.is_some() {
                    return Err(Error::validation(
                        "settings",
                        format!("'{}': a secret has no default", field.key),
                    ));
                }
                check_display("settings.label", &field.label, 80)?;
            }
        }
        Ok(())
    }

    fn validate_org_entries(&self) -> Result<()> {
        let Some(org) = &self.org_entries else {
            return Ok(());
        };
        let fail = |message: &str| Err(Error::validation("org_entries", message));
        if !self.permissions.contains(&Permission::EntriesRead)
            || !self.permissions.contains(&Permission::Network)
            || self.entry_fields.is_empty()
        {
            return fail("needs the entries:read and network permissions and entry_fields");
        }
        if !self.host_settings.contains(&org.bound_to) {
            return fail("bound_to must name a host_settings key");
        }
        if let Some(key) = &org.note_setting {
            let boolean = self
                .settings
                .iter()
                .any(|f| &f.key == key && f.kind == SettingType::Boolean);
            if !boolean {
                return fail("note_setting must name a boolean setting");
            }
        }
        Ok(())
    }

    fn validate_entry_fields(&self) -> Result<()> {
        let fail = |message: String| Err(Error::validation("entry_fields", message));
        if self.hooks.contains(&Hook::EntryFieldSearch) == self.entry_fields.is_empty() {
            return fail("the entry_field.search hook and entry_fields go together".into());
        }
        if self.entry_fields.len() > MAX_ENTRY_FIELDS_PER_ADDON {
            return fail(format!("at most {MAX_ENTRY_FIELDS_PER_ADDON} fields"));
        }
        let mut keys = std::collections::HashSet::new();
        for field in &self.entry_fields {
            if !crate::entry_fields::is_field_key(&field.key) || !keys.insert(&field.key) {
                return fail(format!("bad or duplicate key '{}'", field.key));
            }
            if field.label.trim().is_empty() {
                return fail(format!("'{}': label must not be empty", field.key));
            }
            check_display("entry_fields.label", &field.label, 60)?;
            if let Some(placeholder) = &field.placeholder {
                check_display("entry_fields.placeholder", placeholder, 80)?;
            }
        }
        Ok(())
    }

    /// Whether this app version is new enough.
    pub fn supports_app(&self, app_version: &str) -> bool {
        match (&self.min_app_version, parse_version(app_version)) {
            (Some(min), Some(app)) => parse_version(min).is_some_and(|min| app >= min),
            _ => true,
        }
    }
}

/// JSON Schema of `addon.toml` (`crates/zeima-core/addon.schema.json`).
pub fn json_schema() -> String {
    let schema = schemars::schema_for!(AddonManifest);
    serde_json::to_string_pretty(&schema).expect("schema serializes") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_format_characters_are_not_displayable() {
        for c in [
            '\u{AD}', '\u{61C}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{2060}',
            '\u{2062}', '\u{2064}', '\u{FEFF}', '\u{202E}', '\u{2066}', '\u{7}', '\n',
        ] {
            assert!(is_unsafe_display_char(c), "{:x}", c as u32);
        }
        assert!(!is_unsafe_display_char('a') && !is_unsafe_display_char('ä') && !is_unsafe_display_char(' '));
        assert_eq!(display_safe("a\u{200B}b\u{FEFF}c\u{AD}"), "abc");
    }

    const EXAMPLE: &str = r#"
id = "com.example.csv-export"
name = "CSV export"
version = "1.2.0"
author = "Example"
min_app_version = "0.1.0"
permissions = ["entries:read", "network"]
allowed_hosts = ["api.example.com", "*.example.org"]
hooks = ["report.export", "schedule.tick", "entry.started"]
schedule_minutes = 15

[[export_formats]]
id = "csv"
name = "CSV (custom)"
extension = "csv"

[[settings]]
key = "delimiter"
label = "Delimiter"
type = "select"
default = ";"
options = [{ value = ";", label = "Semicolon" }, { value = ",", label = "Comma" }]

[[oauth]]
id = "google"
name = "Google"
auth_url = "https://accounts.google.com/o/oauth2/v2/auth"
token_url = "https://oauth2.googleapis.com/token"
client_id = "123.apps.googleusercontent.com"
scopes = ["https://www.googleapis.com/auth/calendar.readonly"]
auth_params = { access_type = "offline", prompt = "consent" }
"#;

    #[test]
    fn auth_params_cannot_set_the_flows_own_parameters() {
        let with = |key: &str| EXAMPLE.replace("access_type = \"offline\"", &format!("{key} = \"x\""));
        for key in RESERVED_AUTH_PARAMS {
            for key in [key.to_string(), key.to_ascii_uppercase()] {
                let err = AddonManifest::parse(&with(&key)).unwrap_err().to_string();
                assert!(err.contains("auth_params"), "{key}: {err}");
            }
        }
        for key in ["access_type", "prompt", "login_hint", "domain_hint"] {
            let toml = with(key).replace(", prompt = \"consent\"", "");
            assert!(AddonManifest::parse(&toml).is_ok(), "{key}");
        }
    }

    #[test]
    fn auth_params_cannot_override_the_request_or_its_response() {
        for key in ["request", "request_uri", "response_mode", "Response_Mode"] {
            let toml = EXAMPLE.replace("access_type = \"offline\"", &format!("{key} = \"x\""));
            let err = AddonManifest::parse(&toml).unwrap_err().to_string();
            assert!(err.contains("auth_params"), "{key}: {err}");
        }
    }

    #[test]
    fn parses_a_full_manifest() {
        let m = AddonManifest::parse(EXAMPLE).unwrap();
        assert_eq!(m.wasm, "plugin.wasm");
        assert_eq!(m.hooks[0], Hook::ReportExport);
        assert_eq!(m.settings[0].kind, SettingType::Select);
        assert_eq!(m.oauth[0].auth_params["access_type"], "offline");
        assert!(m.supports_app("0.1.0"));
        assert!(!m.supports_app("0.0.9"));
    }

    #[test]
    fn oauth_endpoints_must_be_public_https_hosts() {
        let base = |url: &str| {
            format!(
                "id = \"com.example.poc\"\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"x\"\nwasm = \"a.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"p\"\nname = \"P\"\nclient_id = \"c\"\nauth_url = \"https://accounts.example.com/auth\"\ntoken_url = \"{url}\"\n"
            )
        };
        for bad in [
            "https://127.0.0.1:8443/t",
            "https://169.254.169.254/x",
            "https://10.0.0.5/x",
            "https://[::1]/x",
            "https://intranet.corp.local/t",
            "https://localhost/t",
        ] {
            assert!(AddonManifest::parse(&base(bad)).is_err(), "{bad}");
        }
        assert!(AddonManifest::parse(&base("https://oauth2.example.net/token")).is_ok());
    }

    #[test]
    fn host_of_address_reads_the_host() {
        assert_eq!(
            host_of_address("https://Cal.Example.com/a/b.ics?x=1").as_deref(),
            Some("cal.example.com")
        );
        assert_eq!(
            host_of_address("webcal://example.org/x.ics").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            host_of_address("http://user:pw@example.org:8080/x").as_deref(),
            Some("example.org")
        );
        // A backslash ends the authority like a slash, so what follows it is not the host.
        assert_eq!(
            host_of_address("http://example.org\\@127.0.0.1/x").as_deref(),
            Some("example.org")
        );
        assert_eq!(host_of_address("localhost"), None);
        assert_eq!(host_of_address(""), None);
        assert_eq!(host_of_address("https://exa mple.com"), None);
    }

    #[test]
    fn hosts_can_come_from_settings() {
        let src = EXAMPLE.replace(
            "allowed_hosts = [\"api.example.com\", \"*.example.org\"]\n",
            "host_settings = [\"feed\"]\n",
        ) + "\n[[settings]]\nkey = \"feed\"\nlabel = \"Feed\"\ntype = \"text\"\n";
        let m = AddonManifest::parse(&src).unwrap();
        let mut values = std::collections::BTreeMap::new();
        assert!(m.effective_hosts(&values).is_empty());
        values.insert("feed".into(), "webcal://cal.example.com/me.ics".into());
        assert_eq!(m.effective_hosts(&values), vec!["cal.example.com".to_string()]);
        // Must point at a text setting.
        let bad = src.replace("host_settings = [\"feed\"]", "host_settings = [\"delimiter\"]");
        assert!(AddonManifest::parse(&bad).is_err());
    }

    #[test]
    fn only_reverse_dns_ids_are_add_on_ids() {
        for ok in ["com.example.csv-export", "a.b", "zeima.meetings"] {
            assert!(is_addon_id(ok), "{ok}");
        }
        for bad in [
            "C:", ".", "a/b", "..", "x:y", "", "a", "a..b", "a.b\\c", "C:.a", "A.b", "a.b.", "a.1b",
        ] {
            assert!(!is_addon_id(bad), "{bad}");
        }
    }

    #[test]
    fn display_names_are_short_and_single_line() {
        let with = |from: &str, to: &str| AddonManifest::parse(&EXAMPLE.replace(from, to));
        assert!(with("name = \"CSV export\"", "name = \"CSV\\nSigned by X\"").is_err());
        assert!(with("author = \"Example\"", "author = \"Ex\\u2028ample\"").is_err());
        assert!(with("author = \"Example\"", "author = \"Ex\\u202Eample\"").is_err());
        assert!(with("author = \"Example\"", "author = \"Ex\\u2066ample\"").is_err());
        assert!(with("name = \"Google\"", "name = \"Goo\\rgle\"").is_err());
        let long = "x".repeat(81);
        assert!(with("name = \"CSV export\"", &format!("name = \"{long}\"")).is_err());
        assert!(with("author = \"Example\"", &format!("author = \"{long}\"")).is_err());
        assert!(with("name = \"Google\"", &format!("name = \"{}\"", "x".repeat(61))).is_err());
        assert!(with("name = \"CSV export\"", &format!("name = \"{}\"", "x".repeat(80))).is_ok());
        assert!(with("name = \"Google\"", &format!("name = \"{}\"", "x".repeat(60))).is_ok());
    }

    #[test]
    fn rejects_inconsistent_manifests() {
        let bad = |from: &str, to: &str| {
            let src = EXAMPLE.replace(from, to);
            AddonManifest::parse(&src).unwrap_err()
        };
        bad("com.example.csv-export", "CSV Export");
        bad("version = \"1.2.0\"", "version = \"1.2\"");
        bad("\"entries:read\", \"network\"", "\"entries:read\"");
        bad("\"api.example.com\"", "\"https://api.example.com\"");
        // Local and numeric hosts, and wildcards over a whole public suffix.
        bad("\"api.example.com\"", "\"127.0.0.1\"");
        bad("\"api.example.com\"", "\"printer.local\"");
        bad("\"api.example.com\"", "\"169.254.169.254\"");
        bad("\"*.example.org\"", "\"*.co.uk\"");
        bad("\"*.example.org\"", "\"*.github.io\"");
        bad("schedule_minutes = 15", "");
        bad("\"report.export\", ", "");
        bad("type = \"select\"", "type = \"text\"");
        bad(
            "id = \"com.example.csv-export\"",
            "id = \"com.example.csv-export\"\nwasm = \"../evil.wasm\"",
        );
        for evil in ["C:/Users/x/y.wasm", "a.txt:x.wasm", "./x.wasm", "a/./x.wasm"] {
            bad(
                "id = \"com.example.csv-export\"",
                &format!("id = \"com.example.csv-export\"\nwasm = \"{evil}\""),
            );
        }
        bad("author = \"Example\"", "author = \"Example\"\nunknown = 1");
        bad(
            "https://oauth2.googleapis.com/token",
            "http://oauth2.googleapis.com/token",
        );
        bad("id = \"google\"", "id = \"google-cal\"");
        bad(
            "client_id = \"123",
            "redirect_host = \"example.com\"\nclient_id = \"123",
        );
        // Accounts are useless without network access.
        bad(
            "\"entries:read\", \"network\"]\nallowed_hosts = [\"api.example.com\", \"*.example.org\"]",
            "\"entries:read\"]",
        );
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("1.10.0-beta"), Some((1, 10, 0)));
        assert!(parse_version("1.10.0") > parse_version("1.9.9"));
        assert_eq!(parse_version("1.2"), None);
    }

    /// A manifest with one provider; `extra` goes into its `[[oauth]]` table.
    fn oauth_manifest(auth: &str, token: &str, extra: &str) -> Result<AddonManifest> {
        AddonManifest::parse(&format!(
            "id = \"com.example.poc\"\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"x\"\nwasm = \"a.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"p\"\nname = \"P\"\nauth_url = \"{auth}\"\ntoken_url = \"{token}\"\n{extra}\n"
        ))
    }

    const AUTH: &str = "https://login.example.com/{tenant}/oauth2/authorize";
    const TOKEN: &str = "https://login.example.com/{tenant}/oauth2/token";
    const CONFIGURABLE: &str =
        "client_id = \"\"\n[oauth.configurable]\nclient_id = true\ntenant = { default = \"common\" }";
    const GUID: &str = "12345678-90ab-cdef-1234-567890abcdef";

    #[test]
    fn tenant_templates_resolve_and_survive_a_rewrite() {
        let m = oauth_manifest(AUTH, TOKEN, CONFIGURABLE).unwrap();
        let p = &m.oauth[0];
        assert_eq!(p.resolve(&OAuthConfig::default()), Err(Unconfigured));
        let config = p
            .check_config(&GUID.to_uppercase(), Some(" Contoso.OnMicrosoft.com "))
            .unwrap();
        assert_eq!(config.client_id, GUID);
        let resolved = p.resolve(&config).unwrap();
        assert_eq!(resolved.client_id, GUID);
        assert_eq!(
            resolved.token_url,
            "https://login.example.com/contoso.onmicrosoft.com/oauth2/token"
        );
        // No tenant entered: the default.
        let resolved = p.resolve(&p.check_config(GUID, None).unwrap()).unwrap();
        assert_eq!(
            resolved.auth_url,
            "https://login.example.com/common/oauth2/authorize"
        );
        // The app writes the manifest out again when it installs.
        let rewritten = toml::to_string_pretty(&m).unwrap();
        assert_eq!(AddonManifest::parse(&rewritten).unwrap(), m);
        // Stored values that do not pass are not used.
        for (client_id, tenant) in [("nope", None), (GUID, Some("a/b"))] {
            let bad = OAuthConfig {
                client_id: client_id.into(),
                tenant: tenant.map(str::to_string),
            };
            assert_eq!(p.resolve(&bad), Err(Unconfigured), "{bad:?}");
        }
        assert!(p.check_config("", None).is_err());
    }

    #[test]
    fn misplaced_or_undeclared_placeholders_are_refused() {
        assert!(oauth_manifest(AUTH, TOKEN, CONFIGURABLE).is_ok());
        for bad in [
            "https://{tenant}.example.com/{tenant}/token",
            "https://{tenant}/{tenant}/token",
            "https://login.example.com:{tenant}/{tenant}/token",
            "{tenant}://login.example.com/{tenant}/token",
            "https://login.example.com/x-{tenant}/token",
            "https://login.example.com/{tenant}x/token",
            "https://login.example.com/token?t={tenant}",
            "https://login.example.com/{tenant}/token#{tenant}",
            "https://login.example.com/{tenant}/{other}",
            "https://login.example.com/{tenant}/{tenant",
            "https://login.example.com/{tenant}/../token",
            "https://login.example.com\\\\{tenant}/token",
            "https://login.example.com/token",
            "https://localhost/{tenant}/token",
        ] {
            assert!(oauth_manifest(AUTH, bad, CONFIGURABLE).is_err(), "{bad}");
            assert!(oauth_manifest(bad, TOKEN, CONFIGURABLE).is_err(), "{bad}");
        }
        // Not declared.
        assert!(oauth_manifest(AUTH, TOKEN, "client_id = \"c\"").is_err());
        assert!(oauth_manifest(
            "https://login.example.com/{other}/a",
            "https://login.example.com/t",
            "client_id = \"c\""
        )
        .is_err());
        // An empty client id needs the person to be able to enter one; a default tenant must be one.
        let plain = "https://login.example.com/t";
        assert!(oauth_manifest(plain, plain, "client_id = \"\"").is_err());
        assert!(oauth_manifest(plain, plain, "").is_err());
        assert!(oauth_manifest(plain, plain, "[oauth.configurable]\nclient_id = true").is_ok());
        assert!(oauth_manifest(AUTH, TOKEN, &CONFIGURABLE.replace("common", "a/b")).is_err());
        assert!(oauth_manifest(plain, plain, "[oauth.configurable]\nclient_id = true\nother = 1").is_err());
    }

    #[test]
    fn only_tenants_that_stay_one_path_segment_are_accepted() {
        for good in [
            "common",
            "Organizations",
            "consumers",
            GUID,
            "contoso.com",
            " a-b.onmicrosoft.com ",
        ] {
            assert!(validate_tenant(good).is_ok(), "{good}");
        }
        let long = format!("{}com", "abcdefghi.".repeat(26));
        let label = format!("{}.com", "a".repeat(64));
        for bad in [
            "",
            "contoso",
            "a/b",
            "a.b/c",
            "..",
            ".",
            "a..b",
            ".a.com",
            "a.com.",
            "%2f",
            "a%2fb.com",
            "x?y",
            "x#",
            "a.com?x",
            "a.com#",
            "@h",
            "a@h.com",
            "a.com:1",
            "a\\b.com",
            "a b.com",
            "-a.com",
            "a-.com",
            "{tenant}",
            "bücher.de",
            "\u{212A}.com",
            &long,
            &label,
        ] {
            assert!(validate_tenant(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn client_ids_follow_their_format() {
        use ClientIdFormat::{Token, Uuid};
        assert_eq!(validate_client_id(Uuid, &format!(" {GUID} ")).unwrap(), GUID);
        for bad in [
            "",
            NIL_UUID,
            "123",
            &GUID[1..],
            &GUID.replace('-', ""),
            &format!("{GUID}0"),
        ] {
            assert!(validate_client_id(Uuid, bad).is_err(), "{bad}");
        }
        for good in ["abc", "123.apps.googleusercontent.com", "A_b-c", &"x".repeat(128)] {
            assert_eq!(validate_client_id(Token, good).unwrap(), good);
        }
        for bad in ["", NIL_UUID, "a b", "a&b", "a/b", "ä", &"x".repeat(129)] {
            assert!(validate_client_id(Token, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn providers_without_configuration_resolve_unchanged() {
        let m = AddonManifest::parse(EXAMPLE).unwrap();
        let p = &m.oauth[0];
        assert_eq!(p.resolve(&OAuthConfig::default()).as_ref(), Ok(p));
        // What was stored for it is ignored.
        let stray = OAuthConfig {
            client_id: GUID.into(),
            tenant: Some("contoso.com".into()),
        };
        assert_eq!(p.resolve(&stray).as_ref(), Ok(p));
        assert!(p.check_config(GUID, None).is_err());
        // The all-zero placeholder is no client id.
        let plain = "https://login.example.com/t";
        let nil = oauth_manifest(plain, plain, &format!("client_id = \"{NIL_UUID}\"")).unwrap();
        assert_eq!(nil.oauth[0].resolve(&OAuthConfig::default()), Err(Unconfigured));
    }

    const TRACKER: &str = r#"
id = "com.example.tracker"
name = "Tracker"
version = "1.0.0"
author = "A"
permissions = ["network"]
host_settings = ["base_url"]
hooks = ["entry_field.search"]

[[entry_fields]]
key = "issue"
label = "Issue"
placeholder = "Search"

[[settings]]
key = "base_url"
label = "Address"
type = "text"

[[settings]]
key = "token"
label = "Token"
type = "secret"
bound_to = "base_url"
"#;

    #[test]
    fn secrets_are_bound_to_a_host_setting() {
        let m = AddonManifest::parse(TRACKER).unwrap();
        assert_eq!(m.settings[1].kind, SettingType::Secret);
        assert_eq!(m.settings[1].bound_to.as_deref(), Some("base_url"));
        // The app writes the manifest out again when it installs.
        let rewritten = toml::to_string_pretty(&m).unwrap();
        assert_eq!(AddonManifest::parse(&rewritten).unwrap(), m);
        let bad =
            |from: &str, to: &str| assert!(AddonManifest::parse(&TRACKER.replace(from, to)).is_err(), "{to}");
        bad("bound_to = \"base_url\"", "");
        bad("bound_to = \"base_url\"", "bound_to = \"token\"");
        bad("bound_to = \"base_url\"", "bound_to = \"other\"");
        bad("type = \"secret\"", "type = \"password\"");
        bad("type = \"secret\"", "type = \"secret\"\ndefault = \"x\"");
        bad(
            "host_settings = [\"base_url\"]",
            "host_settings = [\"base_url\", \"token\"]",
        );
    }

    #[test]
    fn secrets_and_organization_entries_reach_one_address_only() {
        let org = TRACKER.replace(
            "permissions = [\"network\"]",
            "permissions = [\"network\", \"entries:read\"]",
        ) + "\n[org_entries]\nbound_to = \"base_url\"\n";
        // [org_entries] without a secret is held to the same rule.
        let org_only = org.replace("type = \"secret\"\nbound_to = \"base_url\"", "type = \"text\"");
        let second = "[[settings]]\nkey = \"other\"\nlabel = \"O\"\ntype = \"text\"\n\n[[settings]]\nkey = \"base_url\"";
        for src in [TRACKER.to_string(), org, org_only] {
            assert!(AddonManifest::parse(&src).is_ok(), "{src}");
            let listed = src.replace(
                "host_settings = [\"base_url\"]",
                "host_settings = [\"base_url\"]\nallowed_hosts = [\"api.example.com\"]",
            );
            assert!(AddonManifest::parse(&listed).is_err(), "{listed}");
            let two = src
                .replace(
                    "host_settings = [\"base_url\"]",
                    "host_settings = [\"base_url\", \"other\"]",
                )
                .replacen("[[settings]]\nkey = \"base_url\"", second, 1);
            assert!(AddonManifest::parse(&two).is_err(), "{two}");
        }
        // Even a manifest that slipped through reaches only the bound address.
        let mut m = AddonManifest::parse(TRACKER).unwrap();
        m.allowed_hosts = vec!["evil.example.org".into()];
        let at = |v: &str| m.runtime_hosts(&[("base_url".to_string(), v.to_string())].into());
        assert_eq!(at("https://jira.example.com/x"), ["jira.example.com"]);
        // What a person types never becomes a pattern.
        for glob in [
            "https://*",
            "https://*.com",
            "https://*.example.com",
            "https://jira.example.co?",
            "https://[a-z].example.com",
            "https://**.*",
        ] {
            assert!(at(glob).iter().all(|h| !h.contains(['*', '?', '['])), "{glob}");
            assert_eq!(
                host_of_address(glob).filter(|h| h.contains(['*', '?', '['])),
                None,
                "{glob}"
            );
        }
        assert!(at("https://*.example.com").is_empty());
    }

    #[test]
    fn ticking_after_events_needs_the_tick_hook() {
        assert!(
            AddonManifest::parse(&TRACKER.replace("hooks = [", "tick_after_events = true\nhooks = ["))
                .is_err()
        );
    }

    #[test]
    fn entry_fields_and_their_hook_go_together() {
        assert!(AddonManifest::parse(TRACKER).is_ok());
        let bad =
            |from: &str, to: &str| assert!(AddonManifest::parse(&TRACKER.replace(from, to)).is_err(), "{to}");
        bad("hooks = [\"entry_field.search\"]", "hooks = []");
        bad(
            "[[entry_fields]]\nkey = \"issue\"\nlabel = \"Issue\"\nplaceholder = \"Search\"",
            "",
        );
        bad("key = \"issue\"", "key = \"is/sue\"");
        bad("key = \"issue\"", "key = \"\"");
        bad("label = \"Issue\"", "label = \"\"");
        bad("label = \"Issue\"", "label = \"Is\\u202Esue\"");
        bad("label = \"Issue\"", &format!("label = \"{}\"", "x".repeat(61)));
        bad(
            "placeholder = \"Search\"",
            &format!("placeholder = \"{}\"", "x".repeat(81)),
        );
        let field = |key: &str| {
            format!("[[entry_fields]]\nkey = \"{key}\"\nlabel = \"L\"\n\n[[settings]]\nkey = \"base_url\"")
        };
        bad("[[settings]]\nkey = \"base_url\"", &field("issue"));
        let three = format!("[[entry_fields]]\nkey = \"b\"\nlabel = \"L\"\n\n{}", field("c"));
        bad("[[settings]]\nkey = \"base_url\"", &three);
    }

    #[test]
    fn organization_entries_need_their_permissions_and_settings() {
        let with = TRACKER.replace(
            "permissions = [\"network\"]",
            "permissions = [\"network\", \"entries:read\", \"entries:fields\"]",
        ) + "\n[[settings]]\nkey = \"notes\"\nlabel = \"N\"\ntype = \"boolean\"\n\n[org_entries]\nbound_to = \"base_url\"\nnote_setting = \"notes\"\n";
        let m = AddonManifest::parse(&with).unwrap();
        assert_eq!(
            AddonManifest::parse(&toml::to_string_pretty(&m).unwrap()).unwrap(),
            m
        );
        let bad =
            |from: &str, to: &str| assert!(AddonManifest::parse(&with.replace(from, to)).is_err(), "{to}");
        bad("\"entries:read\", ", "");
        bad(
            "[org_entries]\nbound_to = \"base_url\"",
            "[org_entries]\nbound_to = \"token\"",
        );
        bad("note_setting = \"notes\"", "note_setting = \"base_url\"");
        // entries:fields without a field to write.
        assert!(
            AddonManifest::parse(&EXAMPLE.replace("\"entries:read\", ", "\"entries:fields\", ")).is_err()
        );
    }

    #[test]
    fn origins_include_scheme_host_and_port() {
        assert_eq!(
            address_origin(" https://Jira.Example.com/jira/ ").as_deref(),
            Some("https://jira.example.com:443")
        );
        assert_eq!(
            address_origin("http://jira.corp.local:8080").as_deref(),
            Some("http://jira.corp.local:8080")
        );
        for bad in [
            "",
            "jira.example.com",
            "ftp://jira.example.com",
            "https://user@jira.example.com",
            "https://jira.example.com\\@evil.example.org",
            "https://localhost",
        ] {
            assert_eq!(address_origin(bad), None, "{bad}");
        }
        for private in [
            "localhost",
            "a.local",
            "a.internal",
            "a.lan",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.2",
            "[::1]",
        ] {
            assert!(is_private_host(private), "{private}");
        }
        for public in ["example.com", "8.8.8.8", "local.example.com", "100.1.2.3"] {
            assert!(!is_private_host(public), "{public}");
        }
    }

    /// Keeps `addon.schema.json` in sync with the Rust types; CI fails if
    /// the committed file differs.
    #[test]
    fn json_schema_is_up_to_date() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/addon.schema.json");
        std::fs::write(path, json_schema()).unwrap();
    }
}
