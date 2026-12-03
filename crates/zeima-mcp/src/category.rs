//! Permission engine: categories, decisions, per-integration policy.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What kind of effect a tool has. The gate decides per category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Read,
    Write,
    Delete,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Read => "read",
            Category::Write => "write",
            Category::Delete => "delete",
        }
    }
}

/// What to do with a call of some category. Ordered by strictness:
/// `Allow < Ask < Deny`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// Per-integration permissions. Default: read allow, write ask, delete ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub read: Decision,
    pub write: Decision,
    pub delete: Decision,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            read: Decision::Allow,
            write: Decision::Ask,
            delete: Decision::Ask,
        }
    }
}

/// Returned when "always allow" is requested for a category that does not offer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("\"always allow\" is only available for write actions")]
pub struct AlwaysAllowRefused;

impl Policy {
    pub fn for_category(&self, c: Category) -> Decision {
        match c {
            Category::Read => self.read,
            Category::Write => self.write,
            Category::Delete => self.delete,
        }
    }

    /// Whether the approval prompt may offer "always allow" for this category.
    /// Only `write`: reads need no prompt by default and deletes must never
    /// become silent (approval fatigue).
    pub fn always_allow_offered(c: Category) -> bool {
        c == Category::Write
    }

    /// Apply an "always allow" answer. Refuses anything but `write`.
    pub fn with_always_allow(mut self, c: Category) -> Result<Self, AlwaysAllowRefused> {
        if !Self::always_allow_offered(c) {
            return Err(AlwaysAllowRefused);
        }
        match c {
            Category::Write => self.write = Decision::Allow,
            Category::Read | Category::Delete => unreachable!("guarded above"),
        }
        Ok(self)
    }
}

impl Policy {
    /// The policy as enforced: `read = deny` implies write and delete are
    /// denied too (an integration that may not read must not act blind, and
    /// must not learn about existence through write/delete results).
    pub fn effective(self) -> Self {
        if self.read == Decision::Deny {
            Self {
                read: Decision::Deny,
                write: Decision::Deny,
                delete: Decision::Deny,
            }
        } else {
            self
        }
    }
}

/// Effective decision: the (normalized, see [`Policy::effective`]) policy,
/// tightened by an optional upper bound (org policy later). The stricter one
/// wins: Deny > Ask > Allow.
pub fn decide(policy: &Policy, cap: Option<&Policy>, c: Category) -> Decision {
    let own = policy.effective().for_category(c);
    match cap {
        Some(cap) => own.max(cap.effective().for_category(c)),
        None => own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_D: [Decision; 3] = [Decision::Allow, Decision::Ask, Decision::Deny];
    const ALL_C: [Category; 3] = [Category::Read, Category::Write, Category::Delete];

    fn only(c: Category, d: Decision) -> Policy {
        let mut p = Policy {
            read: Decision::Allow,
            write: Decision::Allow,
            delete: Decision::Allow,
        };
        match c {
            Category::Read => p.read = d,
            Category::Write => p.write = d,
            Category::Delete => p.delete = d,
        }
        p
    }

    #[test]
    fn default_policy_is_allow_ask_ask() {
        let p = Policy::default();
        assert_eq!(p.read, Decision::Allow);
        assert_eq!(p.write, Decision::Ask);
        assert_eq!(p.delete, Decision::Ask);
    }

    #[test]
    fn decide_without_cap_uses_policy() {
        for c in ALL_C {
            for d in ALL_D {
                assert_eq!(decide(&only(c, d), None, c), d);
            }
        }
    }

    #[test]
    fn decide_table_stricter_wins() {
        for c in ALL_C {
            for own in ALL_D {
                for cap in ALL_D {
                    let expected = match (own, cap) {
                        (Decision::Deny, _) | (_, Decision::Deny) => Decision::Deny,
                        (Decision::Ask, _) | (_, Decision::Ask) => Decision::Ask,
                        _ => Decision::Allow,
                    };
                    assert_eq!(
                        decide(&only(c, own), Some(&only(c, cap)), c),
                        expected,
                        "{c:?} own={own:?} cap={cap:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn decide_only_looks_at_requested_category() {
        let p = only(Category::Delete, Decision::Deny);
        assert_eq!(decide(&p, None, Category::Read), Decision::Allow);
        assert_eq!(decide(&p, None, Category::Write), Decision::Allow);
        assert_eq!(decide(&p, None, Category::Delete), Decision::Deny);
    }

    #[test]
    fn read_deny_implies_write_and_delete_deny() {
        let p = Policy {
            read: Decision::Deny,
            write: Decision::Allow,
            delete: Decision::Allow,
        };
        for c in ALL_C {
            assert_eq!(decide(&p, None, c), Decision::Deny, "{c:?}");
        }
        // Also through a cap.
        for c in ALL_C {
            assert_eq!(decide(&Policy::default(), Some(&p), c), Decision::Deny, "{c:?}");
        }
        // Read=Ask does not restrict the others.
        let q = Policy {
            read: Decision::Ask,
            write: Decision::Allow,
            delete: Decision::Allow,
        };
        assert_eq!(decide(&q, None, Category::Write), Decision::Allow);
    }

    #[test]
    fn always_allow_only_for_write() {
        assert!(Policy::always_allow_offered(Category::Write));
        assert!(!Policy::always_allow_offered(Category::Delete));
        assert!(!Policy::always_allow_offered(Category::Read));
        let p = Policy::default().with_always_allow(Category::Write).unwrap();
        assert_eq!(p.write, Decision::Allow);
        assert_eq!(p.delete, Decision::Ask);
        assert_eq!(
            Policy::default().with_always_allow(Category::Delete),
            Err(AlwaysAllowRefused)
        );
        assert_eq!(
            Policy::default().with_always_allow(Category::Read),
            Err(AlwaysAllowRefused)
        );
    }

    #[test]
    fn serde_is_camel_case() {
        let json = serde_json::to_value(Policy::default()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"read":"allow","write":"ask","delete":"ask"})
        );
    }
}
