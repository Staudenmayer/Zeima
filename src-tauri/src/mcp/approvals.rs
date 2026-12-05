//! `DesktopGate`: the app's `zeima_mcp::Gate`. Looks up the integration's
//! policy, asks the person when the policy says "ask" (through an
//! [`ApprovalUi`], so tests need no window), and writes the audit log.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::oneshot;
use tokio::time::Instant;
use zeima_core::{AiAuditInput, AiIntegration, AiPolicyCell, Core};
use zeima_mcp::{
    decide_all, readable, AuditOutcome, Category, Decision, DenyReason, Gate, GateOutcome, PendingOp, Perm,
    PolicyMatrix, Resource, ResourcePolicy, ResourceSet,
};

pub const ASK_TIMEOUT: Duration = Duration::from_secs(120);
pub const MAX_PENDING_PER_INTEGRATION: usize = 3;
/// An answer is refused until the prompt has been the one on screen this long
/// (a keystroke meant for another window must not approve anything).
pub const ARMING_DELAY: Duration = Duration::from_millis(600);
const SUMMARY_MAX: usize = 300;
const DETAIL_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalAnswer {
    Allow,
    Deny,
    /// Allow, and stop asking for writes from this integration. Offered for writes only.
    AlwaysAllow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ApprovalDetail {
    pub label: String,
    pub value: String,
}

/// What the approval window shows. All text is plain, control and bidi
/// characters stripped, and the integration name is ours (not the client's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub integration_id: String,
    pub integration_name: String,
    pub client: String,
    pub tool: String,
    /// The action of the tool's primary permission.
    pub category: Category,
    /// The resource of the tool's primary permission.
    pub resource: Resource,
    /// Everything else the call needs (reads of what it names, writes of its side effects).
    pub also: Vec<Perm>,
    pub workspace_name: String,
    pub summary: String,
    pub details: Vec<ApprovalDetail>,
    pub always_allow_offered: bool,
    /// Epoch ms when the request times out.
    #[specta(type = specta_typescript::Number)]
    pub expires_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    Unknown,
    /// Not on screen yet, or on screen for less than [`ARMING_DELAY`].
    TooEarly,
    NotOffered,
    Gone,
}

impl AnswerError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unknown => "not_found",
            Self::TooEarly => "too_early",
            Self::NotOffered => "not_offered",
            Self::Gone => "gone",
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Unknown => "This request is no longer pending.",
            Self::TooEarly => "Wait a moment before answering.",
            Self::NotOffered => "\"Always allow\" is only available for write actions.",
            Self::Gone => "The AI app stopped waiting for this request.",
        }
    }
}

/// The part of asking that needs the desktop: window, notification, events.
pub trait ApprovalUi: Send + Sync + 'static {
    /// A request was queued; `waiting` is how many are queued in all.
    fn requested(&self, request: &ApprovalRequest, waiting: usize);
    /// A request left the queue (answered, timed out, withdrawn); `waiting` is how many remain.
    fn resolved(&self, id: &str, waiting: usize);
    /// An integration did something (the activity list and the "connected" state refresh).
    fn activity(&self, integration_id: &str);
}

struct Item {
    request: ApprovalRequest,
    tx: Option<oneshot::Sender<ApprovalAnswer>>,
    /// When it became the one on screen.
    shown_at: Option<Instant>,
}

#[derive(Default)]
struct Queue {
    items: Vec<Item>,
    /// Per integration: how often its prompts were withdrawn (revoked, token rotated). A check that started before
    /// a withdrawal must not queue a prompt after it.
    withdrawn: HashMap<String, u64>,
}

impl Queue {
    /// The oldest request is the one on screen; its arming delay starts when the approval window first reads it.
    fn mark_front_shown(&mut self) {
        if let Some(front) = self.items.first_mut() {
            front.shown_at.get_or_insert_with(Instant::now);
        }
    }

    fn generation(&self, integration_id: &str) -> u64 {
        self.withdrawn.get(integration_id).copied().unwrap_or(0)
    }
}

pub struct DesktopGate<U: ApprovalUi> {
    core: Arc<Core>,
    ui: Arc<U>,
    queue: Arc<Mutex<Queue>>,
    timeout: Duration,
    arming: Duration,
}

/// Removes the request when the call is over or cancelled (the AI client went
/// away), so no stale prompt stays on screen.
struct PendingGuard<U: ApprovalUi> {
    id: String,
    queue: Arc<Mutex<Queue>>,
    ui: Arc<U>,
}

impl<U: ApprovalUi> Drop for PendingGuard<U> {
    fn drop(&mut self) {
        let waiting = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let before = q.items.len();
            q.items.retain(|i| i.request.id != self.id);
            if q.items.len() == before {
                return;
            }
            q.items.len()
        };
        self.ui.resolved(&self.id, waiting);
    }
}

impl<U: ApprovalUi> DesktopGate<U> {
    pub fn new(core: Arc<Core>, ui: Arc<U>) -> Self {
        Self::with_timing(core, ui, ASK_TIMEOUT, ARMING_DELAY)
    }

    pub fn with_timing(core: Arc<Core>, ui: Arc<U>, timeout: Duration, arming: Duration) -> Self {
        Self {
            core,
            ui,
            queue: Arc::default(),
            timeout,
            arming,
        }
    }

    /// The requests waiting for an answer, oldest first (read only: nothing counts as shown).
    #[cfg(test)]
    pub fn pending(&self) -> Vec<ApprovalRequest> {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.items.iter().map(|i| i.request.clone()).collect()
    }

    /// What the approval window shows: like [`Self::pending`], and the first request counts as on screen from now on
    /// (its arming delay starts here, not when it was queued).
    pub fn pending_shown(&self) -> Vec<ApprovalRequest> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.mark_front_shown();
        q.items.iter().map(|i| i.request.clone()).collect()
    }

    pub fn answer(&self, id: &str, answer: ApprovalAnswer) -> Result<(), AnswerError> {
        let (item, waiting) = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let Some(pos) = q.items.iter().position(|i| i.request.id == id) else {
                return Err(AnswerError::Unknown);
            };
            let item = &q.items[pos];
            let armed = item
                .shown_at
                .is_some_and(|t| Instant::now().saturating_duration_since(t) >= self.arming);
            // Only an approval needs the delay (a stray keystroke must not allow anything); refusing is always safe.
            if !armed && answer != ApprovalAnswer::Deny {
                return Err(AnswerError::TooEarly);
            }
            if answer == ApprovalAnswer::AlwaysAllow && !item.request.always_allow_offered {
                return Err(AnswerError::NotOffered);
            }
            let item = q.items.remove(pos);
            (item, q.items.len())
        };
        self.ui.resolved(id, waiting);
        match item.tx.map(|tx| tx.send(answer)) {
            Some(Ok(())) => Ok(()),
            _ => Err(AnswerError::Gone),
        }
    }

    /// Drops the pending requests of an integration (it was revoked); their calls are denied.
    pub fn withdraw_integration(&self, integration_id: &str) {
        let removed: Vec<String> = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            *q.withdrawn.entry(integration_id.to_string()).or_default() += 1;
            let mut ids = Vec::new();
            q.items.retain(|i| {
                let hit = i.request.integration_id == integration_id;
                if hit {
                    ids.push(i.request.id.clone());
                }
                !hit
            });
            ids
        };
        let waiting = self.queue.lock().unwrap_or_else(|e| e.into_inner()).items.len();
        for id in removed {
            self.ui.resolved(&id, waiting);
        }
    }

    /// The integration can still act (read from the database: fails closed).
    async fn still_active(&self, integration_id: &str) -> bool {
        matches!(self.core.ai_integration(integration_id).await, Ok(i) if i.revoked_at.is_none())
    }

    /// `generation`: the integration's withdrawal count from before it was read; if it changed since, the
    /// integration was revoked meanwhile and nothing is queued. `matrix` and `visible` come from the same read
    /// of the policy as the decision that led here.
    async fn ask(
        &self,
        op: &PendingOp,
        integration: &AiIntegration,
        generation: u64,
        matrix: &PolicyMatrix,
        visible: ResourceSet,
    ) -> GateOutcome {
        let always = always_allow_offered(op);
        // The writes whose cell asks: "always allow" stores the flag for exactly these.
        let always_for: Vec<Resource> = if always {
            write_resources(op)
                .into_iter()
                .filter(|r| matrix.enforced(*r).write == Decision::Ask)
                .collect()
        } else {
            vec![]
        };
        let (id, rx) = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.generation(&integration.id) != generation {
                return GateOutcome::Denied {
                    reason: DenyReason::IntegrationRevoked,
                };
            }
            let mine = q
                .items
                .iter()
                .filter(|i| i.request.integration_id == integration.id)
                .count();
            if mine >= MAX_PENDING_PER_INTEGRATION {
                return GateOutcome::Denied {
                    reason: DenyReason::TooManyPending,
                };
            }
            let (tx, rx) = oneshot::channel();
            let request = ApprovalRequest {
                id: zeima_core::ids::new_id(),
                integration_id: integration.id.clone(),
                integration_name: clean(&integration.name, 80),
                client: integration.client.clone(),
                tool: op.tool.to_string(),
                category: op.category(),
                resource: op.primary.resource,
                also: op.also.clone(),
                workspace_name: clean(&op.workspace.name, 80),
                summary: clean(&op.summary, SUMMARY_MAX),
                details: op
                    .details
                    .iter()
                    .map(|d| ApprovalDetail {
                        label: clean(&d.label, 60),
                        value: clean(&d.value, DETAIL_MAX),
                    })
                    .collect(),
                always_allow_offered: always,
                expires_at: self.core.now_ms()
                    + i64::try_from(self.timeout.as_millis()).unwrap_or(i64::MAX / 2),
            };
            let id = request.id.clone();
            q.items.push(Item {
                request,
                tx: Some(tx),
                shown_at: None,
            });
            (id, rx)
        };
        // From here on the request leaves the queue when this future ends or is dropped.
        let _guard = PendingGuard {
            id: id.clone(),
            queue: self.queue.clone(),
            ui: self.ui.clone(),
        };
        {
            let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(item) = q.items.iter().find(|i| i.request.id == id) {
                self.ui.requested(&item.request, q.items.len());
            }
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Err(_) => GateOutcome::Denied {
                reason: DenyReason::Timeout,
            },
            // The sender is dropped only when the integration was revoked.
            Ok(Err(_)) => GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked,
            },
            Ok(Ok(ApprovalAnswer::Deny)) => GateOutcome::Denied {
                reason: DenyReason::User,
            },
            // Revoked after the answer was given but before this ran: the answer no longer counts.
            Ok(Ok(_)) if !self.still_active(&integration.id).await => GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked,
            },
            Ok(Ok(ApprovalAnswer::Allow)) => GateOutcome::Proceed { asked: true, visible },
            Ok(Ok(ApprovalAnswer::AlwaysAllow)) => {
                if always {
                    let names: Vec<&str> = always_for.iter().map(|r| r.as_str()).collect();
                    if self
                        .core
                        .ai_policy_always_allow_write(&integration.id, &names)
                        .await
                        .is_err()
                    {
                        eprintln!("mcp: could not store \"always allow\"");
                    }
                }
                GateOutcome::Proceed { asked: true, visible }
            }
        }
    }
}

/// The integration's matrix. An unreadable decision counts as `deny`, an unknown resource is ignored and a missing
/// one is all `deny` (fail closed); "always allow" is kept only where the resource offers it.
pub fn policy_of(i: &AiIntegration) -> PolicyMatrix {
    PolicyMatrix::from_cells(i.policy.iter().filter_map(|c| {
        Some(ResourcePolicy {
            resource: Resource::parse(&c.resource)?,
            read: parse_decision(&c.read),
            write: parse_decision(&c.write),
            delete: parse_decision(&c.delete),
            always_allow_write: c.always_allow_write,
        })
    }))
}

fn parse_decision(s: &str) -> Decision {
    match s {
        "allow" => Decision::Allow,
        "ask" => Decision::Ask,
        _ => Decision::Deny,
    }
}

/// The matrix as stored cells (`Resource::as_str`, decisions as strings).
pub fn cells_of(m: &PolicyMatrix) -> Vec<AiPolicyCell> {
    m.cells
        .iter()
        .map(|c| AiPolicyCell {
            resource: c.resource.as_str().to_string(),
            read: decision_str(c.read).to_string(),
            write: decision_str(c.write).to_string(),
            delete: decision_str(c.delete).to_string(),
            always_allow_write: c.always_allow_write,
        })
        .collect()
}

/// The legacy `policy_*` columns: the strictest value per action, so an older app never grants more.
pub fn legacy_of(m: &PolicyMatrix) -> [&'static str; 3] {
    let p = m.legacy_summary();
    [
        decision_str(p.read),
        decision_str(p.write),
        decision_str(p.delete),
    ]
}

/// The resources a call changes (every `Write` among its needs).
fn write_resources(op: &PendingOp) -> Vec<Resource> {
    let mut v: Vec<Resource> = Vec::new();
    for p in op.needs().filter(|p| p.action == Category::Write) {
        if !v.contains(&p.resource) {
            v.push(p.resource);
        }
    }
    v
}

/// "Always allow" may be offered when the call deletes nothing, changes something, and everything it changes is a
/// resource that offers it (entries, timer, tasks; never the catalogue).
fn always_allow_offered(op: &PendingOp) -> bool {
    let writes = write_resources(op);
    op.needs().all(|p| p.action != Category::Delete)
        && !writes.is_empty()
        && writes.iter().all(|r| r.always_allow_offered())
}

pub fn decision_str(d: Decision) -> &'static str {
    match d {
        Decision::Allow => "allow",
        Decision::Ask => "ask",
        Decision::Deny => "deny",
    }
}

/// Plain text for a prompt or the audit log: no control characters, no bidi
/// overrides or isolates, collapsed whitespace, at most `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in text.chars() {
        let bidi = matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}');
        if bidi {
            continue;
        }
        let c = if c.is_whitespace() || c.is_control() {
            ' '
        } else {
            c
        };
        if c == ' ' {
            if space || out.is_empty() {
                continue;
            }
            space = true;
        } else {
            space = false;
        }
        if count == max {
            out.push('\u{2026}');
            return out;
        }
        out.push(c);
        count += 1;
    }
    out.trim_end().to_string()
}

#[async_trait]
impl<U: ApprovalUi> Gate for DesktopGate<U> {
    async fn check(&self, op: &PendingOp) -> GateOutcome {
        // Before the read: a revocation after it bumps this, and `ask` notices.
        let generation = self
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation(&op.integration_id);
        // Fail closed: an integration that cannot be read is denied.
        let integration = match self.core.ai_integration(&op.integration_id).await {
            Ok(i) if i.revoked_at.is_none() => i,
            Ok(_) | Err(zeima_core::Error::NotFound { .. }) => {
                return GateOutcome::Denied {
                    reason: DenyReason::IntegrationRevoked,
                };
            }
            Err(_) => {
                return GateOutcome::Denied {
                    reason: DenyReason::Policy,
                };
            }
        };
        // One read of the policy decides and tells which names may be shown.
        let matrix = policy_of(&integration);
        let needs: Vec<Perm> = op.needs().collect();
        let visible = readable(&matrix, None).union(op.read_resources());
        match decide_all(&matrix, None, &needs) {
            Decision::Deny => GateOutcome::Denied {
                reason: DenyReason::Policy,
            },
            Decision::Allow => GateOutcome::Proceed {
                asked: false,
                visible,
            },
            Decision::Ask => self.ask(op, &integration, generation, &matrix, visible).await,
        }
    }

    async fn record(&self, op: &PendingOp, outcome: AuditOutcome, affected_ids: &[String]) {
        let row = AiAuditInput {
            integration_id: op.integration_id.clone(),
            integration_name: clean(&op.integration_name, 80),
            client_kind: op.client_kind.clone(),
            tool: op.tool.to_string(),
            category: op.category().as_str().to_string(),
            resource: Some(op.primary.resource.as_str().to_string()),
            action: Some(op.primary.action.as_str().to_string()),
            outcome: outcome.as_str().to_string(),
            summary: clean(&op.summary, SUMMARY_MAX),
            ws_id: Some(op.workspace.id.clone()),
            ws_name: Some(clean(&op.workspace.name, 80)),
            affected_ids: affected_ids.to_vec(),
        };
        if let Err(err) = self.core.ai_audit_add(row).await {
            eprintln!("mcp: audit write failed: {err}");
        }
        if !matches!(outcome, AuditOutcome::DeniedRevoked) {
            let _ = self.core.ai_integration_touch(&op.integration_id).await;
        }
        self.ui.activity(&op.integration_id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use zeima_core::clock::ManualClock;
    use zeima_mcp::types::WorkspaceRef;
    use zeima_mcp::OpDetail;

    use super::*;

    #[derive(Default)]
    struct TestUi {
        requested: Mutex<Vec<ApprovalRequest>>,
        resolved: Mutex<Vec<(String, usize)>>,
        activity: AtomicUsize,
    }

    impl ApprovalUi for TestUi {
        fn requested(&self, request: &ApprovalRequest, _waiting: usize) {
            self.requested.lock().unwrap().push(request.clone());
        }
        fn resolved(&self, id: &str, waiting: usize) {
            self.resolved.lock().unwrap().push((id.to_string(), waiting));
        }
        fn activity(&self, _integration_id: &str) {
            self.activity.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Fixture {
        core: Arc<Core>,
        ui: Arc<TestUi>,
        gate: Arc<DesktopGate<TestUi>>,
        id: String,
    }

    const TIMEOUT: Duration = Duration::from_millis(400);
    const ARMING: Duration = Duration::from_millis(80);

    async fn fixture() -> Fixture {
        fixture_with(TIMEOUT, ARMING).await
    }

    async fn fixture_with(timeout: Duration, arming: Duration) -> Fixture {
        let core = Arc::new(
            Core::open_in_memory(Arc::new(ManualClock::new(1_700_000_000_000)))
                .await
                .unwrap(),
        );
        let integration = core
            .ai_integration_create(
                "claude_code",
                "Claude Code",
                &[7; 32],
                &cells_of(&PolicyMatrix::default()),
                legacy_of(&PolicyMatrix::default()),
            )
            .await
            .unwrap();
        let ui = Arc::new(TestUi::default());
        let gate = Arc::new(DesktopGate::with_timing(
            core.clone(),
            ui.clone(),
            timeout,
            arming,
        ));
        Fixture {
            core,
            ui,
            gate,
            id: integration.id,
        }
    }

    /// Every resource gets the same three decisions (what the old three-column policy meant).
    async fn set_policy(f: &Fixture, read: &str, write: &str, delete: &str) {
        let d = |s: &str| parse_decision(s);
        let m = PolicyMatrix::from_cells(Resource::ALL.into_iter().map(|resource| ResourcePolicy {
            resource,
            read: d(read),
            write: d(write),
            delete: d(delete),
            always_allow_write: false,
        }));
        f.core
            .ai_policy_set(&f.id, &cells_of(&m), legacy_of(&m))
            .await
            .unwrap();
    }

    fn op(integration: &str, category: Category) -> PendingOp {
        PendingOp {
            integration_id: integration.into(),
            integration_name: "Claude Code".into(),
            client_kind: "claude_code".into(),
            tool: match category {
                Category::Read => "list_entries",
                Category::Write => "create_entry",
                Category::Delete => "delete_entries",
            },
            primary: Perm::new(Resource::TimeEntries, category),
            also: if category == Category::Read {
                vec![]
            } else {
                vec![Perm::read(Resource::TimeEntries)]
            },
            workspace: WorkspaceRef {
                id: "w1".into(),
                name: "Personal".into(),
                shared: false,
            },
            summary: "Do the \u{202E}thing\u{0007}".into(),
            details: vec![OpDetail {
                label: "Entry".into(),
                value: "x".into(),
            }],
        }
    }

    /// Waits until `n` requests are pending (the check reads the database first). Real time: a paused clock would
    /// run the database pool's timeouts out while it waits for its worker thread.
    async fn pending(f: &Fixture, n: usize) {
        for _ in 0..200 {
            if f.gate.pending().len() == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("expected {n} pending, have {}", f.gate.pending().len());
    }

    fn spawn_check(f: &Fixture, op: PendingOp) -> tokio::task::JoinHandle<GateOutcome> {
        let gate = f.gate.clone();
        tokio::spawn(async move { gate.check(&op).await })
    }

    #[tokio::test]
    async fn default_policy_allows_reads_and_asks_for_the_rest() {
        let f = fixture().await;
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Read)).await,
            GateOutcome::Proceed {
                asked: false,
                visible: ResourceSet::ALL
            }
        );
        let write = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        write.abort();
    }

    #[tokio::test]
    async fn policy_deny_and_effective_semantics() {
        let f = fixture().await;
        set_policy(&f, "allow", "allow", "deny").await;
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Write)).await,
            GateOutcome::Proceed {
                asked: false,
                visible: ResourceSet::ALL
            }
        );
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Delete)).await,
            GateOutcome::Denied {
                reason: DenyReason::Policy
            }
        );
        // Read deny denies everything, whatever write says (`Policy::effective`).
        set_policy(&f, "deny", "allow", "allow").await;
        for c in [Category::Read, Category::Write, Category::Delete] {
            assert_eq!(
                f.gate.check(&op(&f.id, c)).await,
                GateOutcome::Denied {
                    reason: DenyReason::Policy
                }
            );
        }
        // Unknown integration and revoked integration.
        assert_eq!(
            f.gate.check(&op("nope", Category::Read)).await,
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
        set_policy(&f, "allow", "allow", "allow").await;
        f.core.ai_integration_revoke(&f.id).await.unwrap();
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Read)).await,
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
    }

    #[tokio::test]
    async fn ask_allow_deny_and_the_arming_delay() {
        let f = fixture_with(Duration::from_secs(30), Duration::from_millis(150)).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        // Cleaned text, our own integration name.
        assert_eq!(req.summary, "Do the thing");
        assert_eq!(req.integration_name, "Claude Code");
        assert!(req.always_allow_offered);
        assert_eq!(
            f.gate.answer(&req.id, ApprovalAnswer::Allow),
            Err(AnswerError::TooEarly)
        );
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert_eq!(f.gate.answer(&req.id, ApprovalAnswer::Allow), Ok(()));
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Proceed {
                asked: true,
                visible: ResourceSet::ALL
            }
        );
        assert!(f.gate.pending().is_empty());
        assert_eq!(
            f.gate.answer(&req.id, ApprovalAnswer::Allow),
            Err(AnswerError::Unknown)
        );

        let call = spawn_check(&f, op(&f.id, Category::Delete));
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        assert!(!req.always_allow_offered);
        tokio::time::sleep(Duration::from_millis(160)).await;
        // "Always allow" is refused for deletes and leaves the prompt pending.
        assert_eq!(
            f.gate.answer(&req.id, ApprovalAnswer::AlwaysAllow),
            Err(AnswerError::NotOffered)
        );
        assert_eq!(f.gate.pending().len(), 1);
        f.gate.answer(&req.id, ApprovalAnswer::Deny).unwrap();
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Denied {
                reason: DenyReason::User
            }
        );
    }

    #[tokio::test]
    async fn always_allow_stores_the_flag_for_writes() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        f.gate.answer(&req.id, ApprovalAnswer::AlwaysAllow).unwrap();
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Proceed {
                asked: true,
                visible: ResourceSet::ALL
            }
        );
        // The next write needs no prompt; deletes still ask.
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Write)).await,
            GateOutcome::Proceed {
                asked: false,
                visible: ResourceSet::ALL
            }
        );
        let delete = spawn_check(&f, op(&f.id, Category::Delete));
        pending(&f, 1).await;
        delete.abort();
    }

    #[tokio::test]
    async fn no_answer_in_time_is_a_denial() {
        let f = fixture_with(Duration::from_millis(100), ARMING).await;
        let outcome = f.gate.check(&op(&f.id, Category::Write)).await;
        assert_eq!(
            outcome,
            GateOutcome::Denied {
                reason: DenyReason::Timeout
            }
        );
        assert!(f.gate.pending().is_empty());
        assert_eq!(f.ui.resolved.lock().unwrap().len(), 1);
        assert_eq!(ASK_TIMEOUT, Duration::from_secs(120));
    }

    #[tokio::test]
    async fn a_fourth_pending_ask_of_one_integration_is_refused() {
        let f = fixture_with(Duration::from_secs(30), Duration::from_millis(150)).await;
        let mut calls = Vec::new();
        for _ in 0..3 {
            calls.push(spawn_check(&f, op(&f.id, Category::Write)));
        }
        pending(&f, 3).await;
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Write)).await,
            GateOutcome::Denied {
                reason: DenyReason::TooManyPending
            }
        );
        // Another integration is not affected.
        let other = f
            .core
            .ai_integration_create(
                "custom",
                "Other",
                &[8; 32],
                &cells_of(&PolicyMatrix::default()),
                legacy_of(&PolicyMatrix::default()),
            )
            .await
            .unwrap();
        let o = spawn_check(&f, op(&other.id, Category::Write));
        pending(&f, 4).await;
        // Only the oldest is on screen: the next one cannot be answered before it.
        f.gate.pending_shown();
        let second = f.gate.pending()[1].id.clone();
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert_eq!(
            f.gate.answer(&second, ApprovalAnswer::Allow),
            Err(AnswerError::TooEarly)
        );
        for c in calls {
            c.abort();
        }
        o.abort();
    }

    #[tokio::test]
    async fn a_cancelled_call_withdraws_its_prompt() {
        let f = fixture_with(Duration::from_secs(30), ARMING).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        call.abort();
        let _ = call.await;
        assert!(f.gate.pending().is_empty());
        let resolved = f.ui.resolved.lock().unwrap().clone();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, 0);
        // Dropping the future directly (as rmcp does on cancellation) works the same.
        let gate = f.gate.clone();
        let o = op(&f.id, Category::Write);
        let mut fut = Box::pin(gate.check(&o));
        tokio::select! {
            _ = &mut fut => panic!("no answer was given"),
            () = async {
                while f.gate.pending().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } => {}
        }
        assert_eq!(f.gate.pending().len(), 1);
        drop(fut);
        assert!(f.gate.pending().is_empty());
    }

    #[tokio::test]
    async fn deny_is_possible_during_the_arming_delay_but_allow_is_not() {
        let f = fixture_with(Duration::from_secs(30), Duration::from_secs(30)).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        assert_eq!(
            f.gate.answer(&req.id, ApprovalAnswer::Allow),
            Err(AnswerError::TooEarly)
        );
        assert_eq!(
            f.gate.answer(&req.id, ApprovalAnswer::AlwaysAllow),
            Err(AnswerError::TooEarly)
        );
        assert_eq!(f.gate.answer(&req.id, ApprovalAnswer::Deny), Ok(()));
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Denied {
                reason: DenyReason::User
            }
        );
    }

    #[tokio::test]
    async fn the_arming_delay_starts_when_the_window_reads_the_request_not_when_it_is_queued() {
        let f = fixture_with(Duration::from_secs(30), Duration::from_millis(150)).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        let id = f.gate.pending()[0].id.clone();
        // Queued for longer than the delay, but never shown: still not answerable.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            f.gate.answer(&id, ApprovalAnswer::Allow),
            Err(AnswerError::TooEarly)
        );
        f.gate.pending_shown();
        assert_eq!(
            f.gate.answer(&id, ApprovalAnswer::Allow),
            Err(AnswerError::TooEarly)
        );
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert_eq!(f.gate.answer(&id, ApprovalAnswer::Allow), Ok(()));
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Proceed {
                asked: true,
                visible: ResourceSet::ALL
            }
        );
    }

    #[tokio::test]
    async fn a_revocation_after_the_check_started_queues_no_prompt() {
        let f = fixture_with(Duration::from_secs(30), ARMING).await;
        let integration = f.core.ai_integration(&f.id).await.unwrap();
        let before = f.gate.queue.lock().unwrap().generation(&f.id);
        // The integration was read as active, then revoked (and its prompts withdrawn) before the prompt was queued.
        f.gate.withdraw_integration(&f.id);
        let outcome = f
            .gate
            .ask(
                &op(&f.id, Category::Write),
                &integration,
                before,
                &PolicyMatrix::default(),
                ResourceSet::ALL,
            )
            .await;
        assert_eq!(
            outcome,
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
        assert!(f.gate.pending().is_empty());
        assert!(f.ui.requested.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_answer_given_around_a_revocation_does_not_proceed() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        // Revoked in the database; the withdrawal has not run yet when the answer comes in.
        f.core.ai_integration_revoke(&f.id).await.unwrap();
        f.gate.answer(&req.id, ApprovalAnswer::Allow).unwrap();
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
    }

    #[tokio::test]
    async fn revoking_withdraws_and_denies_pending_prompts() {
        let f = fixture_with(Duration::from_secs(30), ARMING).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        f.gate.withdraw_integration(&f.id);
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
    }

    #[tokio::test]
    async fn deleting_withdraws_pending_prompts_and_later_checks_are_denied() {
        let f = fixture_with(Duration::from_secs(30), ARMING).await;
        let call = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        // What `mcp_integration_delete` does.
        f.core.ai_integration_delete(&f.id).await.unwrap();
        f.gate.withdraw_integration(&f.id);
        assert_eq!(
            call.await.unwrap(),
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
        assert!(f.gate.pending().is_empty());
        assert_eq!(
            f.gate.check(&op(&f.id, Category::Read)).await,
            GateOutcome::Denied {
                reason: DenyReason::IntegrationRevoked
            }
        );
    }

    #[tokio::test]
    async fn a_call_that_finishes_after_the_integration_was_deleted_is_still_recorded() {
        let f = fixture().await;
        let write = op(&f.id, Category::Write);
        f.core.ai_integration_delete(&f.id).await.unwrap();
        f.gate
            .record(&write, AuditOutcome::Approved, &["e1".into()])
            .await;
        let rows = f.core.ai_audit_list(Some(&f.id), None, 50).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (
                rows[0].integration_name.as_str(),
                rows[0].client_kind.as_str(),
                rows[0].integration_exists
            ),
            ("Claude Code", "claude_code", false)
        );
    }

    #[tokio::test]
    async fn reads_are_audited_coalesced_and_others_one_by_one() {
        let f = fixture().await;
        let read = op(&f.id, Category::Read);
        for _ in 0..4 {
            f.gate.record(&read, AuditOutcome::Allowed, &[]).await;
        }
        let write = op(&f.id, Category::Write);
        f.gate
            .record(&write, AuditOutcome::Approved, &["e1".into()])
            .await;
        f.gate.record(&write, AuditOutcome::DeniedUser, &[]).await;
        let rows = f.core.ai_audit_list(Some(&f.id), None, 50).await.unwrap();
        assert_eq!(rows.len(), 3);
        let r = rows.iter().find(|r| r.tool == "list_entries").unwrap();
        assert_eq!(
            (r.count, r.outcome.as_str(), r.summary.as_str()),
            (4, "allowed", "Do the thing")
        );
        assert!(rows
            .iter()
            .any(|r| r.outcome == "approved" && r.affected_ids == ["e1"]));
        assert!(rows.iter().any(|r| r.outcome == "denied_user"));
        assert_eq!(f.ui.activity.load(Ordering::SeqCst), 6);
    }

    #[test]
    fn clean_strips_controls_bidi_and_truncates() {
        assert_eq!(clean("  a\u{202E}b\n\tc\u{2066}  ", 50), "ab c");
        assert_eq!(clean("abcdef", 3), "abc\u{2026}");
        assert_eq!(clean("abc", 3), "abc");
    }

    // ---------------------------------------------------------------- per-resource policy

    use Decision::{Allow, Ask, Deny};

    fn perm_op(integration: &str, primary: Perm, also: &[Perm]) -> PendingOp {
        let mut o = op(integration, primary.action);
        o.primary = primary;
        o.also = also.to_vec();
        o
    }

    /// The default matrix with some cells replaced: `(resource, read, write, delete)`.
    async fn set_cells(f: &Fixture, cells: &[(Resource, Decision, Decision, Decision)]) {
        let base = PolicyMatrix::default();
        let m =
            PolicyMatrix::from_cells(base.cells.iter().map(
                |c| match cells.iter().find(|x| x.0 == c.resource) {
                    Some(&(resource, read, write, delete)) => ResourcePolicy {
                        resource,
                        read,
                        write,
                        delete,
                        always_allow_write: false,
                    },
                    None => *c,
                },
            ));
        f.core
            .ai_policy_set(&f.id, &cells_of(&m), legacy_of(&m))
            .await
            .unwrap();
    }

    async fn matrix_of(f: &Fixture) -> PolicyMatrix {
        policy_of(&f.core.ai_integration(&f.id).await.unwrap())
    }

    #[test]
    fn policy_of_fails_closed_and_ignores_unknown_resources() {
        let cell = |resource: &str, read: &str, write: &str| AiPolicyCell {
            resource: resource.into(),
            read: read.into(),
            write: write.into(),
            delete: "garbage".into(),
            always_allow_write: true,
        };
        let i = AiIntegration {
            id: "i".into(),
            name: "n".into(),
            client: "codex".into(),
            policy: vec![
                cell("time_entries", "allow", "ask"),
                cell("from_the_future", "allow", "allow"),
                cell("projects", "allow", "allow"),
            ],
            policy_version: 2,
            created_at: 0,
            last_used_at: None,
            revoked_at: None,
        };
        let m = policy_of(&i);
        let t = m.cell(Resource::TimeEntries);
        assert_eq!((t.read, t.write, t.delete), (Allow, Ask, Deny));
        assert!(t.always_allow_write);
        // Never for the catalogue, even if a row says so.
        assert!(!m.cell(Resource::Projects).always_allow_write);
        // A missing resource is all deny.
        let c = m.cell(Resource::Tasks);
        assert_eq!((c.read, c.write, c.delete), (Deny, Deny, Deny));
        assert_eq!(
            m.enforced(Resource::TimeEntries).write,
            Allow,
            "always allow turns ask into allow"
        );
    }

    #[tokio::test]
    async fn the_strictest_need_decides_and_the_resource_cells_are_independent() {
        let f = fixture().await;
        set_cells(
            &f,
            &[
                (Resource::Tasks, Allow, Deny, Deny),
                (Resource::Projects, Deny, Deny, Deny),
            ],
        )
        .await;
        let denied = GateOutcome::Denied {
            reason: DenyReason::Policy,
        };
        // A timer write is fine on its own, denied when it also completes a task.
        let start = [Perm::read(Resource::Timer)];
        let timer_only = perm_op(&f.id, Perm::write(Resource::Timer), &start);
        let with_task = perm_op(
            &f.id,
            Perm::write(Resource::Timer),
            &[start[0], Perm::write(Resource::Tasks)],
        );
        let spawned = spawn_check(&f, timer_only);
        pending(&f, 1).await;
        spawned.abort();
        assert_eq!(f.gate.check(&with_task).await, denied);
        // Naming a project the client may not read denies an otherwise allowed entry read/write.
        let named = perm_op(
            &f.id,
            Perm::read(Resource::TimeEntries),
            &[Perm::read(Resource::Projects)],
        );
        assert_eq!(f.gate.check(&named).await, denied);
        // A probe of a resource with read deny is denied like the real thing.
        assert_eq!(
            f.gate
                .check(&perm_op(&f.id, Perm::read(Resource::Projects), &[]))
                .await,
            denied
        );
        // Another resource is untouched.
        let GateOutcome::Proceed {
            asked: false,
            visible,
        } = f
            .gate
            .check(&perm_op(&f.id, Perm::read(Resource::TimeEntries), &[]))
            .await
        else {
            panic!("proceeds")
        };
        // `visible` comes from the same policy: everything readable, but not the denied projects.
        assert!(!visible.contains(Resource::Projects));
        assert!(visible.contains(Resource::Tasks) && visible.contains(Resource::TimeEntries));
        assert_eq!(visible.iter().count(), 8);
    }

    #[tokio::test]
    async fn a_write_a_call_causes_does_not_make_that_resources_names_visible() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        // Tasks: reading asks, writing is allowed. A timer stop completes the task (a side-effect write).
        set_cells(
            &f,
            &[
                (Resource::Tasks, Ask, Allow, Allow),
                (Resource::Timer, Allow, Allow, Allow),
                (Resource::TimeEntries, Allow, Allow, Allow),
            ],
        )
        .await;
        let stop = perm_op(
            &f.id,
            Perm::write(Resource::Timer),
            &[Perm::read(Resource::Timer), Perm::write(Resource::Tasks)],
        );
        let GateOutcome::Proceed {
            asked: false,
            visible,
        } = f.gate.check(&stop).await
        else {
            panic!("proceeds without a prompt")
        };
        assert!(visible.contains(Resource::Timer));
        assert!(
            !visible.contains(Resource::Tasks),
            "a task title must not be shown for a write the call only causes"
        );
        // Naming the task (its read is a need, so the person was asked) does show it.
        let named = perm_op(
            &f.id,
            Perm::write(Resource::Timer),
            &[
                Perm::read(Resource::Timer),
                Perm::read(Resource::Tasks),
                Perm::write(Resource::Tasks),
            ],
        );
        let call = spawn_check(&f, named);
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        f.gate.answer(&req.id, ApprovalAnswer::Allow).unwrap();
        let GateOutcome::Proceed { visible, .. } = call.await.unwrap() else {
            panic!("proceeds")
        };
        assert!(visible.contains(Resource::Tasks));
    }

    #[tokio::test]
    async fn a_resource_the_call_names_is_visible_even_when_its_read_asks() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        set_cells(&f, &[(Resource::Projects, Ask, Deny, Deny)]).await;
        // Without naming it: allowed, but the project names stay hidden.
        let GateOutcome::Proceed { visible, .. } = f
            .gate
            .check(&perm_op(&f.id, Perm::read(Resource::TimeEntries), &[]))
            .await
        else {
            panic!("proceeds")
        };
        assert!(!visible.contains(Resource::Projects));
        // Naming it: one prompt, and afterwards its names may be shown.
        let named = perm_op(
            &f.id,
            Perm::write(Resource::TimeEntries),
            &[Perm::read(Resource::TimeEntries), Perm::read(Resource::Projects)],
        );
        let call = spawn_check(&f, named);
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        assert_eq!(req.resource, Resource::TimeEntries);
        assert_eq!(req.category, Category::Write);
        assert_eq!(
            req.also,
            vec![Perm::read(Resource::TimeEntries), Perm::read(Resource::Projects)]
        );
        f.gate.answer(&req.id, ApprovalAnswer::Allow).unwrap();
        let GateOutcome::Proceed { asked: true, visible } = call.await.unwrap() else {
            panic!("approved")
        };
        assert!(visible.contains(Resource::Projects));
    }

    #[tokio::test]
    async fn always_allow_marks_only_the_offered_write_resources_that_were_asking() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        // Tasks write is already allowed, so only the timer cell was asking.
        set_cells(&f, &[(Resource::Tasks, Allow, Allow, Ask)]).await;
        let stop = perm_op(
            &f.id,
            Perm::write(Resource::Timer),
            &[Perm::read(Resource::Timer), Perm::write(Resource::Tasks)],
        );
        let call = spawn_check(&f, stop.clone());
        pending(&f, 1).await;
        let req = f.gate.pending_shown().remove(0);
        assert!(req.always_allow_offered);
        f.gate.answer(&req.id, ApprovalAnswer::AlwaysAllow).unwrap();
        assert!(matches!(
            call.await.unwrap(),
            GateOutcome::Proceed { asked: true, .. }
        ));
        let m = matrix_of(&f).await;
        assert!(m.cell(Resource::Timer).always_allow_write);
        assert!(!m.cell(Resource::Tasks).always_allow_write, "it was not asking");
        assert!(!m.cell(Resource::TimeEntries).always_allow_write);
        // The same call no longer asks; a write on entries still does.
        assert!(matches!(
            f.gate.check(&stop).await,
            GateOutcome::Proceed { asked: false, .. }
        ));
        let entries = spawn_check(&f, op(&f.id, Category::Write));
        pending(&f, 1).await;
        entries.abort();
        // The flag survives an unrelated policy edit and goes with the write decision.
        let mut next = m.clone();
        next.cells[1].write = Allow; // time entries
        f.core
            .ai_policy_set(&f.id, &cells_of(&next), legacy_of(&next))
            .await
            .unwrap();
        assert!(matrix_of(&f).await.cell(Resource::Timer).always_allow_write);
        let mut next = matrix_of(&f).await;
        let timer = next
            .cells
            .iter_mut()
            .find(|c| c.resource == Resource::Timer)
            .unwrap();
        timer.write = Deny;
        f.core
            .ai_policy_set(&f.id, &cells_of(&next), legacy_of(&next))
            .await
            .unwrap();
        assert!(!matrix_of(&f).await.cell(Resource::Timer).always_allow_write);
    }

    #[tokio::test]
    async fn always_allow_is_never_offered_for_the_catalogue_or_a_delete() {
        let f = fixture_with(Duration::from_secs(30), Duration::ZERO).await;
        let cases = [
            // A catalogue write.
            perm_op(
                &f.id,
                Perm::write(Resource::Projects),
                &[Perm::read(Resource::Projects)],
            ),
            // A write on entries that also changes the catalogue.
            perm_op(
                &f.id,
                Perm::write(Resource::TimeEntries),
                &[Perm::read(Resource::TimeEntries), Perm::write(Resource::Tags)],
            ),
            // Any delete, even of an offered resource, and a delete with an offered write.
            perm_op(
                &f.id,
                Perm::delete(Resource::TimeEntries),
                &[Perm::read(Resource::TimeEntries)],
            ),
            perm_op(
                &f.id,
                Perm::write(Resource::TimeEntries),
                &[Perm::delete(Resource::Tags)],
            ),
        ];
        for case in cases {
            let call = spawn_check(&f, case.clone());
            pending(&f, 1).await;
            let req = f.gate.pending_shown().remove(0);
            assert!(!req.always_allow_offered, "{case:?}");
            assert_eq!(
                f.gate.answer(&req.id, ApprovalAnswer::AlwaysAllow),
                Err(AnswerError::NotOffered)
            );
            f.gate.answer(&req.id, ApprovalAnswer::Allow).unwrap();
            assert!(matches!(
                call.await.unwrap(),
                GateOutcome::Proceed { asked: true, .. }
            ));
        }
        assert!(matrix_of(&f).await.cells.iter().all(|c| !c.always_allow_write));
        // A read never offers it either.
        let read = perm_op(&f.id, Perm::read(Resource::Tags), &[]);
        assert!(!always_allow_offered(&read));
    }

    #[tokio::test]
    async fn the_audit_row_carries_resource_and_action_of_the_primary_permission() {
        let f = fixture().await;
        let o = perm_op(
            &f.id,
            Perm::write(Resource::Timer),
            &[Perm::read(Resource::Timer), Perm::write(Resource::Tasks)],
        );
        f.gate.record(&o, AuditOutcome::Approved, &[]).await;
        let probe = perm_op(&f.id, Perm::read(Resource::TimeEntries), &[]);
        f.gate.record(&probe, AuditOutcome::DeniedPolicy, &[]).await;
        let rows = f.core.ai_audit_list(Some(&f.id), None, 10).await.unwrap();
        let got: Vec<(&str, Option<&str>, Option<&str>, &str)> = rows
            .iter()
            .map(|r| {
                (
                    r.tool.as_str(),
                    r.resource.as_deref(),
                    r.action.as_deref(),
                    r.category.as_str(),
                )
            })
            .collect();
        assert!(got.contains(&("create_entry", Some("timer"), Some("write"), "write")));
        assert!(got.contains(&("list_entries", Some("time_entries"), Some("read"), "read")));
    }
}
