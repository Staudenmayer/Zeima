//! Sign-in on a phone: the browser tab is opened here, and the answer comes back later as a deep link,
//! possibly to a new process (the system may end the app while the browser is in front). The flow itself
//! is `oauth::RedirectFlow`; this connects it to the app.
//!
//! The answer's address carries the authorization code: it is never logged or shown.

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_deep_link::DeepLinkExt;

use crate::account::{self, AccountStatus, ACCOUNT_ID};
use crate::addons::{Addons, HostServices};
use crate::commands::{CmdError, CmdResult};
use crate::oauth::{self, RedirectFlow};
use crate::secrets::{Keychain, SecretStore};
use crate::state::AppState;

const PROVIDER_ID: &str = "zeima";
/// What the account page listens to.
const CHANGED_EVENT: &str = "account-changed";

/// Managed from the start of the app: an address can arrive before `setup` has run.
#[derive(Default)]
pub struct SignIn {
    flow: Arc<RedirectFlow>,
    /// Addresses the app was opened with and has not looked at yet.
    opened: Mutex<Vec<String>>,
    /// Held while they are dealt with, so that the status is read afterwards.
    completing: tokio::sync::Mutex<()>,
    /// The address the app was started with, looked at once.
    launch: tokio::sync::OnceCell<()>,
    error: Mutex<Option<CmdError>>,
}

#[derive(Clone, serde::Serialize)]
struct Changed {
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<CmdError>,
}

pub fn setup(app: &AppHandle) {
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        opened(&handle, event.urls().iter().map(ToString::to_string));
    });
}

/// The app was opened with these addresses. This comes from two places: the deep-link plugin, and the
/// window system itself (`RunEvent::Opened`), which is the only one to see it when the system had ended
/// the app and starts it again for the browser's answer: Android then recreates the activity with its
/// first intent and delivers the answer before the plugin is loaded.
pub fn opened(app: &AppHandle, urls: impl Iterator<Item = String>) {
    app.state::<SignIn>()
        .opened
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(urls);
    // Before `setup` has finished there is nothing to finish a sign-in with; `settle` takes them later.
    if app.try_state::<AppState>().is_some() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { drain(&app).await });
    }
}

async fn drain(app: &AppHandle) {
    let sign_in = app.state::<SignIn>();
    let _one_at_a_time = sign_in.completing.lock().await;
    let urls = std::mem::take(&mut *sign_in.opened.lock().unwrap_or_else(|e| e.into_inner()));
    for url in urls {
        answer(app, url).await;
    }
}

#[cfg(target_os = "ios")]
pub fn forget_leftover_session() {
    for name in [
        crate::secrets::entry_name(ACCOUNT_ID, &oauth::secret_name(PROVIDER_ID)),
        crate::secrets::entry_name(ACCOUNT_ID, "oauth-pending"),
    ] {
        if let Err(err) = Keychain.delete(&name) {
            eprintln!("{err}");
        }
    }
}

/// Deals with the address the app was started with (the plugin does not send that one as an event) and
/// with what else has arrived, and waits for an answer being dealt with.
pub async fn settle(app: &AppHandle) {
    let sign_in = app.state::<SignIn>();
    sign_in
        .launch
        .get_or_init(|| async {
            let handle = app.clone();
            let urls = tauri::async_runtime::spawn_blocking(move || handle.deep_link().get_current()).await;
            if let Ok(Ok(Some(urls))) = urls {
                opened(app, urls.iter().map(ToString::to_string));
            }
        })
        .await;
    drain(app).await;
}

pub fn last_error(app: &AppHandle) -> Option<CmdError> {
    let sign_in = app.state::<SignIn>();
    let error = sign_in.error.lock().unwrap_or_else(|e| e.into_inner());
    error.clone()
}

fn set_error(app: &AppHandle, value: Option<CmdError>) {
    let sign_in = app.state::<SignIn>();
    *sign_in.error.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

/// An address the app was opened with. Anything that is not the answer to the waiting sign-in does
/// nothing.
async fn answer(app: &AppHandle, url: String) {
    let sign_in = app.state::<SignIn>();
    let state = app.state::<AppState>();
    let Ok(server) = account::server_url(&state).await else {
        return;
    };
    let services = HostServices::for_app(app);
    let core = state.core.clone();
    let lock = app.state::<Addons>().identity_lock.clone();
    let flow = sign_in.flow.clone();
    let now = state.core.now_ms();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let with = oauth::Completion {
            addon_id: ACCOUNT_ID,
            provider_id: PROVIDER_ID,
            server_url: server.as_deref(),
            secrets: services.secrets.as_ref(),
            post: &services.post_form,
            cache: &services.tokens,
            now,
        };
        flow.complete_latest(&url, with, |token, issuer| {
            account::identity_before_store(core, lock, issuer.to_string())(token)
        })
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let error = match result {
        Ok(false) => return,
        Ok(true) => None,
        Err(e) if e == "cancelled" => Some(CmdError::other("cancelled", e)),
        Err(e) => Some(CmdError::other("oauth", e)),
    };
    set_error(app, error.clone());
    crate::addons::apply_identity(app);
    if error.is_none() {
        crate::sync::after_sign_in(app);
    }
    let _ = app.emit(CHANGED_EVENT, Changed { error });
}

/// Whether the sign-in service refuses the phone client outright (its setup is older than the server's).
fn refused(provider: &zeima_core::addon::OAuthProvider) -> Result<bool, String> {
    let url = oauth::probe_url(provider)?;
    let agent: ureq::Agent = crate::http::config(std::time::Duration::from_secs(15))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into();
    // Anything but a refusal, a failed request included: the browser shows it.
    Ok(agent
        .get(&url)
        .call()
        .is_ok_and(|response| response.status().as_u16() == 400))
}

/// Opens the sign-in page and returns at once; `account-changed` reports the outcome.
#[cfg(target_os = "android")]
pub async fn start(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AccountStatus> {
    // A cancel, sign-out or another start from here on makes this one stop.
    let flow = app.state::<SignIn>().flow.clone();
    let asked = flow.generation();
    let server = account::server_url(&state)
        .await?
        .ok_or_else(|| CmdError::other("validation", "choose a server first"))?;
    set_error(&app, None);
    let probe = server.clone();
    let (discovery, provider, too_old) = tauri::async_runtime::spawn_blocking(move || {
        let (discovery, oidc) = account::discover(&probe).map_err(|e| CmdError::other("server", e))?;
        let provider = account::provider(&discovery, &oidc);
        let too_old = discovery.mobile_client_id.is_none()
            || refused(&provider).map_err(|e| CmdError::other("oauth", e))?;
        Ok::<_, CmdError>((discovery, provider, too_old))
    })
    .await
    .map_err(|e| CmdError::other("io", e))??;
    if too_old {
        return Err(CmdError::other(
            "server_needs_update",
            "this server does not support signing in from the app yet",
        ));
    }
    let core = state.core.clone();
    let now = core.now_ms();
    let issuer = discovery.issuer.clone();
    let signing = flow.clone();
    let chosen = server.clone();
    let (url, own) = tauri::async_runtime::spawn_blocking(move || {
        signing
            .begin(ACCOUNT_ID, &provider, &chosen, &issuer, &Keychain, now, asked)
            .map_err(|e| match e.as_str() {
                "cancelled" => CmdError::other("cancelled", e),
                _ => CmdError::other("keychain", e),
            })
    })
    .await
    .map_err(|e| CmdError::other("io", e))??;
    if flow.generation() != own {
        return Err(CmdError::other("cancelled", "cancelled"));
    }
    if let Err(e) = crate::trust::open_sign_in(&app, &url) {
        tauri::async_runtime::spawn_blocking(move || flow.cancel_own(ACCOUNT_ID, own, &Keychain))
            .await
            .map_err(|e| CmdError::other("io", e))?
            .map_err(|e| CmdError::other("keychain", e))?;
        return Err(CmdError::other("unavailable", e));
    }
    Ok(AccountStatus {
        server_url: Some(server),
        signed_in: false,
        user: None,
        sign_in_error: None,
    })
}

/// Forgets a waiting sign-in.
pub async fn cancel(app: &AppHandle) -> CmdResult<()> {
    let sign_in = app.state::<SignIn>();
    let flow = sign_in.flow.clone();
    set_error(app, None);
    tauri::async_runtime::spawn_blocking(move || flow.cancel(ACCOUNT_ID, &Keychain as &dyn SecretStore))
        .await
        .map_err(|e| CmdError::other("io", e))?
        .map_err(|e| CmdError::other("keychain", e))
}
