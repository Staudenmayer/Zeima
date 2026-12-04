//! The person's rights in an organization, for the MCP catalogue tools (docs/mcp-design.md §13.5).
//!
//! The Tauri commands do not authorize anything locally: the UI hides buttons (`workspaces.can`) and the sync
//! server rejects what the role does not allow (`server/src/modules/sync/orgrules.ts`, `checkRights`). An AI
//! client has no UI to hide anything, so this repeats the server's rule before a catalogue change is made:
//!
//! - a change of a shared table (project, activity, tag, cost center) needs the matching `*.write` or `*.delete`
//!   right with scope exactly `org` (the server's `can()` without an owner: `own` and `group` fail);
//! - a project's manager may edit it (not delete it): the server's "a project's manager runs it";
//! - reading projects or cost centers needs the `*.read` right in any scope.
//!
//! The rights come from `GET /v1/me`. They are cached for [`FRESH`]; when the server cannot be reached a copy up to
//! [`OFFLINE_GRACE`] old is used, otherwise the check fails closed. The cache is keyed by account and
//! organization, and cleared on sign-out, when the account or the server changes and when a workspace is removed.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::Deserialize;
use tauri::{AppHandle, Manager};
use zeima_mcp::types::{CatalogueRes, OrgNeed};
use zeima_mcp::ToolError;

/// How long the rights of an organization are used without asking the server again.
pub const FRESH: Duration = Duration::from_secs(60);
/// How old a copy may be when the server cannot be reached.
pub const OFFLINE_GRACE: Duration = Duration::from_secs(15 * 60);

pub fn unconfirmed() -> ToolError {
    ToolError::invalid("Zeima could not confirm your role in the organization. Try again when online.")
}

/// What `GET /v1/me` says about the signed-in account.
#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    /// The account id (Keycloak `sub`), the id the organization workspaces act as.
    pub id: String,
    #[serde(default)]
    pub orgs: Vec<MeOrg>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MeOrg {
    pub id: String,
    /// Action (`project.write`) to scope (`own`, `group`, `org`).
    #[serde(default)]
    pub permissions: HashMap<String, String>,
}

/// Why the rights could not be fetched. Only [`FetchError::Unreachable`] allows the offline grace: when the server
/// answered and said no, a cached copy is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// No answer: network, DNS, timeout, a 5xx.
    Unreachable,
    /// The server answered and refused (401, 403, another 4xx), the answer was unreadable, or it was for another
    /// account.
    Refused,
}

#[async_trait]
pub trait RightsSource: Send + Sync {
    async fn fetch(&self) -> Result<Me, FetchError>;
}

/// Sorts a failure of `registry::get_json` by its message: "could not reach the server" and "the server answered
/// 5xx" are unreachable; any other status or an unreadable body is a refusal.
pub fn classify(message: &str) -> FetchError {
    if message.contains("could not reach the server") {
        return FetchError::Unreachable;
    }
    match message
        .split("the server answered ")
        .nth(1)
        .and_then(|rest| rest.get(..3))
        .and_then(|n| n.parse::<u16>().ok())
    {
        Some(status) if status >= 500 => FetchError::Unreachable,
        _ => FetchError::Refused,
    }
}

/// The signed-in account's server.
pub struct ServerRights(pub AppHandle);

#[async_trait]
impl RightsSource for ServerRights {
    async fn fetch(&self) -> Result<Me, FetchError> {
        // No server address or token (signed out): nothing to confirm with. A failure to find the server or to
        // refresh the token is treated as no answer (offline).
        let (api, token) = match crate::registry::session(&self.0).await {
            Ok(Some(s)) => s,
            Ok(None) => return Err(FetchError::Refused),
            Err(_) => return Err(FetchError::Unreachable),
        };
        crate::registry::get_json::<Me>(&api, "/v1/me", &token)
            .await
            .map_err(|e| classify(&e.message))
    }
}

struct Entry {
    at: Instant,
    permissions: HashMap<String, String>,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<(String, String), Entry>,
    /// Bumped by `clear`: an answer that was fetched before is not stored.
    generation: u64,
}

/// The cache of rights, by (account id, organization id).
#[derive(Default)]
pub struct OrgRights {
    inner: Mutex<Inner>,
}

impl OrgRights {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything (sign-out, another account or server, a removed workspace).
    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.entries.clear();
        inner.generation += 1;
    }

    fn forget(&self, key: &(String, String), generation: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.generation == generation {
            inner.entries.remove(key);
        }
    }

    /// The scope the account `account` has for `action` in organization `org`; `None` if its role does not have
    /// the action. `Err` when the rights cannot be confirmed: no answer from the server and no copy within
    /// [`OFFLINE_GRACE`], or an answer for another account than the workspace acts as.
    pub async fn scope(
        &self,
        source: &dyn RightsSource,
        account: &str,
        org: &str,
        action: &str,
        now: Instant,
    ) -> Result<Option<String>, ToolError> {
        let key = (account.to_string(), org.to_string());
        let (stale, generation) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match inner.entries.get(&key) {
                Some(e) if now.saturating_duration_since(e.at) < FRESH => {
                    return Ok(e.permissions.get(action).cloned());
                }
                Some(e) => (Some((e.at, e.permissions.get(action).cloned())), inner.generation),
                None => (None, inner.generation),
            }
        };
        match source.fetch().await {
            Ok(me) if me.id == account => {
                let mut found = None;
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let mut seen_org = false;
                for o in me.orgs {
                    if o.id == org {
                        seen_org = true;
                        found = o.permissions.get(action).cloned();
                    }
                    if inner.generation == generation {
                        inner.entries.insert(
                            (account.to_string(), o.id),
                            Entry {
                                at: now,
                                permissions: o.permissions,
                            },
                        );
                    }
                }
                if !seen_org && inner.generation == generation {
                    // Not a member (any more): remembered as having no rights.
                    inner.entries.insert(
                        key,
                        Entry {
                            at: now,
                            permissions: HashMap::new(),
                        },
                    );
                }
                Ok(found)
            }
            // The server knows another account than the one this workspace acts as: not its rights, and a copy
            // is not used either.
            Ok(_) => {
                self.forget(&key, generation);
                Err(unconfirmed())
            }
            Err(FetchError::Refused) => {
                self.forget(&key, generation);
                Err(unconfirmed())
            }
            Err(FetchError::Unreachable) => match stale {
                Some((at, scope)) if now.saturating_duration_since(at) <= OFFLINE_GRACE => Ok(scope),
                _ => Err(unconfirmed()),
            },
        }
    }
}

/// The server's action for a change, the same table as `orgrules.ts` (`SHARED`): activities fall under `policy`.
pub fn action_of(what: CatalogueRes, verb: &str) -> String {
    let kind = match what {
        CatalogueRes::Project => "project",
        CatalogueRes::Activity => "policy",
        CatalogueRes::Tag => "tag",
        CatalogueRes::CostCenter => "cost_center",
    };
    format!("{kind}.{verb}")
}

/// The right an explicit catalogue read needs in an organization; `None`: any member may.
pub fn read_action(what: CatalogueRes) -> Option<String> {
    match what {
        CatalogueRes::Project => Some("project.read".into()),
        CatalogueRes::CostCenter => Some("cost_center.read".into()),
        CatalogueRes::Activity | CatalogueRes::Tag => None,
    }
}

/// What the need asks of the role: the action name, whether any scope will do, and whether the manager exception
/// (an edit of a project the person runs) can stand in for it.
pub struct Requirement {
    pub action: Option<String>,
    pub any_scope: bool,
    pub manager_may: bool,
}

pub fn requirement(need: &OrgNeed) -> Requirement {
    match need {
        OrgNeed::Read(what) => Requirement {
            action: read_action(*what),
            any_scope: true,
            manager_may: false,
        },
        OrgNeed::Write { what, id } => Requirement {
            action: Some(action_of(*what, "write")),
            any_scope: false,
            manager_may: *what == CatalogueRes::Project && id.is_some(),
        },
        OrgNeed::Delete(what) => Requirement {
            action: Some(action_of(*what, "delete")),
            any_scope: false,
            manager_may: false,
        },
    }
}

/// The rule, given the scope the role has for the action (`None`: none) and whether the person manages the
/// project being edited.
pub fn allowed(req: &Requirement, scope: Option<&str>, is_manager: bool) -> bool {
    if req.action.is_none() {
        return true;
    }
    let by_role = if req.any_scope {
        scope.is_some()
    } else {
        scope == Some("org")
    };
    by_role || (req.manager_may && is_manager)
}

/// Clears the cache (if the MCP server is set up).
pub fn forget(app: &AppHandle) {
    if let Some(rights) = app.try_state::<OrgRights>() {
        rights.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;

    struct Fake {
        me: Mutex<Result<Me, FetchError>>,
        calls: AtomicUsize,
    }

    impl Fake {
        fn new(scope: &str) -> Arc<Self> {
            Arc::new(Self {
                me: Mutex::new(Ok(me(
                    "acc",
                    &[("project.write", scope), ("project.read", "own")],
                ))),
                calls: AtomicUsize::new(0),
            })
        }
        fn set(&self, me: Option<Me>) {
            *self.me.lock().unwrap() = me.ok_or(FetchError::Unreachable);
        }
        fn fail(&self, e: FetchError) {
            *self.me.lock().unwrap() = Err(e);
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl RightsSource for Arc<Fake> {
        async fn fetch(&self) -> Result<Me, FetchError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.me.lock().unwrap().clone()
        }
    }

    fn me(id: &str, perms: &[(&str, &str)]) -> Me {
        Me {
            id: id.into(),
            orgs: vec![MeOrg {
                id: "org1".into(),
                permissions: perms
                    .iter()
                    .map(|(a, s)| (a.to_string(), s.to_string()))
                    .collect(),
            }],
        }
    }

    fn write_req() -> Requirement {
        requirement(&OrgNeed::Write {
            what: CatalogueRes::Project,
            id: None,
        })
    }

    #[test]
    fn the_rule_follows_the_servers_scopes() {
        let w = write_req();
        assert!(allowed(&w, Some("org"), false));
        for scope in [Some("own"), Some("group"), None] {
            assert!(!allowed(&w, scope, false), "{scope:?}");
        }
        // Reading takes any scope; activities and tags need nothing in particular.
        let r = requirement(&OrgNeed::Read(CatalogueRes::Project));
        assert!(allowed(&r, Some("own"), false) && !allowed(&r, None, false));
        assert!(allowed(
            &requirement(&OrgNeed::Read(CatalogueRes::Tag)),
            None,
            false
        ));
        // Activities use the policy rights.
        let a = requirement(&OrgNeed::Write {
            what: CatalogueRes::Activity,
            id: Some("a".into()),
        });
        assert_eq!(a.action.as_deref(), Some("policy.write"));
        assert_eq!(
            requirement(&OrgNeed::Delete(CatalogueRes::Activity))
                .action
                .as_deref(),
            Some("policy.delete")
        );
        assert_eq!(
            requirement(&OrgNeed::Delete(CatalogueRes::CostCenter))
                .action
                .as_deref(),
            Some("cost_center.delete")
        );
        // A manager may edit a project, not create one, and never delete it.
        let edit = requirement(&OrgNeed::Write {
            what: CatalogueRes::Project,
            id: Some("p".into()),
        });
        assert!(allowed(&edit, None, true));
        assert!(!allowed(&edit, None, false));
        assert!(!allowed(&write_req(), None, true));
        assert!(!allowed(
            &requirement(&OrgNeed::Delete(CatalogueRes::Project)),
            None,
            true
        ));
        // The exception is for projects only.
        let tag = requirement(&OrgNeed::Write {
            what: CatalogueRes::Tag,
            id: Some("t".into()),
        });
        assert!(!allowed(&tag, None, true));
    }

    #[tokio::test]
    async fn an_answer_is_used_for_a_minute_then_asked_again() {
        let cache = OrgRights::new();
        let src = Fake::new("org");
        let t0 = Instant::now();
        let ask = |at| cache.scope(&src, "acc", "org1", "project.write", at);
        assert_eq!(ask(t0).await.unwrap().as_deref(), Some("org"));
        assert_eq!(
            ask(t0 + Duration::from_secs(59)).await.unwrap().as_deref(),
            Some("org")
        );
        assert_eq!(src.calls(), 1);
        // A role change shows after the minute.
        src.set(Some(me("acc", &[("project.write", "own")])));
        assert_eq!(
            ask(t0 + Duration::from_secs(61)).await.unwrap().as_deref(),
            Some("own")
        );
        assert_eq!(src.calls(), 2);
        // Other actions of the same answer come from the cache.
        let other = cache
            .scope(&src, "acc", "org1", "project.read", t0 + Duration::from_secs(62))
            .await
            .unwrap();
        assert_eq!(other, None);
        assert_eq!(src.calls(), 2);
    }

    #[tokio::test]
    async fn offline_a_copy_up_to_fifteen_minutes_old_is_used_then_it_fails_closed() {
        let cache = OrgRights::new();
        let src = Fake::new("org");
        let t0 = Instant::now();
        cache
            .scope(&src, "acc", "org1", "project.write", t0)
            .await
            .unwrap();
        src.set(None);
        let ask = |s: u64| cache.scope(&src, "acc", "org1", "project.write", t0 + Duration::from_secs(s));
        assert_eq!(ask(120).await.unwrap().as_deref(), Some("org"));
        assert_eq!(ask(15 * 60).await.unwrap().as_deref(), Some("org"));
        let e = ask(15 * 60 + 1).await.unwrap_err();
        assert!(e.message.contains("could not confirm"));
        // Never answered: fails closed at once.
        let fresh = OrgRights::new();
        assert!(fresh
            .scope(&src, "acc", "org1", "project.write", t0)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn sign_out_clears_the_copy_so_offline_has_nothing_to_use() {
        let cache = OrgRights::new();
        let src = Fake::new("org");
        let t0 = Instant::now();
        cache
            .scope(&src, "acc", "org1", "project.write", t0)
            .await
            .unwrap();
        cache.clear();
        src.set(None);
        assert!(cache
            .scope(&src, "acc", "org1", "project.write", t0 + Duration::from_secs(5))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rights_are_kept_per_account_and_a_foreign_answer_is_refused() {
        let cache = OrgRights::new();
        let src = Fake::new("org");
        let t0 = Instant::now();
        assert_eq!(
            cache
                .scope(&src, "acc", "org1", "project.write", t0)
                .await
                .unwrap()
                .as_deref(),
            Some("org")
        );
        // Another account (the workspace acts as "other"): the server's answer is for "acc", so it is refused and
        // the first account's cached rights are not lent to it.
        assert!(cache
            .scope(&src, "other", "org1", "project.write", t0)
            .await
            .is_err());
        src.set(None);
        assert!(cache
            .scope(&src, "other", "org1", "project.write", t0)
            .await
            .is_err());
        // A membership the server does not list means no rights.
        src.set(Some(Me {
            id: "acc".into(),
            orgs: vec![],
        }));
        assert_eq!(
            cache
                .scope(&src, "acc", "org2", "project.write", t0)
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn an_answer_fetched_before_a_clear_is_not_stored() {
        struct Slow(Arc<OrgRights>);
        #[async_trait]
        impl RightsSource for Slow {
            async fn fetch(&self) -> Result<Me, FetchError> {
                // The person signs out while the answer is on its way.
                self.0.clear();
                Ok(me("acc", &[("project.write", "org")]))
            }
        }
        let cache = Arc::new(OrgRights::new());
        let t0 = Instant::now();
        let got = cache
            .scope(&Slow(cache.clone()), "acc", "org1", "project.write", t0)
            .await
            .unwrap();
        assert_eq!(got.as_deref(), Some("org"));
        let none = Fake::new("org");
        none.set(None);
        assert!(cache
            .scope(&none, "acc", "org1", "project.write", t0 + Duration::from_secs(1))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_refusal_by_the_server_does_not_get_the_offline_grace_and_drops_the_copy() {
        let cache = OrgRights::new();
        let src = Fake::new("org");
        let t0 = Instant::now();
        cache
            .scope(&src, "acc", "org1", "project.write", t0)
            .await
            .unwrap();
        // The server answers 403 (or garbage): no copy is used, now or later.
        src.fail(FetchError::Refused);
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(cache
            .scope(&src, "acc", "org1", "project.write", at(120))
            .await
            .is_err());
        src.fail(FetchError::Unreachable);
        assert!(
            cache
                .scope(&src, "acc", "org1", "project.write", at(180))
                .await
                .is_err(),
            "the refused copy was dropped, so being offline afterwards has nothing to use"
        );
        // An unreachable server alone still gets the grace.
        let cache = OrgRights::new();
        let src = Fake::new("org");
        cache
            .scope(&src, "acc", "org1", "project.write", t0)
            .await
            .unwrap();
        src.fail(FetchError::Unreachable);
        assert_eq!(
            cache
                .scope(&src, "acc", "org1", "project.write", at(120))
                .await
                .unwrap()
                .as_deref(),
            Some("org")
        );
        // A user-id mismatch counts as a refusal too.
        src.set(Some(me("someone-else", &[("project.write", "org")])));
        assert!(cache
            .scope(&src, "acc", "org1", "project.write", at(200))
            .await
            .is_err());
        src.fail(FetchError::Unreachable);
        assert!(cache
            .scope(&src, "acc", "org1", "project.write", at(260))
            .await
            .is_err());
    }

    #[test]
    fn failures_of_the_request_are_sorted_into_unreachable_and_refused() {
        assert_eq!(
            classify("could not reach the server: dns error"),
            FetchError::Unreachable
        );
        assert_eq!(classify("the server answered 503"), FetchError::Unreachable);
        assert_eq!(classify("the server answered 500"), FetchError::Unreachable);
        for m in [
            "the server answered 401",
            "the server answered 403",
            "the server answered 404",
        ] {
            assert_eq!(classify(m), FetchError::Refused, "{m}");
        }
        assert_eq!(classify("expected value at line 1 column 1"), FetchError::Refused);
    }
}
