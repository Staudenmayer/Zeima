//! The gate decides whether a prepared operation may run and records the
//! outcome. Implemented by the app (policy lookup, approval window, audit).

use async_trait::async_trait;

use crate::category::Category;
use crate::types::WorkspaceRef;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpDetail {
    pub label: String,
    pub value: String,
}

/// A fully validated and resolved operation, ready for approval.
/// `summary` and `details` are built by the server from resolved data (names
/// from the backend, sanitized and truncated), never from model text alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOp {
    pub integration_id: String,
    pub tool: &'static str,
    pub category: Category,
    pub workspace: WorkspaceRef,
    pub summary: String,
    pub details: Vec<OpDetail>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DenyReason {
    Policy,
    User,
    Timeout,
    TooManyPending,
    IntegrationRevoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateOutcome {
    /// `asked` is true when the user approved a prompt (audit: "approved"),
    /// false when policy allowed it outright ("allowed").
    Proceed {
        asked: bool,
    },
    Denied {
        reason: DenyReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditOutcome {
    Allowed,
    Approved,
    DeniedPolicy,
    DeniedRevoked,
    DeniedUser,
    Timeout,
    TooMany,
    /// The AI client cancelled the request or disconnected while it waited for approval; nothing ran.
    Cancelled,
    Error,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            AuditOutcome::Allowed => "allowed",
            AuditOutcome::Approved => "approved",
            AuditOutcome::DeniedPolicy => "denied_policy",
            AuditOutcome::DeniedRevoked => "denied_revoked",
            AuditOutcome::DeniedUser => "denied_user",
            AuditOutcome::Timeout => "timeout",
            AuditOutcome::TooMany => "too_many",
            AuditOutcome::Cancelled => "cancelled",
            AuditOutcome::Error => "error",
        }
    }

    pub fn from_denied(reason: DenyReason) -> Self {
        match reason {
            DenyReason::Policy => AuditOutcome::DeniedPolicy,
            DenyReason::IntegrationRevoked => AuditOutcome::DeniedRevoked,
            DenyReason::User => AuditOutcome::DeniedUser,
            DenyReason::Timeout => AuditOutcome::Timeout,
            DenyReason::TooManyPending => AuditOutcome::TooMany,
        }
    }
}

#[async_trait]
pub trait Gate: Send + Sync + 'static {
    /// Looks up the policy, applies `decide()` and asks the user if needed.
    async fn check(&self, op: &PendingOp) -> GateOutcome;
    /// Audit. Called once per tool call, after the outcome is known. Reads may
    /// be coalesced by the implementation.
    async fn record(&self, op: &PendingOp, outcome: AuditOutcome, affected_ids: &[String]);
}
