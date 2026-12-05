//! The gate decides whether a prepared operation may run and records the
//! outcome. Implemented by the app (policy lookup, approval window, audit).

use async_trait::async_trait;

use crate::category::{Category, Perm, Resource, ResourceSet};
use crate::types::WorkspaceRef;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpDetail {
    pub label: String,
    pub value: String,
}

/// A fully validated and resolved operation, ready for approval.
/// `summary` and `details` are built by the server from resolved data (names
/// from the backend, sanitized and truncated), never from model text alone.
///
/// What the call needs is `primary` (the tool's resource and action) plus `also`: the read of its own resource
/// for a write or delete, the read of every resource whose ids it names, and the writes of its side effects. The
/// gate decides on the strictest of them (`needs`). A neutral probe (unknown or locked id) has only reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOp {
    pub integration_id: String,
    /// The client's name and kind when the connection was made; the audit row keeps them even if the integration
    /// is deleted before the call is recorded.
    pub integration_name: String,
    pub client_kind: String,
    pub tool: &'static str,
    pub primary: Perm,
    pub also: Vec<Perm>,
    pub workspace: WorkspaceRef,
    pub summary: String,
    pub details: Vec<OpDetail>,
}

impl PendingOp {
    /// Everything the call needs, the primary permission first.
    pub fn needs(&self) -> impl Iterator<Item = Perm> + '_ {
        std::iter::once(self.primary).chain(self.also.iter().copied())
    }

    /// The action of the primary permission (what the audit log and the prompt call the category).
    pub fn category(&self) -> Category {
        self.primary.action
    }

    /// The resources of every need.
    pub fn resources(&self) -> ResourceSet {
        self.needs().map(|p| p.resource).collect()
    }

    /// The resources whose names a result may show because this call needs their read (and so passed it). A write a
    /// call causes as a side effect (a task put in progress by a timer) does not count: it is allowed by a write
    /// cell and says nothing about reading.
    pub fn read_resources(&self) -> ResourceSet {
        self.needs()
            .filter(|p| p.action == Category::Read)
            .map(|p| p.resource)
            .collect()
    }

    pub fn resource(&self) -> Resource {
        self.primary.resource
    }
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
    /// false when policy allowed it outright ("allowed"). `visible` are the resources whose names may appear in
    /// the result: everything the integration may read, and everything this call passed the gate for.
    Proceed {
        asked: bool,
        visible: ResourceSet,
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
