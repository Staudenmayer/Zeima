//! Issue search against the Jira REST API: `/rest/api/3` with an API token on Cloud, `/rest/api/2` with a
//! personal access token on Data Center. An issue key is looked up directly (`issue/{key}`), anything else goes to
//! the issue picker.

use std::collections::BTreeMap;
use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeima_addon_sdk::{FieldOption, FieldValue, Suggestion};

/// The manifest's entry field.
pub const FIELD: &str = "issue";
/// Storage key of the search cache.
pub const CACHE_KEY: &str = "cache";
/// Most searches remembered.
pub const CACHE_ENTRIES: usize = 50;
/// Most results of one search.
pub const MAX_RESULTS: usize = 20;
/// Most quick-switch suggestions.
pub const MAX_SUGGESTIONS: usize = 8;
/// The quick switch asks while the person types: shorter words are not sent.
pub const MIN_SUGGEST_CHARS: usize = 3;
const MAX_QUERY_CHARS: usize = 200;
const MAX_LABEL_CHARS: usize = 200;
/// Longest value the app keeps.
const MAX_KEY_CHARS: usize = 64;

/// What the search needs from the app.
pub trait Env {
    /// `GET url` with the `Authorization` header: status and body.
    fn get(&mut self, url: &str, authorization: &str) -> Result<(u16, String), String>;
    /// The saved token, if there is one for the current address.
    fn token(&mut self) -> Result<Option<String>, String>;
    fn cache_get(&mut self) -> Option<String>;
    fn cache_set(&mut self, value: &str);
}

/// The settings form.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub base_url: String,
    /// `auto`, `cloud` or `datacenter`.
    pub deployment: String,
    /// Cloud only.
    pub email: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deployment {
    Cloud,
    DataCenter,
}

/// Why a search failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Jira refused the token (401 or 403).
    Refused(u16, Deployment),
    Status(u16),
    Unreachable(String),
    Unexpected,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(status, Deployment::Cloud) => write!(
                f,
                "Jira refused the sign-in ({status}). Check the account email and the API token in the add-on settings."
            ),
            Self::Refused(status, Deployment::DataCenter) => write!(
                f,
                "Jira refused the sign-in ({status}). Check the personal access token in the add-on settings."
            ),
            Self::Status(status) => write!(f, "Jira answered with status {status}. Check the Jira address."),
            Self::Unreachable(why) => write!(f, "Jira could not be reached: {why}"),
            Self::Unexpected => write!(f, "The address did not answer like Jira. Check the Jira address."),
        }
    }
}

/// The address without a trailing slash, context path kept; `None` if it is no usable address.
pub fn base_url(input: &str) -> Option<String> {
    let url = input.trim().trim_end_matches('/');
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split('/').next()?;
    let bad = authority.is_empty()
        || authority.contains('@')
        || url.contains(['?', '#', '\\'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control());
    (!bad).then(|| url.to_string())
}

/// What kind of Jira is at `base` (from [`base_url`]).
pub fn deployment(setting: &str, base: &str) -> Deployment {
    match setting {
        "cloud" => Deployment::Cloud,
        "datacenter" => Deployment::DataCenter,
        _ => {
            let host = base
                .split_once("://")
                .and_then(|(_, rest)| rest.split(['/', ':']).next())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if host.ends_with(".atlassian.net") {
                Deployment::Cloud
            } else {
                Deployment::DataCenter
            }
        }
    }
}

/// `query` as an issue key, upper case, if it is one (`[A-Z][A-Z0-9_]+-\d+`).
pub fn issue_key(query: &str) -> Option<String> {
    let (project, number) = query.rsplit_once('-')?;
    let ok = query.len() <= MAX_KEY_CHARS
        && project.len() >= 2
        && project.starts_with(|c: char| c.is_ascii_alphabetic())
        && project.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit());
    ok.then(|| query.to_ascii_uppercase())
}

/// Percent-encodes everything but the unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Where and how to ask.
pub(crate) struct Account {
    pub(crate) base: String,
    pub(crate) kind: Deployment,
    pub(crate) authorization: String,
    /// What cached results belong to.
    pub(crate) scope: String,
}

impl Account {
    /// `{base}/rest/api/{2|3}`.
    pub(crate) fn api(&self) -> String {
        let version = match self.kind {
            Deployment::Cloud => 3,
            Deployment::DataCenter => 2,
        };
        format!("{}/rest/api/{version}", self.base)
    }
}

/// `None` while something is missing: the person has not finished setting up.
pub(crate) fn account(env: &mut impl Env, settings: &Settings) -> Result<Option<Account>, Error> {
    let Some(base) = base_url(&settings.base_url) else {
        return Ok(None);
    };
    let kind = deployment(&settings.deployment, &base);
    let email = settings.email.trim();
    if kind == Deployment::Cloud && email.is_empty() {
        return Ok(None);
    }
    let Some(token) = env.token().map_err(Error::Unreachable)? else {
        return Ok(None);
    };
    let authorization = match kind {
        Deployment::Cloud => format!("Basic {}", STANDARD.encode(format!("{email}:{token}"))),
        Deployment::DataCenter => format!("Bearer {token}"),
    };
    let scope = match kind {
        Deployment::Cloud => format!("cloud {base} {email}"),
        Deployment::DataCenter => format!("datacenter {base}"),
    };
    Ok(Some(Account {
        base,
        kind,
        authorization,
        scope,
    }))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    scope: String,
    /// Searches with their results, oldest first.
    searches: Vec<(String, Vec<(String, String)>)>,
}

/// Text from Jira as one line within the app's limit.
fn line(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    text.trim().chars().take(MAX_LABEL_CHARS).collect()
}

/// The picker's `summary` marks the matches with HTML; used only where there is no `summaryText`.
fn without_tags(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

/// (key, summary) of `GET issue/{key}?fields=summary`.
fn parse_issue(body: &Value) -> Result<Vec<(String, String)>, Error> {
    let key = text(body, "key").ok_or(Error::Unexpected)?;
    let summary = body
        .get("fields")
        .and_then(|f| text(f, "summary"))
        .unwrap_or_default();
    Ok(vec![(key.to_string(), line(summary))])
}

/// (key, summary) of `GET issue/picker`: the issues of all sections, each once.
fn parse_picker(body: &Value) -> Result<Vec<(String, String)>, Error> {
    let sections = body
        .get("sections")
        .and_then(Value::as_array)
        .ok_or(Error::Unexpected)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for issue in sections
        .iter()
        .filter_map(|s| s.get("issues").and_then(Value::as_array))
        .flatten()
    {
        let Some(key) = text(issue, "key") else {
            continue;
        };
        if key.len() > MAX_KEY_CHARS || out.iter().any(|(k, _)| k == key) {
            continue;
        }
        let summary = match text(issue, "summaryText") {
            Some(plain) => plain.to_string(),
            None => without_tags(text(issue, "summary").unwrap_or_default()),
        };
        out.push((key.to_string(), line(&summary)));
        if out.len() == MAX_RESULTS {
            break;
        }
    }
    Ok(out)
}

fn fetch(env: &mut impl Env, account: &Account, query: &str) -> Result<Vec<(String, String)>, Error> {
    let api = account.api();
    let key = issue_key(query);
    let url = match &key {
        Some(key) => format!("{api}/issue/{}?fields=summary", encode(key)),
        None => format!("{api}/issue/picker?query={}&currentJQL=", encode(query)),
    };
    let (status, body) = env
        .get(&url, &account.authorization)
        .map_err(Error::Unreachable)?;
    match status {
        200..=299 => {}
        401 | 403 => return Err(Error::Refused(status, account.kind)),
        // No such issue (or none the person may see).
        404 if key.is_some() => return Ok(Vec::new()),
        _ => return Err(Error::Status(status)),
    }
    let body: Value = serde_json::from_str(&body).map_err(|_| Error::Unexpected)?;
    if key.is_some() {
        parse_issue(&body)
    } else {
        parse_picker(&body)
    }
}

/// (key, summary) for `query`, from the cache or from Jira. Nothing while the add-on is not set up.
fn issues(env: &mut impl Env, settings: &Settings, query: &str) -> Result<Vec<(String, String)>, Error> {
    let query: String = query.trim().chars().take(MAX_QUERY_CHARS).collect();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let Some(account) = account(env, settings)? else {
        return Ok(Vec::new());
    };
    let mut cache: Cache = env
        .cache_get()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    // Another address or account: nothing cached applies.
    if cache.scope != account.scope {
        cache = Cache {
            scope: account.scope.clone(),
            searches: Vec::new(),
        };
    }
    if let Some((_, found)) = cache.searches.iter().find(|(q, _)| *q == query) {
        return Ok(found.clone());
    }
    let found = fetch(env, &account, &query)?;
    cache.searches.push((query, found.clone()));
    let extra = cache.searches.len().saturating_sub(CACHE_ENTRIES);
    cache.searches.drain(..extra);
    if let Ok(text) = serde_json::to_string(&cache) {
        env.cache_set(&text);
    }
    Ok(found)
}

/// The entry field's results.
pub fn search(env: &mut impl Env, settings: &Settings, query: &str) -> Result<Vec<FieldOption>, Error> {
    Ok(issues(env, settings, query)?
        .into_iter()
        .map(|(key, summary)| FieldOption {
            value: key,
            label: summary,
            detail: None,
        })
        .collect())
}

/// Quick-switch options. Only a refused token is reported: other failures would repeat while the person types.
pub fn suggest(env: &mut impl Env, settings: &Settings, query: &str) -> Result<Vec<Suggestion>, Error> {
    if query.trim().chars().count() < MIN_SUGGEST_CHARS {
        return Ok(Vec::new());
    }
    let found = match issues(env, settings, query) {
        Ok(found) => found,
        Err(e @ Error::Refused(..)) => return Err(e),
        Err(_) => Vec::new(),
    };
    Ok(found
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(key, summary)| {
            let value = FieldValue {
                value: key.clone(),
                label: summary.clone(),
                reference: None,
            };
            Suggestion {
                label: key,
                detail: Some(summary.clone()),
                note: summary,
                fields: BTreeMap::from([(FIELD.to_string(), value)]),
                ..Suggestion::default()
            }
        })
        .collect())
}
