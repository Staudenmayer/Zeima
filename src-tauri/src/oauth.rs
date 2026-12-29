//! OAuth 2 for addon accounts (`[[oauth]]` in `addon.toml`): authorization
//! code flow with PKCE in the system browser and a loopback redirect
//! (RFC 8252). The refresh token is kept in the keychain under
//! `oauth:<provider>`; access tokens only in memory. Addons never see the
//! refresh token. An add-on's refresh token is stored with the client id and
//! token endpoint it was issued to and is only ever sent there. A grant is
//! only written or deleted under [`TokenCache`]'s lock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zeima_core::addon::{OAuthConfig, OAuthProvider};

use crate::secrets::{entry_name, SecretStore};

/// How long the browser sign-in may take.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Access tokens are renewed this long before they expire.
const EXPIRY_MARGIN_MS: i64 = 60_000;
/// Assumed lifetime when the provider does not say.
const DEFAULT_EXPIRES_IN_S: i64 = 3_600;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// The `addon_secret` name of a provider's refresh token.
pub fn secret_name(provider_id: &str) -> String {
    format!("oauth:{provider_id}")
}

/// What a refresh token belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub client_id: String,
    pub token_url: String,
}

impl Binding {
    pub fn of(provider: &OAuthProvider) -> Self {
        Self {
            client_id: provider.client_id.clone(),
            token_url: provider.token_url.clone(),
        }
    }
}

/// How a provider's refresh token is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grant {
    /// The Zeima account: the bare token.
    Account,
    /// An add-on's account: the token with its [`Binding`]. `packaged` is what the installed manifest resolves to
    /// on its own; a bare token (stored by an earlier version) counts as bound to that.
    Addon { packaged: Option<Binding> },
}

/// An add-on's account, ready to sign in to.
#[derive(Debug, Clone, PartialEq)]
pub struct AddonProvider {
    pub provider: OAuthProvider,
    pub grant: Grant,
}

impl AddonProvider {
    /// `None` while the manifest's provider is not set up with `config`.
    pub fn resolve(declared: &OAuthProvider, config: &OAuthConfig) -> Option<Self> {
        let packaged = declared.resolve(&OAuthConfig::default()).ok();
        Some(Self {
            provider: declared.resolve(config).ok()?,
            grant: Grant::Addon {
                packaged: packaged.as_ref().map(Binding::of),
            },
        })
    }
}

/// The keychain value of an add-on's refresh token.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredGrant {
    v: u32,
    rt: String,
    client_id: String,
    token_url: String,
}

impl Grant {
    /// What to store for `refresh_token`, issued to `provider`.
    fn seal(&self, provider: &OAuthProvider, refresh_token: &str) -> Result<String, String> {
        match self {
            Self::Account => Ok(refresh_token.to_string()),
            Self::Addon { .. } => serde_json::to_string(&StoredGrant {
                v: 1,
                rt: refresh_token.to_string(),
                client_id: provider.client_id.clone(),
                token_url: provider.token_url.clone(),
            })
            .map_err(|e| e.to_string()),
        }
    }

    /// What a stored value is to `provider`.
    fn open(&self, provider: &OAuthProvider, stored: &str) -> Opened {
        let Self::Addon { packaged } = self else {
            return Opened::Token(stored.to_string());
        };
        let wanted = Binding::of(provider);
        if stored.starts_with('{') {
            return match serde_json::from_str::<StoredGrant>(stored) {
                Ok(grant) if grant.v == 1 => {
                    let binding = Binding {
                        client_id: grant.client_id,
                        token_url: grant.token_url,
                    };
                    if binding == wanted {
                        Opened::Token(grant.rt)
                    } else {
                        Opened::Foreign
                    }
                }
                _ => Opened::Unusable,
            };
        }
        if packaged.as_ref() == Some(&wanted) {
            Opened::Token(stored.to_string())
        } else {
            Opened::Unusable
        }
    }
}

/// A stored value, seen by one provider.
enum Opened {
    /// The refresh token, which may be sent to the provider.
    Token(String),
    /// A grant of another app registration. It may be newer than the caller (a call of the add-on as it was loaded
    /// before a new sign-in), so it is neither sent nor deleted.
    Foreign,
    /// Nothing that can ever be used.
    Unusable,
}

/// POSTs a form; returns status and body. Injected so tests need no network.
pub type PostForm = Arc<dyn Fn(&str, &[(String, String)]) -> Result<(u16, String), String> + Send + Sync>;

/// `PostForm` over HTTPS with ureq.
pub fn http_post_form() -> PostForm {
    let agent: ureq::Agent = base_config().build().into();
    post_with_agent(agent)
}

fn base_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    crate::http::config(HTTP_TIMEOUT)
        // A token endpoint answers; it never needs to send the code or the refresh token somewhere else.
        .max_redirects(0)
}

fn post_with_agent(agent: ureq::Agent) -> PostForm {
    Arc::new(move |url, form| {
        let mut response = agent
            .post(url)
            .header("Accept", "application/json")
            .send_form(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .map_err(|e| match &e {
                ureq::Error::Io(io) => match io.get_ref().and_then(|i| i.downcast_ref::<Refused>()) {
                    Some(refused) => refused.0.clone(),
                    None => e.to_string(),
                },
                _ => e.to_string(),
            })?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
        Ok((status, body))
    })
}

/// Keep in step with `zeima_public` in vendor/extism/src/pdk.rs (the same rules; that function is private to the
/// vendored crate, so no test can compare the two directly).
///
/// Whether an address is on the public internet: global unicast only, without loopback, private, link-local, CGNAT,
/// documentation, benchmarking, multicast, reserved, 6to4, Teredo, NAT64 and IPv4-mapped/compatible forms of those.
pub(crate) fn is_global(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_unspecified()
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || o[0] == 0
                || o[0] >= 240
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2))
                || (o[0] == 192 && o[1] == 88 && o[2] == 99)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)
                || (o[0] == 203 && o[1] == 0 && o[2] == 113))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_global(IpAddr::V4(v4));
            }
            let s = v6.segments();
            // Global unicast (2000::/3) only, minus 6to4, the IETF special blocks (2001::/23, which holds Teredo) and
            // documentation (2001:db8::/32, 3fff::/20). This also rejects ::/96 (IPv4-compatible), ::1 and NAT64.
            (s[0] & 0xe000) == 0x2000
                && s[0] != 0x2002
                && !(s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8))
                && !(s[0] == 0x3fff && s[1] & 0xf000 == 0)
        }
    }
}

/// Name lookup; injected so tests need no DNS.
type Lookup = Arc<dyn Fn(&str, u16) -> std::io::Result<Vec<std::net::SocketAddr>> + Send + Sync>;

/// A refusal made while resolving; carried through ureq's I/O error so the caller sees the plain message.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

fn refuse(message: String) -> ureq::Error {
    ureq::Error::Io(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        Refused(message),
    ))
}

/// Resolves the host once and hands ureq only the addresses that were checked, so the connection goes to exactly
/// what passed (a second, independent lookup could answer differently).
struct PublicResolver {
    lookup: Lookup,
    allowed: fn(std::net::IpAddr) -> bool,
}

impl std::fmt::Debug for PublicResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PublicResolver")
    }
}

impl ureq::unversioned::resolver::Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let host = uri
            .host()
            .ok_or_else(|| refuse("the token endpoint has no host".into()))?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let port = uri.port_u16().unwrap_or(443);
        let addrs = (self.lookup)(host, port)
            .map_err(|e| refuse(format!("cannot resolve the token endpoint: {e}")))?;
        if addrs.is_empty() || addrs.iter().any(|a| !(self.allowed)(a.ip())) {
            return Err(refuse("the token endpoint is not on the public internet".into()));
        }
        // The list has a fixed capacity and its `push` panics when full, so stop at what it reports it can hold.
        let mut out = self.empty();
        for a in addrs {
            if out.try_push(a).is_err() {
                break;
            }
        }
        Ok(out)
    }
}

fn system_lookup() -> Lookup {
    Arc::new(|host, port| Ok(std::net::ToSocketAddrs::to_socket_addrs(&(host, port))?.collect()))
}

/// `http_post_form` for add-ons: the host must resolve to public addresses only, and the connection is made to
/// those same addresses. (The account sign-in, which may be a private server of the person's own, uses the plain one.)
pub fn http_post_form_public() -> PostForm {
    post_form_public_with(system_lookup(), is_global)
}

fn post_form_public_with(lookup: Lookup, allowed: fn(std::net::IpAddr) -> bool) -> PostForm {
    // No proxy: one named in the environment would resolve the target itself and skip the check.
    let config = base_config().proxy(None).build();
    let agent = ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        PublicResolver { lookup, allowed },
    );
    let inner = post_with_agent(agent);
    Arc::new(move |url, form| {
        let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
        if parsed.scheme() != "https" {
            return Err("the token endpoint must be https".into());
        }
        if parsed.host_str().is_none() {
            return Err("the token endpoint has no host".into());
        }
        inner(url, form)
    })
}

// --------------------------------------------------------------------------
// PKCE and the authorization request
// --------------------------------------------------------------------------

/// `bytes` random bytes, base64url without padding.
fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("OS random numbers");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

/// S256 code challenge of a verifier.
fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn redirect_uri(provider: &OAuthProvider, port: u16) -> String {
    let host = provider.redirect_host.as_deref().unwrap_or("127.0.0.1");
    format!("http://{host}:{port}")
}

fn authorize_url(
    provider: &OAuthProvider,
    redirect_uri: &str,
    state: &str,
    verifier: &str,
) -> Result<String, String> {
    let mut url = url::Url::parse(&provider.auth_url).map_err(|e| format!("auth_url: {e}"))?;
    {
        let mut q = url.query_pairs_mut();
        // Provider extras first, so they cannot replace the flow's own.
        for (k, v) in &provider.auth_params {
            q.append_pair(k, v);
        }
        q.append_pair("response_type", "code")
            .append_pair("client_id", &provider.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", state)
            .append_pair("code_challenge", &challenge(verifier))
            .append_pair("code_challenge_method", "S256");
        if !provider.scopes.is_empty() {
            q.append_pair("scope", &provider.scopes.join(" "));
        }
    }
    Ok(url.into())
}

// --------------------------------------------------------------------------
// Loopback redirect
// --------------------------------------------------------------------------

/// Pages the browser shows after the redirect.
pub struct Pages {
    pub success: String,
    pub failure: String,
}

async fn respond(stream: &mut tokio::net::TcpStream, status: &str, html: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Query parameters of the request line `GET /path?query HTTP/1.1`.
fn request_query(head: &str) -> Option<HashMap<String, String>> {
    let target = head.lines().next()?.strip_prefix("GET ")?.split(' ').next()?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    Some(
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
    )
}

/// Waits for the provider's redirect with `state`; returns the code. Other
/// requests (favicon, stale tabs) are answered and ignored.
async fn wait_for_code(listener: &TcpListener, state: &str, pages: &Pages) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 8 * 1024];
        let mut len = 0;
        // Only the request head is needed.
        while len < buf.len() {
            match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf[len..])).await {
                Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
                Ok(Ok(n)) => len += n,
            }
            if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8_lossy(&buf[..len]);
        let Some(params) = request_query(&head) else {
            respond(&mut stream, "400 Bad Request", "").await;
            continue;
        };
        if params.get("state").map(String::as_str) != Some(state) {
            respond(&mut stream, "404 Not Found", "").await;
            continue;
        }
        if let Some(code) = params.get("code") {
            respond(&mut stream, "200 OK", &pages.success).await;
            return Ok(code.clone());
        }
        respond(&mut stream, "200 OK", &pages.failure).await;
        let error = params.get("error").map_or("no code", String::as_str);
        return Err(match params.get("error_description") {
            Some(d) => format!("{error}: {d}"),
            None => error.to_string(),
        });
    }
}

// --------------------------------------------------------------------------
// Token endpoint
// --------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
}

/// Without the tokens.
impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, PartialEq)]
pub enum TokenError {
    /// The grant is no longer valid (`invalid_grant`): sign in again.
    Revoked(String),
    Other(String),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Revoked(m) | Self::Other(m) => f.write_str(m),
        }
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

fn token_request(
    post: &PostForm,
    provider: &OAuthProvider,
    mut form: Vec<(String, String)>,
) -> Result<TokenResponse, TokenError> {
    form.push(("client_id".into(), provider.client_id.clone()));
    if let Some(secret) = &provider.client_secret {
        form.push(("client_secret".into(), secret.clone()));
    }
    let (status, body) = post(&provider.token_url, &form).map_err(TokenError::Other)?;
    if (200..300).contains(&status) {
        return serde_json::from_str(&body).map_err(|e| TokenError::Other(format!("token response: {e}")));
    }
    match serde_json::from_str::<ErrorBody>(&body) {
        Ok(e) => {
            let message = match e.error_description {
                Some(d) => format!("{}: {d}", e.error),
                None => e.error.clone(),
            };
            Err(if e.error == "invalid_grant" {
                TokenError::Revoked(message)
            } else {
                TokenError::Other(message)
            })
        }
        Err(_) => Err(TokenError::Other(format!("token endpoint answered {status}"))),
    }
}

fn exchange_code(
    post: &PostForm,
    provider: &OAuthProvider,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<TokenResponse, TokenError> {
    token_request(
        post,
        provider,
        vec![
            ("grant_type".into(), "authorization_code".into()),
            ("code".into(), code.into()),
            ("redirect_uri".into(), redirect_uri.into()),
            ("code_verifier".into(), verifier.into()),
        ],
    )
}

fn refresh(
    post: &PostForm,
    provider: &OAuthProvider,
    refresh_token: &str,
) -> Result<TokenResponse, TokenError> {
    let mut form = vec![
        ("grant_type".to_string(), "refresh_token".to_string()),
        ("refresh_token".to_string(), refresh_token.to_string()),
    ];
    if !provider.scopes.is_empty() {
        form.push(("scope".into(), provider.scopes.join(" ")));
    }
    token_request(post, provider, form)
}

// --------------------------------------------------------------------------
// Redirect back into the app (phones)
// --------------------------------------------------------------------------

/// Where the browser sends the sign-in on a phone: a private-use scheme (RFC 8252 §7.1), matched exactly.
#[cfg_attr(desktop, allow(dead_code))]
pub const MOBILE_REDIRECT: &str = "com.zeima.zeima:/oauth/callback";
/// How long a started sign-in stays valid.
#[cfg_attr(desktop, allow(dead_code))]
const PENDING_MAX_AGE_MS: i64 = 15 * 60 * 1000;

/// What a started sign-in needs to finish, possibly in a later process. It holds the PKCE verifier, so it
/// is kept in the secret store and has no `Debug`.
#[cfg_attr(desktop, allow(dead_code))]
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    v: u32,
    state: String,
    verifier: String,
    redirect: String,
    server_url: String,
    issuer: String,
    client_id: String,
    token_url: String,
    created_at: i64,
}

/// The query of a callback: only the exact redirect address, and no parameter twice.
#[cfg_attr(desktop, allow(dead_code))]
fn callback_params(url: &str) -> Option<HashMap<String, String>> {
    let query = url.strip_prefix(MOBILE_REDIRECT)?.strip_prefix('?')?;
    if query.contains('#') {
        return None;
    }
    let mut params = HashMap::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()).into_owned() {
        if params.insert(key, value).is_some() {
            return None;
        }
    }
    Some(params)
}

/// An authorization URL that shows nothing (`prompt=none`), to see whether the sign-in service knows the
/// client and its redirect. State and verifier are thrown away.
#[cfg_attr(desktop, allow(dead_code))]
pub fn probe_url(provider: &OAuthProvider) -> Result<String, String> {
    let url = authorize_url(provider, MOBILE_REDIRECT, &random_token(16), &random_token(48))?;
    let mut url = url::Url::parse(&url).map_err(|e| e.to_string())?;
    url.query_pairs_mut().append_pair("prompt", "none");
    Ok(url.into())
}

/// The one sign-in that may be waiting for the browser.
#[cfg_attr(desktop, allow(dead_code))]
#[derive(Default)]
pub struct RedirectFlow {
    /// Counts starts and cancels; only the latest one may store a token. Held while the pending entry
    /// is read or written.
    generation: Mutex<u64>,
}

/// What [`RedirectFlow::complete`] needs besides the callback address.
#[cfg_attr(desktop, allow(dead_code))]
pub struct Completion<'a> {
    pub addon_id: &'a str,
    pub provider_id: &'a str,
    /// The server chosen now; a sign-in started for another one is dropped.
    pub server_url: Option<&'a str>,
    pub secrets: &'a dyn SecretStore,
    pub post: &'a PostForm,
    pub cache: &'a TokenCache,
    pub now: i64,
}

#[cfg_attr(desktop, allow(dead_code))]
fn pending_name(addon_id: &str) -> String {
    entry_name(addon_id, "oauth-pending")
}

#[cfg_attr(desktop, allow(dead_code))]
impl RedirectFlow {
    fn lock(&self) -> std::sync::MutexGuard<'_, u64> {
        self.generation.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a sign-in, replacing any earlier one, unless one was started or forgotten since `asked` (a
    /// [`Self::generation`]): `Err("cancelled")`. Returns the address to open in the browser and the new
    /// generation. Blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &self,
        addon_id: &str,
        provider: &OAuthProvider,
        server_url: &str,
        issuer: &str,
        secrets: &dyn SecretStore,
        now: i64,
        asked: u64,
    ) -> Result<(String, u64), String> {
        let pending = Pending {
            v: 1,
            state: random_token(16),
            verifier: random_token(48),
            redirect: MOBILE_REDIRECT.into(),
            server_url: server_url.into(),
            issuer: issuer.into(),
            client_id: provider.client_id.clone(),
            token_url: provider.token_url.clone(),
            created_at: now,
        };
        let url = authorize_url(provider, &pending.redirect, &pending.state, &pending.verifier)?;
        let value = serde_json::to_string(&pending).map_err(|e| e.to_string())?;
        let mut generation = self.lock();
        if *generation != asked {
            return Err("cancelled".into());
        }
        *generation += 1;
        secrets.set(&pending_name(addon_id), &value)?;
        Ok((url, *generation))
    }

    /// How often a sign-in was started or forgotten.
    pub fn generation(&self) -> u64 {
        *self.lock()
    }

    /// Forgets a started sign-in; one that is being exchanged right now stores nothing. Blocks.
    pub fn cancel(&self, addon_id: &str, secrets: &dyn SecretStore) -> Result<(), String> {
        let mut generation = self.lock();
        *generation += 1;
        secrets.delete(&pending_name(addon_id))
    }

    /// Like [`Self::cancel`], but only if the waiting sign-in is still the one of `own`. Blocks.
    pub fn cancel_own(&self, addon_id: &str, own: u64, secrets: &dyn SecretStore) -> Result<(), String> {
        let mut generation = self.lock();
        if *generation != own {
            return Ok(());
        }
        *generation += 1;
        secrets.delete(&pending_name(addon_id))
    }

    /// Finishes the sign-in with the address the browser was sent to. `Ok(false)`: not an answer to the
    /// waiting sign-in (anyone can send the app such an address), which stays. Once the state matches,
    /// the sign-in is used up, however it ends. `before_store` gets the token and the issuer and can
    /// refuse. Errors never contain the address, the code or a token. Blocks.
    pub fn complete(
        &self,
        url: &str,
        with: Completion<'_>,
        before_store: impl FnOnce(&TokenResponse, &str) -> Result<(), String>,
    ) -> Result<bool, String> {
        let Some(params) = callback_params(url) else {
            return Ok(false);
        };
        let name = pending_name(with.addon_id);
        // Before the pending entry is read: a sign-out from here on is noticed.
        let revocations = with.cache.revocations(with.addon_id, with.provider_id);
        let (pending, generation) = {
            let generation = self.lock();
            let Some(stored) = with.secrets.get(&name)? else {
                return Ok(false);
            };
            let Some(pending) = serde_json::from_str::<Pending>(&stored).ok().filter(|p| p.v == 1) else {
                with.secrets.delete(&name)?;
                return Ok(false);
            };
            if params.get("state") != Some(&pending.state) {
                return Ok(false);
            }
            // Single use, before anything is sent anywhere.
            with.secrets.delete(&name)?;
            (pending, *generation)
        };
        let age = with.now - pending.created_at;
        if !(-60_000..=PENDING_MAX_AGE_MS).contains(&age) {
            return Err("the sign-in took too long, please try again".into());
        }
        if with.server_url != Some(pending.server_url.as_str()) {
            return Err("cancelled".into());
        }
        // Required (RFC 9207): the sign-in service of this app always names itself, also with an error.
        if params.get("iss") != Some(&pending.issuer) {
            return Err("the answer came from another sign-in service".into());
        }
        if let Some(error) = params.get("error") {
            return Err(match params.get("error_description") {
                Some(d) => format!("{error}: {d}"),
                None => error.clone(),
            });
        }
        let code = params.get("code").ok_or("no code")?;
        let provider = OAuthProvider {
            id: with.provider_id.into(),
            name: "Zeima".into(),
            auth_url: String::new(),
            token_url: pending.token_url.clone(),
            client_id: pending.client_id.clone(),
            client_secret: None,
            scopes: Vec::new(),
            auth_params: Default::default(),
            redirect_host: None,
            configurable: None,
        };
        let token = exchange_code(with.post, &provider, code, &pending.verifier, &pending.redirect)
            .map_err(|e| e.to_string())?;
        let refresh_token = token
            .refresh_token
            .as_deref()
            .ok_or("the provider sent no refresh token (scope offline_access)")?;
        let _no_refresh = with.cache.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        let latest = self.lock();
        if *latest != generation || with.cache.revocations(with.addon_id, with.provider_id) != revocations {
            return Err("cancelled".into());
        }
        before_store(&token, &pending.issuer)?;
        with.secrets.set(
            &entry_name(with.addon_id, &secret_name(with.provider_id)),
            refresh_token,
        )?;
        with.cache.put(with.addon_id, &provider, &token, with.now);
        Ok(true)
    }

    /// Like [`Self::complete`], but a failure of a sign-in that was started again or forgotten meanwhile
    /// is `Ok(false)`: it must not end the waiting for the newer one.
    pub fn complete_latest(
        &self,
        url: &str,
        with: Completion<'_>,
        before_store: impl FnOnce(&TokenResponse, &str) -> Result<(), String>,
    ) -> Result<bool, String> {
        let asked = self.generation();
        let result = self.complete(url, with, before_store);
        if result.is_err() && self.generation() != asked {
            return Ok(false);
        }
        result
    }
}

#[cfg(test)]
mod redirect_tests {
    use super::*;
    use crate::secrets::MemorySecrets;

    const APP: &str = "zeima-account";
    const SERVER: &str = "https://zeima.example.com";
    const ISSUER: &str = "https://id.example.com/realms/zeima";
    const ANSWER: &str = r#"{"access_token":"at-secret","refresh_token":"rt-secret","expires_in":300}"#;
    const PENDING: &str = "addon:zeima-account:oauth-pending";
    const GRANT: &str = "addon:zeima-account:oauth:zeima";

    fn provider() -> OAuthProvider {
        OAuthProvider {
            id: "zeima".into(),
            name: "Zeima".into(),
            auth_url: format!("{ISSUER}/auth"),
            token_url: format!("{ISSUER}/token"),
            client_id: "zeima-mobile".into(),
            client_secret: None,
            scopes: vec!["openid".into()],
            auth_params: Default::default(),
            redirect_host: None,
            configurable: None,
        }
    }

    type Sent = Arc<Mutex<Vec<HashMap<String, String>>>>;

    struct Setup {
        flow: RedirectFlow,
        secrets: MemorySecrets,
        cache: TokenCache,
        post: PostForm,
        sent: Sent,
    }

    fn setup() -> Setup {
        let sent: Sent = Default::default();
        let log = sent.clone();
        let post: PostForm = Arc::new(move |url, form| {
            assert_eq!(url, "https://id.example.com/realms/zeima/token");
            log.lock().unwrap().push(form.iter().cloned().collect());
            Ok((200, ANSWER.to_string()))
        });
        Setup {
            flow: Default::default(),
            secrets: Default::default(),
            cache: Default::default(),
            post,
            sent,
        }
    }

    impl Setup {
        fn begin(&self, now: i64) -> HashMap<String, String> {
            let asked = self.flow.generation();
            let (url, _) = self
                .flow
                .begin(APP, &provider(), SERVER, ISSUER, &self.secrets, now, asked)
                .unwrap();
            url::Url::parse(&url)
                .unwrap()
                .query_pairs()
                .into_owned()
                .collect()
        }

        fn complete_at(&self, url: &str, server: &str, now: i64) -> Result<bool, String> {
            let with = Completion {
                addon_id: APP,
                provider_id: "zeima",
                server_url: Some(server),
                secrets: &self.secrets,
                post: &self.post,
                cache: &self.cache,
                now,
            };
            self.flow.complete(url, with, |_, issuer| {
                assert_eq!(issuer, ISSUER);
                Ok(())
            })
        }

        fn complete(&self, url: &str) -> Result<bool, String> {
            self.complete_at(url, SERVER, 1_000)
        }

        fn pending(&self) -> bool {
            self.secrets.get(PENDING).unwrap().is_some()
        }

        fn grant(&self) -> Option<String> {
            self.secrets.get(GRANT).unwrap()
        }

        fn nothing_happened(&self) {
            assert!(self.sent.lock().unwrap().is_empty());
            assert_eq!(self.grant(), None);
        }
    }

    const ISS: &str = "&iss=https%3A%2F%2Fid.example.com%2Frealms%2Fzeima";

    fn callback(state: &str) -> String {
        format!("{MOBILE_REDIRECT}?code=the-code&state={state}{ISS}")
    }

    #[test]
    fn the_callback_is_exchanged_once_with_the_verifier() {
        let s = setup();
        let q = s.begin(0);
        assert_eq!(q["redirect_uri"], MOBILE_REDIRECT);
        assert_eq!(q["client_id"], "zeima-mobile");
        assert_eq!(q["code_challenge_method"], "S256");
        let url = callback(&q["state"]) + "&session_state=x";
        assert_eq!(s.complete(&url), Ok(true));
        assert_eq!(s.grant().as_deref(), Some("rt-secret"));
        assert!(!s.pending());
        {
            let sent = s.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["code"], "the-code");
            assert_eq!(sent[0]["redirect_uri"], MOBILE_REDIRECT);
            assert_eq!(challenge(&sent[0]["code_verifier"]), q["code_challenge"]);
        }
        // Replay (or the system handing the app its launch address again).
        assert_eq!(s.complete(&url), Ok(false));
        assert_eq!(s.sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_wrong_missing_or_duplicate_state_is_ignored_and_the_real_one_still_works() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        for url in [
            callback("other"),
            callback(""),
            format!("{MOBILE_REDIRECT}?code=the-code"),
            format!("{MOBILE_REDIRECT}?error=access_denied"),
            format!("{}&state={state}", callback(&state)),
            format!("{}&state=other", callback(&state)),
            format!("{MOBILE_REDIRECT}?code=evil&code=the-code&state={state}"),
        ] {
            assert_eq!(s.complete(&url), Ok(false), "{url}");
            assert!(s.pending(), "{url}");
        }
        s.nothing_happened();
        assert_eq!(s.complete(&callback(&state)), Ok(true));
    }

    #[test]
    fn only_the_exact_redirect_address_counts() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        let query = format!("code=the-code&state={state}");
        for url in [
            format!("com.zeima.zeima:/oauth/callback/?{query}"),
            format!("com.zeima.zeima:/oauth/callbackx?{query}"),
            format!("com.zeima.zeima:/oauth/other?{query}"),
            format!("com.zeima.zeima:/x/../oauth/callback?{query}"),
            format!("com.zeima.zeima://host/oauth/callback?{query}"),
            format!("com.zeima.zeima:///oauth/callback?{query}"),
            format!("com.zeima.zeima:oauth/callback?{query}"),
            format!("com.evil.app:/oauth/callback?{query}"),
            format!("https://zeima.example.com/oauth/callback?{query}"),
            format!("com.zeima.zeima:/oauth/callback?{query}#fragment"),
            "com.zeima.zeima:/oauth/callback".to_string(),
        ] {
            assert_eq!(s.complete(&url), Ok(false), "{url}");
        }
        assert!(s.pending());
        s.nothing_happened();
    }

    #[test]
    fn a_sign_in_expires_after_a_quarter_of_an_hour() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        let err = s.complete_at(&callback(&state), SERVER, PENDING_MAX_AGE_MS + 1);
        assert!(err.unwrap_err().contains("too long"));
        assert!(!s.pending());
        s.nothing_happened();
        let state = s.begin(0)["state"].clone();
        assert_eq!(
            s.complete_at(&callback(&state), SERVER, PENDING_MAX_AGE_MS),
            Ok(true)
        );
    }

    #[test]
    fn a_changed_server_drops_the_sign_in() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        let got = s.complete_at(&callback(&state), "https://other.example.com", 0);
        assert_eq!(got, Err("cancelled".into()));
        assert!(!s.pending());
        s.nothing_happened();
    }

    #[test]
    fn a_wrong_or_missing_issuer_is_refused_before_any_token_request() {
        let s = setup();
        for iss in [
            "",
            "&iss=",
            "&iss=https%3A%2F%2Fevil.example%2Frealms%2Fzeima",
            "&iss=https%3A%2F%2Fid.example.com%2Frealms%2Fzeima%2F",
        ] {
            for answer in ["code=the-code", "error=access_denied"] {
                let state = s.begin(0)["state"].clone();
                let url = format!("{MOBILE_REDIRECT}?{answer}&state={state}{iss}");
                let err = s.complete(&url).unwrap_err();
                assert!(err.contains("another sign-in service"), "{url}: {err}");
                assert!(!s.pending(), "{url}");
            }
        }
        s.nothing_happened();
    }

    #[test]
    fn a_denial_stores_nothing() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        let url = format!("{MOBILE_REDIRECT}?error=access_denied&state={state}{ISS}");
        assert_eq!(s.complete(&url), Err("access_denied".into()));
        assert!(!s.pending());
        s.nothing_happened();
    }

    /// The person cancels or signs out while the server is still being asked.
    #[test]
    fn a_sign_in_overtaken_before_it_began_stores_nothing() {
        let s = setup();
        let asked = s.flow.generation();
        s.flow.cancel(APP, &s.secrets).unwrap();
        let got = s
            .flow
            .begin(APP, &provider(), SERVER, ISSUER, &s.secrets, 0, asked);
        assert_eq!(got.map(|_| ()), Err("cancelled".into()));
        assert!(!s.pending());
    }

    #[test]
    fn a_browser_that_does_not_open_forgets_only_its_own_sign_in() {
        let s = setup();
        let asked = s.flow.generation();
        let (_, first) = s
            .flow
            .begin(APP, &provider(), SERVER, ISSUER, &s.secrets, 0, asked)
            .unwrap();
        s.begin(0);
        s.flow.cancel_own(APP, first, &s.secrets).unwrap();
        assert!(s.pending());
        let latest = s.flow.generation();
        s.flow.cancel_own(APP, latest, &s.secrets).unwrap();
        assert!(!s.pending());
    }

    #[test]
    fn only_the_latest_of_two_sign_ins_completes() {
        let s = setup();
        let first = s.begin(0)["state"].clone();
        let second = s.begin(0)["state"].clone();
        assert_ne!(first, second);
        assert_eq!(s.complete(&callback(&first)), Ok(false));
        s.nothing_happened();
        assert_eq!(s.complete(&callback(&second)), Ok(true));
    }

    #[test]
    fn cancelling_forgets_the_sign_in() {
        let s = setup();
        let state = s.begin(0)["state"].clone();
        s.flow.cancel(APP, &s.secrets).unwrap();
        assert!(!s.pending());
        assert_eq!(s.complete(&callback(&state)), Ok(false));
        s.nothing_happened();
    }

    /// Cancel, a new sign-in or a sign-out while the code is being exchanged: nothing is stored.
    #[test]
    fn what_happens_during_the_exchange_wins() {
        for what in ["cancel", "again", "sign-out"] {
            let s = Arc::new(setup());
            let state = s.begin(0)["state"].clone();
            let during = s.clone();
            let post: PostForm = Arc::new(move |_, _| {
                match what {
                    "cancel" => during.flow.cancel(APP, &during.secrets).unwrap(),
                    "again" => drop(during.begin(0)),
                    _ => during.cache.revoke(APP, "zeima", &during.secrets).unwrap(),
                }
                Ok((200, ANSWER.to_string()))
            });
            let with = Completion {
                addon_id: APP,
                provider_id: "zeima",
                server_url: Some(SERVER),
                secrets: &s.secrets,
                post: &post,
                cache: &s.cache,
                now: 0,
            };
            let got = s.flow.complete(&callback(&state), with, |_, _| panic!("{what}"));
            assert_eq!(got, Err("cancelled".into()), "{what}");
            assert_eq!(s.grant(), None, "{what}");
        }
    }

    /// What is left of a sign-in that was started again or cancelled is not reported to the app.
    #[test]
    fn a_replaced_sign_in_reports_no_failure() {
        for (what, status, expected) in [
            ("again", 200, Ok(false)),
            ("again", 400, Ok(false)),
            ("cancel", 200, Ok(false)),
            ("nothing", 200, Ok(true)),
            ("nothing", 400, Err(())),
        ] {
            let s = Arc::new(setup());
            let state = s.begin(0)["state"].clone();
            let during = s.clone();
            let post: PostForm = Arc::new(move |_, _| {
                match what {
                    "again" => drop(during.begin(0)),
                    "cancel" => during.flow.cancel(APP, &during.secrets).unwrap(),
                    _ => {}
                }
                Ok((status, ANSWER.to_string()))
            });
            let with = Completion {
                addon_id: APP,
                provider_id: "zeima",
                server_url: Some(SERVER),
                secrets: &s.secrets,
                post: &post,
                cache: &s.cache,
                now: 0,
            };
            let got = s.flow.complete_latest(&callback(&state), with, |_, _| Ok(()));
            assert_eq!(got.map_err(drop), expected, "{what} {status}");
            assert_eq!(s.pending(), what == "again", "{what} {status}");
        }
    }

    #[test]
    fn a_failed_exchange_leaks_nothing_and_the_verifier_is_never_printed() {
        let s = setup();
        let q = s.begin(0);
        let stored = s.secrets.get(PENDING).unwrap().unwrap();
        let verifier = serde_json::from_str::<Pending>(&stored).unwrap().verifier;
        let post: PostForm = Arc::new(|_, _| Ok((400, r#"{"error":"invalid_grant"}"#.to_string())));
        let with = Completion {
            addon_id: APP,
            provider_id: "zeima",
            server_url: Some(SERVER),
            secrets: &s.secrets,
            post: &post,
            cache: &s.cache,
            now: 0,
        };
        let err = s
            .flow
            .complete(&callback(&q["state"]), with, |_, _| Ok(()))
            .unwrap_err();
        for secret in ["the-code", verifier.as_str(), q["state"].as_str()] {
            assert!(!err.contains(secret), "{err}");
        }
        assert!(!s.pending());
        let token: TokenResponse = serde_json::from_str(ANSWER).unwrap();
        let debug = format!("{token:?}");
        assert!(!debug.contains("secret"), "{debug}");
    }

    #[test]
    fn the_probe_asks_without_showing_anything() {
        let url = url::Url::parse(&probe_url(&provider()).unwrap()).unwrap();
        let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["prompt"], "none");
        assert_eq!(q["redirect_uri"], MOBILE_REDIRECT);
        assert_eq!(q["code_challenge_method"], "S256");
    }
}

// --------------------------------------------------------------------------
// Connecting and access tokens
// --------------------------------------------------------------------------

/// What a cached access token is for: add-on, provider, client id and token endpoint, so that another app
/// registration never gets a token of the previous one.
#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    addon_id: String,
    provider_id: String,
    client_id: String,
    token_url: String,
}

impl CacheKey {
    fn of(addon_id: &str, provider: &OAuthProvider) -> Self {
        Self {
            addon_id: addon_id.to_string(),
            provider_id: provider.id.clone(),
            client_id: provider.client_id.clone(),
            token_url: provider.token_url.clone(),
        }
    }
}

/// Access tokens in memory: key → (token, valid until ms).
#[derive(Default)]
pub struct TokenCache {
    tokens: Mutex<HashMap<CacheKey, (String, i64)>>,
    /// One refresh at a time. Refresh tokens are rotated (each is good once):
    /// when several requests find the cache empty together (at startup) and
    /// all refresh with the same token, all but the first are refused and the
    /// account would be disconnected.
    refreshing: Mutex<()>,
    /// How often each (add-on, provider) was revoked. A sign-in that was started before the latest time stores
    /// nothing. Changes only while `refreshing` is held.
    revocations: Mutex<HashMap<(String, String), u64>>,
}

impl TokenCache {
    fn get(&self, addon_id: &str, provider: &OAuthProvider, now: i64) -> Option<String> {
        let map = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&CacheKey::of(addon_id, provider))
            .filter(|(_, until)| *until > now)
            .map(|(token, _)| token.clone())
    }

    fn put(&self, addon_id: &str, provider: &OAuthProvider, token: &TokenResponse, now: i64) {
        let lifetime = token.expires_in.unwrap_or(DEFAULT_EXPIRES_IN_S) * 1000;
        let until = now + (lifetime - EXPIRY_MARGIN_MS).max(0);
        self.tokens.lock().unwrap_or_else(|e| e.into_inner()).insert(
            CacheKey::of(addon_id, provider),
            (token.access_token.clone(), until),
        );
    }

    pub fn forget(&self, addon_id: &str, provider_id: Option<&str>) {
        self.tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| !(k.addon_id == addon_id && provider_id.is_none_or(|id| id == k.provider_id)));
    }

    /// How often the provider's grant has been revoked.
    pub fn revocations(&self, addon_id: &str, provider_id: &str) -> u64 {
        let map = self.revocations.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&(addon_id.to_string(), provider_id.to_string()))
            .copied()
            .unwrap_or(0)
    }

    /// Deletes a provider's grant and its access tokens, after a refresh that may be running (which would store
    /// the rotated token again); a sign-in still running stores nothing. Blocks.
    pub fn revoke(&self, addon_id: &str, provider_id: &str, secrets: &dyn SecretStore) -> Result<(), String> {
        let _no_refresh = self.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        self.revoke_locked(addon_id, provider_id, secrets)
    }

    /// [`Self::revoke`], unless that happened since `seen` revocations (a grant stored now is a newer one).
    /// Returns whether it revoked. Blocks.
    pub fn revoke_unless_revoked_since(
        &self,
        addon_id: &str,
        provider_id: &str,
        seen: u64,
        secrets: &dyn SecretStore,
    ) -> Result<bool, String> {
        let _no_refresh = self.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        if self.revocations(addon_id, provider_id) != seen {
            return Ok(false);
        }
        self.revoke_locked(addon_id, provider_id, secrets)?;
        Ok(true)
    }

    fn revoke_locked(
        &self,
        addon_id: &str,
        provider_id: &str,
        secrets: &dyn SecretStore,
    ) -> Result<(), String> {
        *self
            .revocations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((addon_id.to_string(), provider_id.to_string()))
            .or_default() += 1;
        self.forget(addon_id, Some(provider_id));
        secrets.delete(&entry_name(addon_id, &secret_name(provider_id)))
    }
}

/// Signs in through the browser and stores the refresh token in the
/// keychain. `open` opens the URL in the browser; `cancel` ends the wait.
/// `before_store` sees the token first and can refuse it (nothing is stored).
/// Fails with `cancelled` and stores nothing if the account is revoked
/// meanwhile. Returns the account's [`TokenCache::revocations`] it was made
/// under.
#[allow(clippy::too_many_arguments)]
pub async fn connect(
    addon_id: &str,
    provider: &OAuthProvider,
    grant: &Grant,
    secrets: Arc<dyn SecretStore>,
    post: PostForm,
    cache: &Arc<TokenCache>,
    now: i64,
    open: impl FnOnce(&str) -> Result<(), String>,
    cancel: tokio::sync::oneshot::Receiver<()>,
    pages: &Pages,
    before_store: impl FnOnce(&TokenResponse) -> Result<(), String> + Send + 'static,
) -> Result<u64, String> {
    let revocations = cache.revocations(addon_id, &provider.id);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("could not open the sign-in port: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = redirect_uri(provider, port);
    let state = random_token(16);
    let verifier = random_token(48);
    open(&authorize_url(provider, &redirect, &state, &verifier)?)?;

    let code = tokio::select! {
        result = tokio::time::timeout(SIGN_IN_TIMEOUT, wait_for_code(&listener, &state, pages)) => {
            result.map_err(|_| "the sign-in timed out".to_string())??
        }
        _ = cancel => return Err("cancelled".into()),
    };
    drop(listener);

    let name = entry_name(addon_id, &secret_name(&provider.id));
    let provider_owned = provider.clone();
    let grant = grant.clone();
    let (addon, cache) = (addon_id.to_string(), cache.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let token =
            exchange_code(&post, &provider_owned, &code, &verifier, &redirect).map_err(|e| e.to_string())?;
        let refresh_token = token.refresh_token.as_deref().ok_or(
            "the provider sent no refresh token (scope offline_access, or for Google access_type = offline)",
        )?;
        let sealed = grant.seal(&provider_owned, refresh_token)?;
        let _no_refresh = cache.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        if cache.revocations(&addon, &provider_owned.id) != revocations {
            return Err("cancelled".to_string());
        }
        before_store(&token)?;
        secrets.set(&name, &sealed)?;
        cache.put(&addon, &provider_owned, &token, now);
        Ok(revocations)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A valid access token, refreshed with the stored refresh token when
/// needed. `None` if the account is not connected, the provider revoked
/// the grant (it is deleted), or the stored token belongs to another client
/// id or token endpoint (it is not sent; it is kept if it says what it was
/// issued to, deleted otherwise). Blocks.
pub fn access_token(
    addon_id: &str,
    provider: &OAuthProvider,
    grant: &Grant,
    secrets: &dyn SecretStore,
    post: &PostForm,
    cache: &TokenCache,
    now: i64,
) -> Result<Option<String>, String> {
    if let Some(token) = cache.get(addon_id, provider, now) {
        return Ok(Some(token));
    }
    let _one_at_a_time = cache.refreshing.lock().unwrap_or_else(|e| e.into_inner());
    // Whoever was ahead of us has refreshed already.
    if let Some(token) = cache.get(addon_id, provider, now) {
        return Ok(Some(token));
    }
    let name = entry_name(addon_id, &secret_name(&provider.id));
    // A second round only when another instance rotated the token meanwhile.
    for _ in 0..2 {
        let Some(stored) = secrets.get(&name)? else {
            return Ok(None);
        };
        let refresh_token = match grant.open(provider, &stored) {
            Opened::Token(token) => token,
            // Issued to another app registration: it goes nowhere.
            Opened::Foreign => return Ok(None),
            Opened::Unusable => {
                secrets.delete(&name)?;
                cache.forget(addon_id, Some(&provider.id));
                return Ok(None);
            }
        };
        match refresh(post, provider, &refresh_token) {
            Ok(token) => {
                // The new access token first: if keeping the rotated refresh
                // token fails, this session still works.
                cache.put(addon_id, provider, &token, now);
                // Providers may rotate the refresh token; the old one is dead then.
                if let Some(new) = token.refresh_token.as_deref().filter(|t| *t != refresh_token) {
                    let new = grant.seal(provider, new)?;
                    if secrets.set(&name, &new).is_err() {
                        secrets.set(&name, &new)?;
                    }
                }
                return Ok(Some(token.access_token));
            }
            Err(TokenError::Revoked(_)) => {
                // Only the token we used is dead; a newer one (stored by
                // another instance) is not ours to delete.
                if secrets.get(&name)?.as_deref() == Some(stored.as_str()) {
                    secrets.delete(&name)?;
                    return Ok(None);
                }
            }
            Err(TokenError::Other(e)) => return Err(format!("{}: {e}", provider.name)),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn address_classifier_rejects_special_ranges() {
        for bad in [
            "0.1.2.3",
            "192.0.0.9",
            "192.0.2.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.19.255.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "239.1.1.1",
            "240.0.0.1",
            "255.255.255.255",
            "100.127.0.1",
            "::",
            "::2",
            "::127.0.0.1",
            "::ffff:127.0.0.1",
            "::ffff:0.0.0.0",
            "2001::1",
            "2001:1ff::1",
            "2001:db8::1",
            "3fff::1",
            "3fff:fff::1",
            "2002::1",
            "ff02::1",
            "5f00::1",
        ] {
            assert!(!is_global(bad.parse().unwrap()), "{bad}");
        }
        for good in [
            "198.20.0.1",
            "100.128.0.1",
            "2001:200::1",
            "3fff:1000::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_global(good.parse().unwrap()), "{good}");
        }
    }

    /// Stands in for "public" in the tests below; the real classifier would not accept loopback. Both listeners are on
    /// 127.0.0.1 (other 127.x aliases do not exist on every OS) and differ by port.
    fn test_allowed(ip: std::net::IpAddr) -> bool {
        ip.is_loopback()
    }

    fn accepted(l: &TcpListener) -> bool {
        l.set_nonblocking(true).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        l.accept().is_ok()
    }

    /// The first lookup answers an allowed address, any later one an internal address. The POST must go to the
    /// address that was checked and never to the later answer.
    #[test]
    fn token_post_connects_only_to_the_checked_address() {
        let checked = TcpListener::bind("127.0.0.1:0").unwrap();
        let internal = TcpListener::bind("127.0.0.1:0").unwrap();
        let checked_addr = checked.local_addr().unwrap();
        let internal_addr = internal.local_addr().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let lookup: Lookup = Arc::new(move |_, _| {
            let addr: SocketAddr = if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                checked_addr
            } else {
                internal_addr
            };
            Ok(vec![addr])
        });
        let post = post_form_public_with(lookup, test_allowed);
        let url = format!("https://token.example.test:{}/token", checked_addr.port());
        let _ = post(&url, &[("code".into(), "secret-code".into())]);
        assert!(accepted(&checked), "the checked address was not used");
        assert!(
            !accepted(&internal),
            "connected to the address of a second lookup"
        );
    }

    /// A host with more addresses than ureq's list holds must not panic (the app aborts on panic).
    #[test]
    fn token_post_survives_more_addresses_than_the_list_holds() {
        let checked = TcpListener::bind("127.0.0.1:0").unwrap();
        let first = checked.local_addr().unwrap();
        let mut addrs = vec![first];
        addrs.extend(
            (1..=20u16).map(|i| SocketAddr::from(([127, 0, 0, 1], first.port().wrapping_add(i).max(1024)))),
        );
        let post = post_form_public_with(Arc::new(move |_, _| Ok(addrs.clone())), test_allowed);
        let url = format!("https://token.example.test:{}/token", first.port());
        let _ = post(&url, &[]);
        assert!(accepted(&checked), "the first address was not used");
    }

    #[test]
    fn token_post_refuses_internal_answers_without_connecting() {
        let internal = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = internal.local_addr().unwrap();
        let post = post_form_public_with(Arc::new(move |_, _| Ok(vec![addr])), is_global);
        let err = post(&format!("https://token.example.test:{}/", addr.port()), &[]).unwrap_err();
        assert_eq!(err, "the token endpoint is not on the public internet");
        assert!(!accepted(&internal));
        let err = post("http://token.example.test/", &[]).unwrap_err();
        assert_eq!(err, "the token endpoint must be https");
    }
    #[test]
    fn only_public_addresses_are_global() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_global(bad.parse().unwrap()), "{bad}");
        }
        for good in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_global(good.parse().unwrap()), "{good}");
        }
    }

    use super::*;
    use crate::secrets::MemorySecrets;

    fn provider() -> OAuthProvider {
        OAuthProvider {
            id: "ms".into(),
            name: "Microsoft 365".into(),
            auth_url: "https://login.example.com/authorize?tenant=common".into(),
            token_url: "https://login.example.com/token".into(),
            client_id: "client-1".into(),
            client_secret: None,
            scopes: vec!["offline_access".into(), "Calendars.Read".into()],
            auth_params: [("prompt".to_string(), "select_account".to_string())].into(),
            redirect_host: None,
            configurable: None,
        }
    }

    /// The add-on grant of [`provider`] as it is packaged.
    fn grant() -> Grant {
        Grant::Addon {
            packaged: Some(Binding::of(&provider())),
        }
    }

    /// A stored value bound to [`provider`].
    fn bound(refresh_token: &str) -> String {
        grant().seal(&provider(), refresh_token).unwrap()
    }

    fn pages() -> Pages {
        Pages {
            success: "ok".into(),
            failure: "failed".into(),
        }
    }

    /// Records requests and answers with `responses` in order.
    /// Forms sent to the fake token endpoint.
    type Sent = Arc<Mutex<Vec<HashMap<String, String>>>>;

    fn fake_post(responses: Vec<(u16, &str)>) -> (PostForm, Sent) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let responses = Mutex::new(
            responses
                .into_iter()
                .map(|(s, b)| (s, b.to_string()))
                .collect::<Vec<_>>(),
        );
        let post: PostForm = Arc::new(move |url, form| {
            assert_eq!(url, "https://login.example.com/token");
            log.lock().unwrap().push(form.iter().cloned().collect());
            Ok(responses.lock().unwrap().remove(0))
        });
        (post, seen)
    }

    #[test]
    fn pkce_challenge_matches_rfc_7636() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(random_token(48).len(), 64);
    }

    #[test]
    fn authorize_url_carries_the_flow_parameters() {
        let url = authorize_url(&provider(), "http://127.0.0.1:4711", "st", "verifier").unwrap();
        let parsed = url::Url::parse(&url).unwrap();
        let q: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(q["tenant"], "common");
        assert_eq!(q["prompt"], "select_account");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "client-1");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:4711");
        assert_eq!(q["state"], "st");
        assert_eq!(q["code_challenge"], challenge("verifier"));
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["scope"], "offline_access Calendars.Read");
    }

    /// The browser side: follows the redirect like a provider would.
    async fn browser(url: String, code: Option<&'static str>) {
        let parsed = url::Url::parse(&url).unwrap();
        let q: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        let redirect = url::Url::parse(&q["redirect_uri"]).unwrap();
        let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
        let get = |query: String| {
            let addr = addr.clone();
            async move {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                s.write_all(format!("GET /?{query} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).await.unwrap();
                out
            }
        };
        // A stray request (other tab, wrong state) is ignored.
        assert!(get("code=evil&state=other".into())
            .await
            .starts_with("HTTP/1.1 404"));
        let answer = match code {
            Some(code) => get(format!("code={code}&state={}", q["state"])).await,
            None => get(format!("error=access_denied&state={}", q["state"])).await,
        };
        assert!(answer.starts_with("HTTP/1.1 200"));
    }

    #[tokio::test]
    async fn connect_runs_the_flow_and_stores_the_refresh_token() {
        let secrets = Arc::new(MemorySecrets::default());
        let (post, seen) = fake_post(vec![(
            200,
            r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600}"#,
        )]);
        let cache = Arc::new(TokenCache::default());
        let (_tx, cancel) = tokio::sync::oneshot::channel();
        let mut url = String::new();
        let open = |u: &str| {
            url = u.to_string();
            tokio::spawn(browser(u.to_string(), Some("the-code")));
            Ok(())
        };
        connect(
            "dev.a",
            &provider(),
            &grant(),
            secrets.clone(),
            post,
            &cache,
            1_000,
            open,
            cancel,
            &pages(),
            |_| Ok(()),
        )
        .await
        .unwrap();

        let form = &seen.lock().unwrap()[0];
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(form["code"], "the-code");
        assert_eq!(challenge(&form["code_verifier"]), {
            let q: HashMap<_, _> = url::Url::parse(&url)
                .unwrap()
                .query_pairs()
                .into_owned()
                .collect();
            q["code_challenge"].clone()
        });
        assert!(form["redirect_uri"].starts_with("http://127.0.0.1:"));
        // Stored with what it was issued to.
        let stored: serde_json::Value =
            serde_json::from_str(&secrets.get("addon:dev.a:oauth:ms").unwrap().unwrap()).unwrap();
        assert_eq!(
            stored,
            serde_json::json!({
                "v": 1,
                "rt": "rt-1",
                "client_id": "client-1",
                "token_url": "https://login.example.com/token",
            })
        );
        assert_eq!(cache.get("dev.a", &provider(), 2_000).as_deref(), Some("at-1"));
    }

    #[tokio::test]
    async fn a_denied_sign_in_stores_nothing() {
        let secrets = Arc::new(MemorySecrets::default());
        let (post, seen) = fake_post(vec![]);
        let (_tx, cancel) = tokio::sync::oneshot::channel();
        let open = |u: &str| {
            tokio::spawn(browser(u.to_string(), None));
            Ok(())
        };
        let err = connect(
            "dev.a",
            &provider(),
            &grant(),
            secrets.clone(),
            post,
            &Arc::default(),
            0,
            open,
            cancel,
            &pages(),
            |_| Ok(()),
        )
        .await
        .unwrap_err();
        assert_eq!(err, "access_denied");
        assert!(seen.lock().unwrap().is_empty());
        assert!(secrets.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_can_be_cancelled() {
        let (post, _) = fake_post(vec![]);
        let (tx, cancel) = tokio::sync::oneshot::channel();
        tx.send(()).unwrap();
        let err = connect(
            "dev.a",
            &provider(),
            &grant(),
            Arc::new(MemorySecrets::default()),
            post,
            &Arc::default(),
            0,
            |_| Ok(()),
            cancel,
            &pages(),
            |_| Ok(()),
        )
        .await
        .unwrap_err();
        assert_eq!(err, "cancelled");
    }

    #[test]
    fn access_tokens_are_cached_refreshed_and_dropped_when_revoked() {
        let secrets = MemorySecrets::default();
        let cache = TokenCache::default();
        let p = provider();
        let (post, seen) = fake_post(vec![
            (
                200,
                r#"{"access_token":"at-2","refresh_token":"rt-2","expires_in":120}"#,
            ),
            (400, r#"{"error":"invalid_grant","error_description":"expired"}"#),
        ]);
        // Not connected.
        assert_eq!(
            access_token("dev.a", &p, &grant(), &secrets, &post, &cache, 0).unwrap(),
            None
        );

        secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
        assert_eq!(
            access_token("dev.a", &p, &grant(), &secrets, &post, &cache, 0)
                .unwrap()
                .as_deref(),
            Some("at-2")
        );
        assert_eq!(seen.lock().unwrap()[0]["refresh_token"], "rt-1");
        // Rotated refresh token is kept, with the binding.
        assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), Some(bound("rt-2")));
        // Cached until a minute before it expires (120 s).
        assert_eq!(
            access_token("dev.a", &p, &grant(), &secrets, &post, &cache, 59_000)
                .unwrap()
                .as_deref(),
            Some("at-2")
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
        // Expired and the grant revoked: disconnected.
        assert_eq!(
            access_token("dev.a", &p, &grant(), &secrets, &post, &cache, 61_000).unwrap(),
            None
        );
        assert_eq!(seen.lock().unwrap()[1]["refresh_token"], "rt-2");
        assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), None);
    }

    /// Many requests at once with an empty cache (the app's start): the refresh
    /// token is good once, so exactly one of them may use it.
    #[test]
    fn parallel_requests_refresh_once_and_stay_connected() {
        let secrets = Arc::new(MemorySecrets::default());
        secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
        let cache = Arc::new(TokenCache::default());
        let used = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = used.clone();
        let post: PostForm = Arc::new(move |_, form| {
            let token = form.iter().find(|(k, _)| k == "refresh_token").unwrap().1.clone();
            let mut used = log.lock().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            // Rotation: each refresh token works once.
            if used.contains(&token) || token != "rt-1" && token != "rt-2" {
                return Ok((400, r#"{"error":"invalid_grant"}"#.to_string()));
            }
            used.push(token);
            Ok((
                200,
                r#"{"access_token":"at-2","refresh_token":"rt-2","expires_in":300}"#.to_string(),
            ))
        });
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (secrets, cache, post) = (secrets.clone(), cache.clone(), post.clone());
                std::thread::spawn(move || {
                    access_token("dev.a", &provider(), &grant(), secrets.as_ref(), &post, &cache, 0)
                })
            })
            .collect();
        for t in threads {
            assert_eq!(t.join().unwrap().unwrap().as_deref(), Some("at-2"));
        }
        assert_eq!(used.lock().unwrap().len(), 1);
        assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), Some(bound("rt-2")));
    }

    /// An instance that lost the race to rotate must not delete the winner's token.
    #[test]
    fn a_revoked_old_token_does_not_delete_a_newer_one() {
        let secrets = MemorySecrets::default();
        secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
        let swapped = Arc::new(Mutex::new(false));
        let handle = swapped.clone();
        let store = Arc::new(secrets);
        let inner = store.clone();
        // The first refresh is refused, and meanwhile "another instance" stored rt-9.
        let post: PostForm = Arc::new(move |_, form| {
            let token = form.iter().find(|(k, _)| k == "refresh_token").unwrap().1.clone();
            if token == "rt-1" {
                inner.set("addon:dev.a:oauth:ms", "rt-9").unwrap();
                *handle.lock().unwrap() = true;
                return Ok((400, r#"{"error":"invalid_grant"}"#.to_string()));
            }
            Ok((200, r#"{"access_token":"at-9","expires_in":300}"#.to_string()))
        });
        let got = access_token(
            "dev.a",
            &provider(),
            &grant(),
            store.as_ref(),
            &post,
            &TokenCache::default(),
            0,
        )
        .unwrap();
        assert_eq!(got.as_deref(), Some("at-9"));
        assert_eq!(
            store.get("addon:dev.a:oauth:ms").unwrap().as_deref(),
            Some("rt-9")
        );
        assert!(*swapped.lock().unwrap());
    }

    #[test]
    fn other_token_errors_keep_the_account() {
        let secrets = MemorySecrets::default();
        secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
        let (post, _) = fake_post(vec![(503, "busy")]);
        let cache = TokenCache::default();
        let err = access_token("dev.a", &provider(), &grant(), &secrets, &post, &cache, 0).unwrap_err();
        assert_eq!(err, "Microsoft 365: token endpoint answered 503");
        assert!(secrets.get("addon:dev.a:oauth:ms").unwrap().is_some());
    }

    fn must_not_post() -> PostForm {
        Arc::new(|url, _| panic!("a request to {url}"))
    }

    /// A call that still holds the previous registration must not delete the grant a new sign-in stored.
    #[test]
    fn a_grant_of_another_registration_is_kept_and_not_sent() {
        let other_client = OAuthProvider {
            client_id: "client-2".into(),
            ..provider()
        };
        let other_tenant = OAuthProvider {
            token_url: "https://login.example.com/contoso.com/token".into(),
            ..provider()
        };
        let other_grant = |p: &OAuthProvider| grant().seal(p, "rt-1").unwrap();
        for stored in [other_grant(&other_client), other_grant(&other_tenant)] {
            let secrets = MemorySecrets::default();
            secrets.set("addon:dev.a:oauth:ms", &stored).unwrap();
            let cache = TokenCache::default();
            let newer = OAuthProvider {
                client_id: "client-newer".into(),
                ..provider()
            };
            let token = serde_json::from_str(r#"{"access_token":"at-newer"}"#).unwrap();
            cache.put("dev.a", &newer, &token, 0);
            let got = access_token(
                "dev.a",
                &provider(),
                &grant(),
                &secrets,
                &must_not_post(),
                &cache,
                0,
            );
            assert_eq!(got.unwrap(), None, "{stored}");
            assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), Some(stored));
            assert_eq!(cache.get("dev.a", &newer, 0).as_deref(), Some("at-newer"));
        }
    }

    #[test]
    fn an_unreadable_grant_is_deleted_without_a_request() {
        for stored in [
            bound("rt-1").replace("\"v\":1", "\"v\":2"),
            "{not json".to_string(),
        ] {
            let secrets = MemorySecrets::default();
            secrets.set("addon:dev.a:oauth:ms", &stored).unwrap();
            let cache = TokenCache::default();
            let got = access_token(
                "dev.a",
                &provider(),
                &grant(),
                &secrets,
                &must_not_post(),
                &cache,
                0,
            );
            assert_eq!(got.unwrap(), None, "{stored}");
            assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), None, "{stored}");
        }
    }

    /// A bare token is the packaged registration's; with another one, or none packaged, it goes nowhere.
    #[test]
    fn a_bare_token_belongs_to_the_packaged_values() {
        let entered = OAuthProvider {
            client_id: "client-2".into(),
            ..provider()
        };
        for (provider, grant) in [
            (entered.clone(), grant()),
            (entered, Grant::Addon { packaged: None }),
            (provider(), Grant::Addon { packaged: None }),
        ] {
            let secrets = MemorySecrets::default();
            secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
            let got = access_token(
                "dev.a",
                &provider,
                &grant,
                &secrets,
                &must_not_post(),
                &TokenCache::default(),
                0,
            );
            assert_eq!(got.unwrap(), None);
            assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), None);
        }
        // With the packaged values it works (and the account's token stays bare when rotated).
        let answer = r#"{"access_token":"at","refresh_token":"rt-2","expires_in":300}"#;
        for (grant, kept) in [(grant(), bound("rt-2")), (Grant::Account, "rt-2".to_string())] {
            let secrets = MemorySecrets::default();
            secrets.set("addon:dev.a:oauth:ms", "rt-1").unwrap();
            let (post, seen) = fake_post(vec![(200, answer)]);
            let cache = TokenCache::default();
            let got = access_token("dev.a", &provider(), &grant, &secrets, &post, &cache, 0).unwrap();
            assert_eq!(got.as_deref(), Some("at"));
            assert_eq!(seen.lock().unwrap()[0]["refresh_token"], "rt-1");
            assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), Some(kept));
        }
    }

    #[test]
    fn another_registration_gets_no_cached_token_and_revoking_removes_everything() {
        let secrets = MemorySecrets::default();
        secrets.set("addon:dev.a:oauth:ms", &bound("rt-1")).unwrap();
        let (post, _) = fake_post(vec![(200, r#"{"access_token":"at","expires_in":3600}"#)]);
        let cache = TokenCache::default();
        access_token("dev.a", &provider(), &grant(), &secrets, &post, &cache, 0).unwrap();
        assert_eq!(cache.get("dev.a", &provider(), 0).as_deref(), Some("at"));
        let entered = OAuthProvider {
            client_id: "client-2".into(),
            ..provider()
        };
        assert_eq!(cache.get("dev.a", &entered, 0), None);
        cache.revoke("dev.a", "ms", &secrets).unwrap();
        assert_eq!(cache.get("dev.a", &provider(), 0), None);
        assert_eq!(secrets.get("addon:dev.a:oauth:ms").unwrap(), None);
    }

    /// Disconnecting (or uninstalling) while the code is being exchanged: nothing may be stored afterwards.
    #[tokio::test]
    async fn a_sign_in_revoked_during_the_exchange_stores_nothing() {
        let secrets = Arc::new(MemorySecrets::default());
        let cache = Arc::new(TokenCache::default());
        let (during, store) = (cache.clone(), secrets.clone());
        let post: PostForm = Arc::new(move |_, _| {
            during.revoke("dev.a", "ms", store.as_ref()).unwrap();
            Ok((
                200,
                r#"{"access_token":"at-1","refresh_token":"rt-1"}"#.to_string(),
            ))
        });
        let (_tx, cancel) = tokio::sync::oneshot::channel();
        let open = |u: &str| {
            tokio::spawn(browser(u.to_string(), Some("the-code")));
            Ok(())
        };
        let result = connect(
            "dev.a",
            &provider(),
            &grant(),
            secrets.clone(),
            post,
            &cache,
            0,
            open,
            cancel,
            &pages(),
            |_| Ok(()),
        )
        .await;
        assert_eq!(result.err().as_deref(), Some("cancelled"));
        assert!(secrets.0.lock().unwrap().is_empty());
        assert_eq!(cache.get("dev.a", &provider(), 0), None);
    }

    #[tokio::test]
    async fn the_sign_in_uses_the_entered_client_id_and_tenant() {
        let manifest = zeima_core::addon::AddonManifest::parse(
            "id = \"com.example.poc\"\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"x\"\nwasm = \"a.wasm\"\npermissions = [\"network\"]\nallowed_hosts = [\"api.example.com\"]\n[[oauth]]\nid = \"ms\"\nname = \"M\"\nauth_url = \"https://login.example.com/{tenant}/authorize\"\ntoken_url = \"https://login.example.com/{tenant}/token\"\n[oauth.configurable]\nclient_id = true\ntenant = { default = \"common\" }\n",
        )
        .unwrap();
        assert_eq!(
            AddonProvider::resolve(&manifest.oauth[0], &OAuthConfig::default()),
            None
        );
        let config = OAuthConfig {
            client_id: "12345678-90ab-cdef-1234-567890abcdef".into(),
            tenant: Some("contoso.com".into()),
        };
        let account = AddonProvider::resolve(&manifest.oauth[0], &config).unwrap();
        // Nothing is packaged, so a bare token belongs to nothing.
        assert_eq!(account.grant, Grant::Addon { packaged: None });
        let url = authorize_url(&account.provider, "http://127.0.0.1:1", "s", "v").unwrap();
        let url = url::Url::parse(&url).unwrap();
        assert_eq!(url.path(), "/contoso.com/authorize");
        let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], config.client_id);
    }
}
