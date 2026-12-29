//! The user's Zeima account (SPEC §7): which server to use, sign-in with
//! OpenID Connect (Authorization Code + PKCE in the system browser, loopback
//! redirect; on phones `mobile/sign_in.rs`) and the access token for API calls.
//!
//! The flow is the one addons use for their accounts (`oauth.rs`); the
//! account is filed in the keychain under a fixed pseudo-addon id. The
//! refresh token never leaves the keychain; access tokens live in memory.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, State};
use zeima_core::addon::OAuthProvider;
use zeima_core::Core;

use crate::addons::{Addons, HostServices};
use crate::commands::{CmdError, CmdResult};
use crate::oauth::{self, TokenCache};
use crate::secrets::{entry_name, Keychain, Secrets};
use crate::state::AppState;

/// Keychain namespace and token-cache key of the account.
pub(crate) const ACCOUNT_ID: &str = "zeima-account";
const PROVIDER_ID: &str = "zeima";
const SERVER_KEY: &str = "server_url";
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// `GET {server}/.well-known/zeima-server`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub api_url: String,
    pub issuer: String,
    pub client_id: String,
    #[serde(default)]
    pub api_versions: Vec<u32>,
    /// Oldest app version the server works with (`major.minor.patch`).
    #[serde(default)]
    pub min_client_version: Option<String>,
    /// The client of the phone apps; absent on servers that do not offer them.
    #[serde(default)]
    pub mobile_client_id: Option<String>,
}

/// The parts of `{issuer}/.well-known/openid-configuration` we use.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OidcConfig {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
}

/// API versions this app speaks.
pub const API_VERSION: u32 = 1;

pub(crate) fn http_get(url: &str) -> Result<String, String> {
    let agent = crate::http::agent(HTTP_TIMEOUT);
    let mut response = agent
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("{url} answered {status}"));
    }
    response.body_mut().read_to_string().map_err(|e| e.to_string())
}

/// Whether `http://` may be used for this machine at all. A phone's release build has no development
/// server, and raw sockets are outside Android's cleartext policy, so this is the guard.
pub(crate) fn plain_http_allowed() -> bool {
    cfg!(desktop) || cfg!(debug_assertions)
}

/// Checks and normalizes what the user typed: `https://` (or `http://` for
/// localhost), no trailing slash.
pub fn normalize_server_url(input: &str) -> Result<String, String> {
    normalize_url(input, plain_http_allowed())
}

fn normalize_url(input: &str, http_allowed: bool) -> Result<String, String> {
    let trimmed = input.trim();
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        // This machine has no certificate: a development server speaks plain HTTP.
        let host = trimmed.split(['/', ':']).next().unwrap_or_default();
        let scheme = if http_allowed && matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{trimmed}")
    };
    let url = url::Url::parse(&with_scheme).map_err(|_| "that is not a valid address".to_string())?;
    let host = url.host_str().ok_or("that is not a valid address")?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    if url.scheme() != "https" && !(http_allowed && url.scheme() == "http" && local) {
        return Err("the server address must start with https://".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("the server address must not contain a query or fragment".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// `major.minor.patch` of a version; a pre-release suffix is ignored.
fn version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>());
    Some((it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?))
}

/// Whether this app is at least the version the server requires. An unreadable
/// requirement is not held against the app.
pub fn meets_minimum(app: &str, minimum: &str) -> bool {
    match (version_parts(app), version_parts(minimum)) {
        (Some(a), Some(m)) => a >= m,
        _ => true,
    }
}

/// Finds the issuer and endpoints for a server. Blocks.
pub fn discover(server_url: &str) -> Result<(Discovery, OidcConfig), String> {
    let body = http_get(&format!("{server_url}/.well-known/zeima-server"))
        .map_err(|e| format!("could not reach the server: {e}"))?;
    let discovery: Discovery =
        serde_json::from_str(&body).map_err(|_| "that address is not a Zeima server".to_string())?;
    if !discovery.api_versions.contains(&API_VERSION) {
        return Err("this server needs a newer version of the app".into());
    }
    // Sign-in and API addresses come from the server: they must be https and on its own site.
    crate::trust::check_discovery(server_url, &discovery)?;
    if let Some(minimum) = &discovery.min_client_version {
        if !meets_minimum(env!("CARGO_PKG_VERSION"), minimum) {
            return Err(format!(
                "this server needs Zeima {minimum} or newer; please update the app"
            ));
        }
    }
    let issuer = discovery.issuer.trim_end_matches('/');
    let body = http_get(&format!("{issuer}/.well-known/openid-configuration"))
        .map_err(|e| format!("could not reach the sign-in service: {e}"))?;
    let oidc: OidcConfig =
        serde_json::from_str(&body).map_err(|e| format!("sign-in service configuration: {e}"))?;
    crate::trust::check_oidc(server_url, &discovery.issuer, &oidc)?;
    Ok((discovery, oidc))
}

/// Phones have their own client (its redirect is not the desktop's). Empty when the server offers none,
/// which the sign-in service refuses; `sign_in` says so before that.
fn client_id(discovery: &Discovery, mobile: bool) -> String {
    if mobile {
        discovery.mobile_client_id.clone().unwrap_or_default()
    } else {
        discovery.client_id.clone()
    }
}

/// The OAuth provider for the account.
pub fn provider(discovery: &Discovery, oidc: &OidcConfig) -> OAuthProvider {
    OAuthProvider {
        id: PROVIDER_ID.into(),
        name: "Zeima".into(),
        auth_url: oidc.authorization_endpoint.clone(),
        token_url: oidc.token_endpoint.clone(),
        client_id: client_id(discovery, cfg!(mobile)),
        client_secret: None,
        scopes: ["openid", "profile", "email", "offline_access"]
            .map(String::from)
            .to_vec(),
        auth_params: Default::default(),
        redirect_host: Some("127.0.0.1".into()),
        configurable: None,
    }
}

// --------------------------------------------------------------------------
// The signed-in user
// --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountUser {
    pub id: String,
    pub email: Option<String>,
    pub name: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
    email: Option<String>,
    name: Option<String>,
    preferred_username: Option<String>,
    #[serde(default)]
    groups: Vec<String>,
}

/// The groups a token lists (`/orgs/<org>/roles/…`, `/orgs/<org>/groups/…`).
pub fn groups_from_token(token: &str) -> Vec<String> {
    let claims = token.split('.').nth(1).and_then(|payload| {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload.trim_end_matches('='))
            .ok()?;
        serde_json::from_slice::<Claims>(&bytes).ok()
    });
    claims.map(|c| c.groups).unwrap_or_default()
}

/// Who issued a token (its `iss`), read like [`user_from_token`].
pub fn issuer_from_token(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    claims.get("iss")?.as_str().map(String::from)
}

/// Reads who a token is for. The signature is not checked: the token came
/// straight from the token endpoint over TLS, and the server verifies it on
/// every API call. This is for display only.
pub fn user_from_token(token: &str) -> Option<AccountUser> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: Claims = serde_json::from_slice(&bytes).ok()?;
    Some(AccountUser {
        id: claims.sub,
        email: claims.email,
        name: claims.name.or(claims.preferred_username),
    })
}

/// The account add-ons are bound to: `<issuer origin>|<user id>`. Not the e-mail address (it can be given to
/// someone else), and the issuer because user ids are only unique there. `issuer` is the one the server's discovery
/// named and [`discover`] checked: what a token says about itself is not signed for us, so a token naming another
/// issuer gives no identity. The scheme and host in any case, a default port and a trailing slash do not matter.
pub fn identity_from_token(token: &str, issuer: &str) -> Option<String> {
    let user = user_from_token(token)?.id;
    let trusted = url::Url::parse(issuer).ok()?;
    let claimed = url::Url::parse(&issuer_from_token(token)?).ok()?;
    let origin = trusted.origin();
    if user.is_empty()
        || !origin.is_tuple()
        || claimed.origin() != origin
        || claimed.path().trim_end_matches('/') != trusted.path().trim_end_matches('/')
    {
        return None;
    }
    Some(format!("{}|{user}", origin.ascii_serialization().to_lowercase()))
}

/// A token with the checked issuer of the sign-in it came from.
type Issued<'a> = (&'a str, &'a str);

/// Records who `token` is for as the signed-in account (`None`, or a token of another issuer: nobody).
async fn set_identity(core: &Core, token: Option<Issued<'_>>) -> zeima_core::Result<()> {
    let account = token.and_then(|(token, issuer)| {
        let identity = identity_from_token(token, issuer)?;
        let user = user_from_token(token)?;
        let name = user.email.or(user.name).unwrap_or(user.id);
        Some((identity, name))
    });
    let now = core.addon_identity().await?;
    if now.as_deref() == account.as_ref().map(|a| a.0.as_str()) {
        return Ok(());
    }
    core.set_addon_identity(account.as_ref().map(|(i, n)| (i.as_str(), n.as_str())))
        .await
}

/// For [`oauth::connect`]: records who signed in before the grant is stored, so that it is known before the token can
/// be used for anything. Blocks.
pub(crate) fn identity_before_store(
    core: Arc<Core>,
    lock: Arc<tokio::sync::Mutex<()>>,
    issuer: String,
) -> impl FnOnce(&oauth::TokenResponse) -> Result<(), String> + Send + 'static {
    move |token| {
        tauri::async_runtime::block_on(async {
            let _one_at_a_time = lock.lock().await;
            set_identity(&core, Some((&token.access_token, &issuer))).await
        })
        .map_err(|e| e.to_string())
    }
}

/// [`set_identity`] for what a token request answered, unless the account was signed out since it started
/// (`revocations`, taken before): a late answer must not bring the account back.
async fn record_identity(
    core: &Core,
    lock: &tokio::sync::Mutex<()>,
    tokens: &TokenCache,
    revocations: u64,
    token: Option<Issued<'_>>,
) -> Result<(), String> {
    let _one_at_a_time = lock.lock().await;
    if tokens.revocations(ACCOUNT_ID, PROVIDER_ID) != revocations {
        return Ok(());
    }
    set_identity(core, token).await.map_err(|e| e.to_string())
}

// --------------------------------------------------------------------------
// Commands
// --------------------------------------------------------------------------

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    pub server_url: Option<String>,
    pub signed_in: bool,
    pub user: Option<AccountUser>,
    /// Phones only: why the last sign-in failed, for when the `account-changed` event found nobody
    /// listening (the app was started by the browser's answer).
    #[specta(optional)]
    pub sign_in_error: Option<CmdError>,
}

fn err(code: &str, message: impl ToString) -> CmdError {
    CmdError::other(code, message)
}

pub(crate) async fn server_url(state: &AppState) -> CmdResult<Option<String>> {
    Ok(state.core.get_meta(SERVER_KEY).await?.filter(|s| !s.is_empty()))
}

/// [`access_token_blocking`], off the async threads, and records who is signed in by its answer.
async fn fetch_token(app: &AppHandle, server: String) -> Result<Option<String>, String> {
    let state = app.state::<AppState>();
    let addons = app.state::<Addons>();
    let services = HostServices::for_app(app);
    let now = state.core.now_ms();
    let revocations = addons.tokens.revocations(ACCOUNT_ID, PROVIDER_ID);
    let (token, issuer) =
        tauri::async_runtime::spawn_blocking(move || access_token_blocking(&services, &server, now))
            .await
            .map_err(|e| e.to_string())??;
    record_identity(
        &state.core,
        &addons.identity_lock,
        &addons.tokens,
        revocations,
        token.as_deref().map(|t| (t, issuer.as_str())),
    )
    .await?;
    crate::addons::apply_identity(app);
    Ok(token)
}

/// A valid access token for the API, refreshed when needed; `None` if not
/// signed in (or the grant was revoked, which signs out). With it, the checked issuer. Blocks.
fn access_token_blocking(
    services: &HostServices,
    server: &str,
    now: i64,
) -> Result<(Option<String>, String), String> {
    let (discovery, oidc) = discover(server)?;
    let token = oauth::access_token(
        ACCOUNT_ID,
        &provider(&discovery, &oidc),
        &oauth::Grant::Account,
        services.secrets.as_ref(),
        &services.post_form,
        &services.tokens,
        now,
    )?;
    Ok((token, discovery.issuer))
}

#[tauri::command]
#[specta::specta]
pub async fn account_status(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AccountStatus> {
    #[cfg(mobile)]
    crate::sign_in::settle(&app).await;
    #[cfg(mobile)]
    let sign_in_error = crate::sign_in::last_error(&app);
    #[cfg(desktop)]
    let sign_in_error = None;
    let server = server_url(&state).await?;
    let Some(server_url) = server.clone() else {
        return Ok(AccountStatus {
            server_url: None,
            signed_in: false,
            user: None,
            sign_in_error,
        });
    };
    let services = HostServices::for_app(&app);
    let addons = app.state::<Addons>();
    let revocations = addons.tokens.revocations(ACCOUNT_ID, PROVIDER_ID);
    // A refresh token in the keychain means signed in; the token fetch also
    // tells us who, and notices a revoked grant. An unreachable server
    // leaves the sign-in as it was.
    let name = entry_name(ACCOUNT_ID, &oauth::secret_name(PROVIDER_ID));
    let secrets = services.secrets.clone();
    let has_refresh = tauri::async_runtime::spawn_blocking(move || secrets.get(&name))
        .await
        .map_err(|e| err("io", e))?
        .map_err(|e| err("keychain", e))?
        .is_some();
    if !has_refresh {
        record_identity(
            &state.core,
            &addons.identity_lock,
            &addons.tokens,
            revocations,
            None,
        )
        .await
        .map_err(|e| err("io", e))?;
        crate::addons::apply_identity(&app);
        return Ok(AccountStatus {
            server_url: server,
            signed_in: false,
            user: None,
            sign_in_error,
        });
    }
    let token = fetch_token(&app, server_url).await;
    Ok(match token {
        Ok(Some(token)) => AccountStatus {
            server_url: server,
            signed_in: true,
            user: user_from_token(&token),
            sign_in_error: None,
        },
        Ok(None) => AccountStatus {
            server_url: server,
            signed_in: false,
            user: None,
            sign_in_error,
        },
        Err(_) => AccountStatus {
            server_url: server,
            signed_in: true,
            user: None,
            sign_in_error,
        },
    })
}

/// Sets (or, with `None`, clears) the server. Checks that it is a Zeima
/// server first. Changing the server signs out.
#[tauri::command]
#[specta::specta]
pub async fn account_set_server(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
    url: Option<String>,
) -> CmdResult<AccountStatus> {
    let new = match url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        None => None,
        Some(input) => {
            let normalized = normalize_server_url(input).map_err(|e| err("validation", e))?;
            let probe = normalized.clone();
            tauri::async_runtime::spawn_blocking(move || discover(&probe))
                .await
                .map_err(|e| err("io", e))?
                .map_err(|e| err("server", e))?;
            Some(normalized)
        }
    };
    if new != server_url(&state).await? {
        sign_out_inner(&app, &addons).await?;
        crate::license::clear(&app).await;
        crate::registry::forget_server_trust(&app);
        crate::sync::reset_join(&app).await;
        crate::workspaces::go_personal(&app).await;
    }
    state
        .core
        .set_meta(SERVER_KEY, new.as_deref().unwrap_or(""))
        .await?;
    account_status(app, state).await
}

/// Signs in in the system browser. Resolves when done, failed, timed out
/// (5 minutes) or cancelled (error code `cancelled`).
#[tauri::command]
#[specta::specta]
pub async fn account_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
) -> CmdResult<AccountStatus> {
    #[cfg(target_os = "android")]
    {
        let _ = addons;
        crate::sign_in::start(app, state).await
    }
    // iOS needs ASWebAuthenticationSession (which gives the answer to this app only); not written yet.
    #[cfg(target_os = "ios")]
    {
        let _ = (app, state, addons);
        Err(err(
            "unavailable",
            "signing in is not available on this device yet",
        ))
    }
    #[cfg(desktop)]
    {
        let server = server_url(&state)
            .await?
            .ok_or_else(|| err("validation", "choose a server first"))?;
        let probe = server.clone();
        let (discovery, oidc) = tauri::async_runtime::spawn_blocking(move || discover(&probe))
            .await
            .map_err(|e| err("io", e))?
            .map_err(|e| err("server", e))?;
        let provider = provider(&discovery, &oidc);

        let services = HostServices::for_app(&app);
        let cancel = addons.begin_sign_in(ACCOUNT_ID);
        let pages = crate::commands_addons::sign_in_pages(state.settings().language());
        let opener = app.clone();
        let result = oauth::connect(
            ACCOUNT_ID,
            &provider,
            &oauth::Grant::Account,
            services.secrets.clone(),
            services.post_form.clone(),
            &services.tokens,
            state.core.now_ms(),
            move |url| crate::trust::open_link(&opener, url),
            cancel,
            &pages,
            identity_before_store(
                state.core.clone(),
                addons.identity_lock.clone(),
                discovery.issuer.clone(),
            ),
        )
        .await;
        addons.end_sign_in(ACCOUNT_ID);
        crate::addons::apply_identity(&app);
        match result {
            Ok(_) => {}
            Err(e) if e == "cancelled" => return Err(err("cancelled", e)),
            Err(e) => return Err(err("oauth", e)),
        }
        let status = account_status(app.clone(), state).await;
        crate::sync::after_sign_in(&app);
        status
    }
}

#[tauri::command]
#[specta::specta]
pub async fn account_cancel(app: AppHandle, addons: State<'_, Addons>) -> CmdResult<()> {
    addons.cancel_sign_in(ACCOUNT_ID);
    #[cfg(mobile)]
    crate::sign_in::cancel(&app).await?;
    #[cfg(desktop)]
    let _ = app;
    Ok(())
}

async fn sign_out_inner(app: &AppHandle, addons: &Addons) -> CmdResult<()> {
    // First: a sign-in waiting for the browser must not finish after the sign-out.
    #[cfg(mobile)]
    crate::sign_in::cancel(app).await?;
    let core = app.state::<AppState>().core.clone();
    let result = forget_account(
        &core,
        &addons.identity_lock,
        addons.tokens.clone(),
        Arc::new(Keychain),
    )
    .await;
    crate::addons::apply_identity(app);
    // The rights of the organizations the account was in (the MCP catalogue tools use them) go with it.
    crate::mcp::orgrights::forget(app);
    result
}

/// Unbinds add-ons from the account first, then deletes its grant.
async fn forget_account(
    core: &Core,
    lock: &tokio::sync::Mutex<()>,
    tokens: Arc<TokenCache>,
    secrets: Secrets,
) -> CmdResult<()> {
    {
        let _one_at_a_time = lock.lock().await;
        set_identity(core, None).await?;
    }
    revoke_grant(tokens, secrets).await?;
    // A token request that was answered in between.
    let _one_at_a_time = lock.lock().await;
    set_identity(core, None).await?;
    Ok(())
}

/// Deletes the account's grant so that a refresh or sign-in still running cannot store it again.
async fn revoke_grant(tokens: Arc<TokenCache>, secrets: Secrets) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || tokens.revoke(ACCOUNT_ID, PROVIDER_ID, secrets.as_ref()))
        .await
        .map_err(|e| err("io", e))?
        .map_err(|e| err("keychain", e))
}

/// Forgets the sign-in on this device. The server session stays until it
/// expires; revoking it from the account page signs out everywhere.
#[tauri::command]
#[specta::specta]
pub async fn account_sign_out(
    app: AppHandle,
    state: State<'_, AppState>,
    addons: State<'_, Addons>,
) -> CmdResult<AccountStatus> {
    sign_out_inner(&app, &addons).await?;
    crate::license::clear(&app).await;
    crate::registry::forget_server_trust(&app);
    crate::sync::reset_join(&app).await;
    crate::workspaces::go_personal(&app).await;
    account_status(app, state).await
}

/// A valid access token for API calls, or `None` when signed out or no
/// server is chosen.
pub(crate) async fn current_token(app: &AppHandle) -> Result<Option<(String, String)>, String> {
    let state = app.state::<AppState>();
    let Some(server) = state
        .core
        .get_meta(SERVER_KEY)
        .await
        .map_err(|e| e.to_string())?
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let token = fetch_token(app, server.clone()).await?;
    Ok(token.map(|t| (server, t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretStore;

    #[test]
    fn server_addresses_are_normalized() {
        assert_eq!(
            normalize_server_url("zeima.example.com").unwrap(),
            "https://zeima.example.com"
        );
        assert_eq!(
            normalize_server_url("  https://zeima.example.com/ ").unwrap(),
            "https://zeima.example.com"
        );
        assert_eq!(
            normalize_server_url("http://localhost:3000/").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normalize_server_url("https://z.example/api").unwrap(),
            "https://z.example/api"
        );
    }

    #[test]
    fn plain_http_is_only_for_this_machine() {
        assert!(normalize_server_url("http://zeima.example.com").is_err());
        assert!(normalize_server_url("http://127.0.0.1:3000").is_ok());
    }

    #[test]
    fn a_phone_release_build_refuses_plain_http_even_for_this_machine() {
        for url in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://[::1]:1",
            "http://z.example",
        ] {
            assert!(normalize_url(url, false).is_err(), "{url}");
        }
        assert_eq!(
            normalize_url("localhost:3000", false).unwrap(),
            "https://localhost:3000"
        );
    }

    #[test]
    fn phones_use_their_own_client() {
        let discovery: Discovery = serde_json::from_str(
            r#"{"apiUrl":"a","issuer":"i","clientId":"zeima-desktop","mobileClientId":"zeima-mobile"}"#,
        )
        .unwrap();
        assert_eq!(client_id(&discovery, true), "zeima-mobile");
        assert_eq!(client_id(&discovery, false), "zeima-desktop");
        let old: Discovery =
            serde_json::from_str(r#"{"apiUrl":"a","issuer":"i","clientId":"zeima-desktop"}"#).unwrap();
        assert_eq!(old.mobile_client_id, None);
    }

    #[test]
    fn bad_addresses_are_rejected() {
        assert!(normalize_server_url("").is_err());
        assert!(normalize_server_url("https://z.example/?x=1").is_err());
        assert!(normalize_server_url("https://z.example/#top").is_err());
    }

    #[test]
    fn the_minimum_version_is_compared_numerically() {
        assert!(meets_minimum("1.2.0", "1.2.0"));
        assert!(meets_minimum("1.10.0", "1.9.9"));
        assert!(!meets_minimum("1.9.9", "1.10.0"));
        assert!(!meets_minimum("0.9.9", "1.0.0"));
        // A pre-release counts as its release; unreadable requirements are ignored.
        assert!(meets_minimum("1.1.0-alpha.0", "1.1.0"));
        assert!(meets_minimum("1.0.0", "soon"));
    }

    #[test]
    fn the_provider_uses_the_discovered_endpoints() {
        let discovery = Discovery {
            api_url: "http://localhost:3000".into(),
            issuer: "http://localhost:8080/realms/zeima".into(),
            client_id: "zeima-desktop".into(),
            api_versions: vec![1],
            min_client_version: None,
            mobile_client_id: Some("zeima-mobile".into()),
        };
        let oidc = OidcConfig {
            authorization_endpoint: "http://localhost:8080/realms/zeima/protocol/openid-connect/auth".into(),
            token_endpoint: "http://localhost:8080/realms/zeima/protocol/openid-connect/token".into(),
        };
        let p = provider(&discovery, &oidc);
        assert_eq!(p.client_id, "zeima-desktop");
        assert_eq!(p.auth_url, oidc.authorization_endpoint);
        assert!(p.client_secret.is_none());
        assert!(p.scopes.contains(&"offline_access".to_string()));
    }

    fn jwt(payload: &str) -> String {
        let enc = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        format!("{}.{}.sig", enc("{\"alg\":\"RS256\"}"), enc(payload))
    }

    #[test]
    fn the_user_is_read_from_the_token() {
        let token =
            jwt(r#"{"sub":"u1","email":"ada@example.com","name":"Ada Lovelace","preferred_username":"ada"}"#);
        let user = user_from_token(&token).unwrap();
        assert_eq!(user.id, "u1");
        assert_eq!(user.email.as_deref(), Some("ada@example.com"));
        assert_eq!(user.name.as_deref(), Some("Ada Lovelace"));
    }

    #[test]
    fn the_username_stands_in_for_a_missing_name() {
        let user = user_from_token(&jwt(r#"{"sub":"u1","preferred_username":"ada"}"#)).unwrap();
        assert_eq!(user.name.as_deref(), Some("ada"));
        assert_eq!(user.email, None);
    }

    #[tokio::test]
    async fn signing_out_during_a_refresh_leaves_no_token() {
        let store = Arc::new(crate::secrets::MemorySecrets::default());
        let entry = entry_name(ACCOUNT_ID, &oauth::secret_name(PROVIDER_ID));
        store.set(&entry, "rt-1").unwrap();
        let tokens = Arc::new(TokenCache::default());
        let (started, wait) = std::sync::mpsc::channel();
        let post: oauth::PostForm = Arc::new(move |_, _| {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            Ok((200, r#"{"access_token":"at","refresh_token":"rt-2"}"#.to_string()))
        });
        let (cache, secrets) = (tokens.clone(), store.clone());
        let refresh = std::thread::spawn(move || {
            let p = OAuthProvider {
                id: PROVIDER_ID.into(),
                name: "Zeima".into(),
                auth_url: "https://login.example.com/a".into(),
                token_url: "https://login.example.com/t".into(),
                client_id: "zeima-desktop".into(),
                client_secret: None,
                scopes: Vec::new(),
                auth_params: Default::default(),
                redirect_host: None,
                configurable: None,
            };
            let grant = oauth::Grant::Account;
            oauth::access_token(ACCOUNT_ID, &p, &grant, secrets.as_ref(), &post, &cache, 0).unwrap();
        });
        wait.recv().unwrap();
        revoke_grant(tokens.clone(), store.clone()).await.unwrap();
        refresh.join().unwrap();
        assert_eq!(store.get(&entry).unwrap(), None);
        // A sign-in started before stores nothing.
        assert_eq!(tokens.revocations(ACCOUNT_ID, PROVIDER_ID), 1);
    }

    const ISSUER: &str = "https://id.example.com/realms/zeima";

    fn token_of(issuer: &str, sub: &str) -> String {
        jwt(&format!(
            r#"{{"sub":"{sub}","iss":"{issuer}","email":"{sub}@example.com"}}"#
        ))
    }

    #[test]
    fn the_identity_is_the_issuers_origin_and_the_user_id() {
        // The same issuer, however it is written.
        for (claimed, trusted) in [
            (ISSUER, ISSUER),
            ("https://ID.Example.com:443/realms/zeima", ISSUER),
            (ISSUER, "HTTPS://id.example.com/realms/zeima/"),
            ("https://id.example.com/realms/zeima/", ISSUER),
        ] {
            assert_eq!(
                identity_from_token(&token_of(claimed, "U1"), trusted).as_deref(),
                Some("https://id.example.com|U1"),
                "{claimed} {trusted}"
            );
        }
        // Self-hosted on this machine, and a sign-in service below a path of a proxy.
        for (issuer, identity) in [
            ("http://localhost:8080/realms/zeima", "http://localhost:8080|u1"),
            (
                "https://zeima.example.com:8443/auth/realms/zeima",
                "https://zeima.example.com:8443|u1",
            ),
        ] {
            assert_eq!(
                identity_from_token(&token_of(issuer, "u1"), issuer).as_deref(),
                Some(identity)
            );
        }
        assert_eq!(identity_from_token(&jwt(r#"{"sub":"u1"}"#), ISSUER), None);
        assert_eq!(identity_from_token(&token_of("not a url", "u1"), ISSUER), None);
    }

    #[test]
    fn a_token_naming_another_issuer_gives_no_identity() {
        for claimed in [
            "https://id.victim.example/realms/zeima",
            "http://id.example.com/realms/zeima",
            "https://id.example.com:8443/realms/zeima",
            "https://id.example.com/realms/other",
            "https://id.example.com/realms/Zeima",
        ] {
            assert_eq!(
                identity_from_token(&token_of(claimed, "u1"), ISSUER),
                None,
                "{claimed}"
            );
        }
    }

    async fn memory_core() -> Arc<Core> {
        let clock = Arc::new(zeima_core::clock::ManualClock::new(0));
        Arc::new(Core::open_in_memory(clock).await.unwrap())
    }

    /// Another person's server answers with a token claiming the owner's issuer and user id.
    #[tokio::test]
    async fn a_foreign_server_cannot_wake_an_add_on_with_a_made_up_token() {
        let core = memory_core().await;
        let (lock, tokens) = (tokio::sync::Mutex::new(()), TokenCache::default());
        let genuine = token_of(ISSUER, "alice");
        record_identity(&core, &lock, &tokens, 0, Some((&genuine, ISSUER)))
            .await
            .unwrap();
        core.save_addon("dev.a", "1.0.0", &[]).await.unwrap();
        let owner = core.addon_identity().await.unwrap();
        assert!(core.claim_addon("dev.a", owner.as_deref()).await.unwrap());
        // A refresh gives the same identity.
        record_identity(&core, &lock, &tokens, 0, Some((&genuine, ISSUER)))
            .await
            .unwrap();
        assert!(core.addon_active("dev.a").await.unwrap());
        let theirs = "https://id.attacker.example/realms/zeima";
        record_identity(&core, &lock, &tokens, 0, Some((&genuine, theirs)))
            .await
            .unwrap();
        assert_eq!(core.addon_identity().await.unwrap(), None);
        assert!(!core.addon_active("dev.a").await.unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_sign_in_records_the_account_only_while_holding_the_identity_lock() {
        let core = memory_core().await;
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let before_store = identity_before_store(core.clone(), lock.clone(), ISSUER.into());
        let held = lock.lock().await;
        let response = serde_json::from_value(serde_json::json!({ "access_token": token_of(ISSUER, "u1") }));
        let response: oauth::TokenResponse = response.unwrap();
        let storing = tauri::async_runtime::spawn_blocking(move || before_store(&response));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(core.addon_identity().await.unwrap(), None);
        drop(held);
        storing.await.unwrap().unwrap();
        assert_eq!(
            core.addon_identity().await.unwrap().as_deref(),
            Some("https://id.example.com|u1")
        );
    }

    #[tokio::test]
    async fn signing_out_unbinds_first_and_a_late_token_does_not_bring_the_account_back() {
        struct Watching(
            crate::secrets::MemorySecrets,
            Arc<Core>,
            std::sync::Mutex<Vec<bool>>,
        );
        impl SecretStore for Watching {
            fn get(&self, name: &str) -> Result<Option<String>, String> {
                self.0.get(name)
            }
            fn set(&self, name: &str, value: &str) -> Result<(), String> {
                self.0.set(name, value)
            }
            fn delete(&self, name: &str) -> Result<(), String> {
                let signed_in = tauri::async_runtime::block_on(self.1.addon_identity()).unwrap();
                self.2.lock().unwrap().push(signed_in.is_some());
                self.0.delete(name)
            }
        }
        let core = Arc::new(
            Core::open_in_memory(Arc::new(zeima_core::clock::ManualClock::new(0)))
                .await
                .unwrap(),
        );
        let lock = tokio::sync::Mutex::new(());
        let tokens = Arc::new(TokenCache::default());
        let token = token_of(ISSUER, "u1");
        record_identity(&core, &lock, &tokens, 0, Some((&token, ISSUER)))
            .await
            .unwrap();
        assert_eq!(
            core.addon_identity_name().await.unwrap().as_deref(),
            Some("u1@example.com")
        );
        // The stored token is someone else's now.
        let other = token_of(ISSUER, "u2");
        record_identity(&core, &lock, &tokens, 0, Some((&other, ISSUER)))
            .await
            .unwrap();
        assert_eq!(
            core.addon_identity().await.unwrap().as_deref(),
            Some("https://id.example.com|u2")
        );
        let store = Arc::new(Watching(Default::default(), core.clone(), Default::default()));
        forget_account(&core, &lock, tokens.clone(), store.clone())
            .await
            .unwrap();
        assert_eq!(store.2.lock().unwrap().as_slice(), [false]);
        // A request that started before the sign-out answers now.
        record_identity(&core, &lock, &tokens, 0, Some((&token, ISSUER)))
            .await
            .unwrap();
        assert_eq!(core.addon_identity().await.unwrap(), None);
    }

    #[test]
    fn garbage_tokens_give_no_user() {
        assert!(user_from_token("not a token").is_none());
        assert!(user_from_token(&jwt("{}")).is_none());
    }
}
