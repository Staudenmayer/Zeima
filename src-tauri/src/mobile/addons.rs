//! Mobile stand-in for `addons.rs`: no add-on host (iOS forbids the JIT it needs). What is left is the
//! state the account sign-in and the organization calls share with it.

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::oauth::{PostForm, TokenCache};
use crate::secrets::{Keychain, Secrets};

#[derive(Default)]
pub struct Addons {
    /// OAuth access tokens, in memory only.
    pub tokens: Arc<TokenCache>,
    /// Held while the signed-in account is recorded.
    pub identity_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Addons {
    pub fn cancel_sign_in(&self, _id: &str) {}

    pub async fn dispatch_app_event(
        &self,
        _core: &zeima_core::Core,
        _workspace: &str,
        _hook: &str,
        _fields: serde_json::Value,
    ) {
    }

    pub async fn tick(&self, _now: i64, _tz: chrono_tz::Tz) -> bool {
        false
    }
}

pub struct HostServices {
    pub secrets: Secrets,
    pub post_form: PostForm,
    pub tokens: Arc<TokenCache>,
}

impl HostServices {
    pub fn for_app(app: &AppHandle) -> Self {
        Self {
            secrets: Arc::new(Keychain),
            post_form: crate::oauth::http_post_form(),
            tokens: app.state::<Addons>().tokens.clone(),
        }
    }
}

pub fn apply_identity(_app: &AppHandle) {}
