//! Permission engine: categories, decisions, per-resource policy matrix (docs/mcp-design.md section 13).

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
    pub const ALL: [Category; 3] = [Category::Read, Category::Write, Category::Delete];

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

/// The decisions for one resource (a cell of the matrix). Default: read allow, write ask, delete ask.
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

impl Policy {
    pub fn for_category(&self, c: Category) -> Decision {
        match c {
            Category::Read => self.read,
            Category::Write => self.write,
            Category::Delete => self.delete,
        }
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

/// What an integration may touch. Each has its own [`Policy`] cell in the [`PolicyMatrix`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Resource {
    Context,
    TimeEntries,
    Timer,
    Tasks,
    Reports,
    Projects,
    Activities,
    Tags,
    CostCenters,
}

impl Resource {
    /// The UI order.
    pub const ALL: [Resource; 9] = [
        Resource::Context,
        Resource::TimeEntries,
        Resource::Timer,
        Resource::Tasks,
        Resource::Reports,
        Resource::Projects,
        Resource::Activities,
        Resource::Tags,
        Resource::CostCenters,
    ];

    /// The string stored in the database (`ai_policy.resource`, `ai_audit.resource`).
    pub fn as_str(self) -> &'static str {
        match self {
            Resource::Context => "context",
            Resource::TimeEntries => "time_entries",
            Resource::Timer => "timer",
            Resource::Tasks => "tasks",
            Resource::Reports => "reports",
            Resource::Projects => "projects",
            Resource::Activities => "activities",
            Resource::Tags => "tags",
            Resource::CostCenters => "cost_centers",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == s)
    }

    /// The actions this resource has; the others are always `Deny`.
    pub fn actions(self) -> &'static [Category] {
        use Category::*;
        match self {
            Resource::Context | Resource::Reports => &[Read],
            Resource::Timer => &[Read, Write],
            Resource::TimeEntries
            | Resource::Tasks
            | Resource::Projects
            | Resource::Activities
            | Resource::Tags
            | Resource::CostCenters => &[Read, Write, Delete],
        }
    }

    pub fn has(self, action: Category) -> bool {
        self.actions().contains(&action)
    }

    pub fn is_catalogue(self) -> bool {
        matches!(
            self,
            Resource::Projects | Resource::Activities | Resource::Tags | Resource::CostCenters
        )
    }

    /// "Always allow" may be offered for writes of these only: never for the catalogue (a change there reaches
    /// colleagues in an organization workspace) and never for a delete.
    pub fn always_allow_offered(self) -> bool {
        matches!(self, Resource::TimeEntries | Resource::Timer | Resource::Tasks)
    }
}

/// One thing a call needs: an action on a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Perm {
    pub resource: Resource,
    pub action: Category,
}

impl Perm {
    pub const fn new(resource: Resource, action: Category) -> Self {
        Self { resource, action }
    }
    pub const fn read(resource: Resource) -> Self {
        Self::new(resource, Category::Read)
    }
    pub const fn write(resource: Resource) -> Self {
        Self::new(resource, Category::Write)
    }
    pub const fn delete(resource: Resource) -> Self {
        Self::new(resource, Category::Delete)
    }
}

/// A small set of resources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceSet(u16);

impl ResourceSet {
    pub const EMPTY: ResourceSet = ResourceSet(0);
    pub const ALL: ResourceSet = ResourceSet((1 << Resource::ALL.len()) - 1);

    fn bit(r: Resource) -> u16 {
        1 << (r as u16)
    }
    pub fn contains(self, r: Resource) -> bool {
        self.0 & Self::bit(r) != 0
    }
    pub fn insert(&mut self, r: Resource) {
        self.0 |= Self::bit(r);
    }
    pub fn with(mut self, r: Resource) -> Self {
        self.insert(r);
        self
    }
    pub fn union(self, other: ResourceSet) -> Self {
        ResourceSet(self.0 | other.0)
    }
    pub fn iter(self) -> impl Iterator<Item = Resource> {
        Resource::ALL.into_iter().filter(move |r| self.contains(*r))
    }
}

impl FromIterator<Resource> for ResourceSet {
    fn from_iter<T: IntoIterator<Item = Resource>>(iter: T) -> Self {
        let mut s = ResourceSet::EMPTY;
        for r in iter {
            s.insert(r);
        }
        s
    }
}

/// The decisions for one resource, as stored. `always_allow_write` turns a write `ask` into `allow` (only where
/// [`Resource::always_allow_offered`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ResourcePolicy {
    pub resource: Resource,
    pub read: Decision,
    pub write: Decision,
    pub delete: Decision,
    pub always_allow_write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum PolicyPreset {
    ReadOnly,
    TimeTracking,
    FullWithApproval,
}

/// One [`ResourcePolicy`] per [`Resource::ALL`], in that order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PolicyMatrix {
    pub cells: Vec<ResourcePolicy>,
}

impl Default for PolicyMatrix {
    /// Full access with approval.
    fn default() -> Self {
        Self::preset(PolicyPreset::FullWithApproval)
    }
}

impl PolicyMatrix {
    pub fn preset(p: PolicyPreset) -> Self {
        use Decision::*;
        let cells = Resource::ALL
            .into_iter()
            .map(|resource| {
                let (write, delete) = match (p, resource) {
                    // No write or delete exists for these.
                    (_, Resource::Context | Resource::Reports) => (Deny, Deny),
                    (PolicyPreset::ReadOnly, _) => (Deny, Deny),
                    (PolicyPreset::TimeTracking, r) if r.is_catalogue() => (Deny, Deny),
                    (PolicyPreset::TimeTracking | PolicyPreset::FullWithApproval, Resource::Timer) => {
                        (Ask, Deny)
                    }
                    (PolicyPreset::TimeTracking | PolicyPreset::FullWithApproval, _) => (Ask, Ask),
                };
                ResourcePolicy {
                    resource,
                    read: Allow,
                    write,
                    delete,
                    always_allow_write: false,
                }
            })
            .collect();
        Self { cells }
    }

    /// The preset these decisions equal (the "always allow" flags do not count), if any.
    pub fn matches_preset(&self) -> Option<PolicyPreset> {
        let key = |m: &Self| -> Vec<(Resource, Decision, Decision, Decision)> {
            m.cells
                .iter()
                .map(|c| (c.resource, c.read, c.write, c.delete))
                .collect()
        };
        let me = key(&Self::from_cells(self.cells.iter().copied()));
        [
            PolicyPreset::ReadOnly,
            PolicyPreset::TimeTracking,
            PolicyPreset::FullWithApproval,
        ]
        .into_iter()
        .find(|p| key(&Self::preset(*p)) == me)
    }

    /// Fails closed: a missing resource is all `Deny`, the first entry of a resource wins, an action the
    /// resource does not have is `Deny` and an "always allow" flag where it is not offered is dropped.
    pub fn from_cells(cells: impl IntoIterator<Item = ResourcePolicy>) -> Self {
        let given: Vec<ResourcePolicy> = cells.into_iter().collect();
        let cells = Resource::ALL
            .into_iter()
            .map(|resource| {
                let Some(c) = given.iter().find(|c| c.resource == resource) else {
                    return ResourcePolicy {
                        resource,
                        read: Decision::Deny,
                        write: Decision::Deny,
                        delete: Decision::Deny,
                        always_allow_write: false,
                    };
                };
                let only = |a: Category, d: Decision| if resource.has(a) { d } else { Decision::Deny };
                ResourcePolicy {
                    resource,
                    read: only(Category::Read, c.read),
                    write: only(Category::Write, c.write),
                    delete: only(Category::Delete, c.delete),
                    always_allow_write: c.always_allow_write
                        && resource.always_allow_offered()
                        && resource.has(Category::Write),
                }
            })
            .collect();
        Self { cells }
    }

    /// The cell of a resource, normalized like [`Self::from_cells`] (all `Deny` if absent).
    pub fn cell(&self, r: Resource) -> ResourcePolicy {
        Self::from_cells(self.cells.iter().copied())
            .cells
            .into_iter()
            .find(|c| c.resource == r)
            .expect("from_cells yields every resource")
    }

    /// The decisions as stored, without the "always allow" effect and without the read cascade.
    fn stored(&self, r: Resource) -> Policy {
        let c = self.cell(r);
        Policy {
            read: c.read,
            write: c.write,
            delete: c.delete,
        }
    }

    /// The cell as enforced: unsupported actions `Deny`, "always allow" turns a write `ask` into `allow` (only
    /// where offered, never a `deny`), then [`Policy::effective`] (read `deny` denies the rest of the resource).
    pub fn enforced(&self, r: Resource) -> Policy {
        let c = self.cell(r);
        let mut p = self.stored(r);
        if c.always_allow_write && r.always_allow_offered() && p.write == Decision::Ask {
            p.write = Decision::Allow;
        }
        p.effective()
    }

    /// The strictest decision per action over the resources that have the action (`effective` applied, the
    /// "always allow" flags ignored). Written to the legacy `policy_*` columns so an older app never grants more
    /// than the matrix.
    pub fn legacy_summary(&self) -> Policy {
        let strictest = |a: Category| {
            Resource::ALL
                .into_iter()
                .filter(|r| r.has(a))
                .map(|r| self.stored(r).effective().for_category(a))
                .max()
                .unwrap_or(Decision::Deny)
        };
        Policy {
            read: strictest(Category::Read),
            write: strictest(Category::Write),
            delete: strictest(Category::Delete),
        }
    }
}

/// One permission: the resource's cell, tightened by an optional upper bound (the org cap stays deferred: pass
/// `None`). The stricter one wins: Deny > Ask > Allow.
pub fn decide(m: &PolicyMatrix, cap: Option<&PolicyMatrix>, p: Perm) -> Decision {
    let own = m.enforced(p.resource).for_category(p.action);
    match cap {
        Some(cap) => own.max(cap.enforced(p.resource).for_category(p.action)),
        None => own,
    }
}

/// The strictest decision over everything a call needs (Deny > Ask > Allow).
pub fn decide_all(m: &PolicyMatrix, cap: Option<&PolicyMatrix>, needs: &[Perm]) -> Decision {
    needs
        .iter()
        .map(|p| decide(m, cap, *p))
        .max()
        .unwrap_or(Decision::Allow)
}

/// The resources whose enforced read is `Allow`.
pub fn readable(m: &PolicyMatrix, cap: Option<&PolicyMatrix>) -> ResourceSet {
    Resource::ALL
        .into_iter()
        .filter(|r| decide(m, cap, Perm::read(*r)) == Decision::Allow)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::{Allow, Ask, Deny};

    const ALL_D: [Decision; 3] = [Allow, Ask, Deny];

    fn cell(r: Resource, read: Decision, write: Decision, delete: Decision, always: bool) -> ResourcePolicy {
        ResourcePolicy {
            resource: r,
            read,
            write,
            delete,
            always_allow_write: always,
        }
    }

    fn with(m: &PolicyMatrix, c: ResourcePolicy) -> PolicyMatrix {
        PolicyMatrix::from_cells(
            m.cells
                .iter()
                .copied()
                .filter(|x| x.resource != c.resource)
                .chain([c]),
        )
    }

    #[test]
    fn the_default_is_full_access_with_approval_and_the_old_default_per_resource() {
        let m = PolicyMatrix::default();
        assert_eq!(m, PolicyMatrix::preset(PolicyPreset::FullWithApproval));
        assert_eq!(m.matches_preset(), Some(PolicyPreset::FullWithApproval));
        assert_eq!(m.cells.len(), 9);
        assert_eq!(
            m.cells.iter().map(|c| c.resource).collect::<Vec<_>>(),
            Resource::ALL.to_vec()
        );
        for r in [
            Resource::TimeEntries,
            Resource::Tasks,
            Resource::Projects,
            Resource::Tags,
        ] {
            assert_eq!(m.enforced(r), Policy::default(), "{r:?}");
        }
        assert_eq!(m.legacy_summary(), Policy::default());
    }

    #[test]
    fn presets_follow_the_table() {
        let get = |p, r| {
            let c = PolicyMatrix::preset(p).enforced(r);
            (c.read, c.write, c.delete)
        };
        for p in [
            PolicyPreset::ReadOnly,
            PolicyPreset::TimeTracking,
            PolicyPreset::FullWithApproval,
        ] {
            assert_eq!(get(p, Resource::Context), (Allow, Deny, Deny));
            assert_eq!(get(p, Resource::Reports), (Allow, Deny, Deny));
        }
        for r in [Resource::TimeEntries, Resource::Tasks] {
            assert_eq!(get(PolicyPreset::ReadOnly, r), (Allow, Deny, Deny));
            assert_eq!(get(PolicyPreset::TimeTracking, r), (Allow, Ask, Ask));
            assert_eq!(get(PolicyPreset::FullWithApproval, r), (Allow, Ask, Ask));
        }
        assert_eq!(get(PolicyPreset::ReadOnly, Resource::Timer), (Allow, Deny, Deny));
        assert_eq!(
            get(PolicyPreset::TimeTracking, Resource::Timer),
            (Allow, Ask, Deny)
        );
        assert_eq!(
            get(PolicyPreset::FullWithApproval, Resource::Timer),
            (Allow, Ask, Deny)
        );
        for r in Resource::ALL.into_iter().filter(|r| r.is_catalogue()) {
            assert_eq!(get(PolicyPreset::ReadOnly, r), (Allow, Deny, Deny));
            assert_eq!(get(PolicyPreset::TimeTracking, r), (Allow, Deny, Deny));
            assert_eq!(get(PolicyPreset::FullWithApproval, r), (Allow, Ask, Ask));
        }
        assert_eq!(
            PolicyMatrix::preset(PolicyPreset::ReadOnly).legacy_summary(),
            Policy {
                read: Allow,
                write: Deny,
                delete: Deny
            }
        );
        assert_eq!(
            PolicyMatrix::preset(PolicyPreset::TimeTracking).legacy_summary(),
            Policy {
                read: Allow,
                write: Deny,
                delete: Deny
            }
        );
    }

    #[test]
    fn matches_preset_ignores_always_allow_and_detects_custom() {
        for p in [
            PolicyPreset::ReadOnly,
            PolicyPreset::TimeTracking,
            PolicyPreset::FullWithApproval,
        ] {
            assert_eq!(PolicyMatrix::preset(p).matches_preset(), Some(p));
        }
        let m = PolicyMatrix::default();
        let flagged = with(&m, cell(Resource::Tasks, Allow, Ask, Ask, true));
        assert_eq!(flagged.matches_preset(), Some(PolicyPreset::FullWithApproval));
        let custom = with(&m, cell(Resource::Tasks, Allow, Allow, Ask, false));
        assert_eq!(custom.matches_preset(), None);
        // A matrix with missing resources is all deny there: custom.
        assert_eq!(PolicyMatrix { cells: vec![] }.matches_preset(), None);
    }

    #[test]
    fn from_cells_fails_closed_and_normalizes() {
        let empty = PolicyMatrix::from_cells([]);
        assert_eq!(empty.cells.len(), 9);
        assert!(empty
            .cells
            .iter()
            .all(|c| (c.read, c.write, c.delete) == (Deny, Deny, Deny) && !c.always_allow_write));
        // The first entry of a resource wins; unsupported actions and flags are dropped.
        let m = PolicyMatrix::from_cells([
            cell(Resource::Context, Allow, Allow, Allow, true),
            cell(Resource::Context, Deny, Deny, Deny, false),
            cell(Resource::Timer, Allow, Ask, Allow, true),
            cell(Resource::Projects, Allow, Ask, Ask, true),
        ]);
        let c = m.cell(Resource::Context);
        assert_eq!(
            (c.read, c.write, c.delete, c.always_allow_write),
            (Allow, Deny, Deny, false)
        );
        let t = m.cell(Resource::Timer);
        assert_eq!(
            (t.read, t.write, t.delete, t.always_allow_write),
            (Allow, Ask, Deny, true)
        );
        assert!(
            !m.cell(Resource::Projects).always_allow_write,
            "never for the catalogue"
        );
        assert_eq!(m.cell(Resource::Tags).read, Deny);
    }

    #[test]
    fn enforced_cascades_per_resource_and_always_allow_only_turns_ask_into_allow() {
        // Read deny denies the rest of that resource only.
        let m = with(
            &PolicyMatrix::default(),
            cell(Resource::Projects, Deny, Allow, Allow, false),
        );
        assert_eq!(
            m.enforced(Resource::Projects),
            Policy {
                read: Deny,
                write: Deny,
                delete: Deny
            }
        );
        assert_eq!(m.enforced(Resource::Tasks), Policy::default());
        // Read ask does not restrict the others.
        let q = with(
            &PolicyMatrix::default(),
            cell(Resource::Tasks, Ask, Allow, Allow, false),
        );
        assert_eq!(q.enforced(Resource::Tasks).write, Allow);

        for d in ALL_D {
            for r in Resource::ALL {
                let m = with(&PolicyMatrix::default(), cell(r, Allow, d, Ask, true));
                let w = m.enforced(r).write;
                let supported = r.has(Category::Write);
                let offered = r.always_allow_offered();
                let expected = match (supported, d, offered) {
                    (false, _, _) => Deny,
                    (true, Ask, true) => Allow,
                    (true, d, _) => d,
                };
                assert_eq!(w, expected, "{r:?} write={d:?}");
            }
        }
        // Deletes are never silent through the flag.
        let m = with(
            &PolicyMatrix::default(),
            cell(Resource::TimeEntries, Allow, Ask, Ask, true),
        );
        assert_eq!(m.enforced(Resource::TimeEntries).delete, Ask);
    }

    #[test]
    fn decide_and_decide_all_take_the_strictest() {
        let m = with(
            &with(
                &PolicyMatrix::default(),
                cell(Resource::Tags, Allow, Deny, Ask, false),
            ),
            cell(Resource::Activities, Allow, Allow, Allow, false),
        );
        assert_eq!(decide(&m, None, Perm::write(Resource::Tags)), Deny);
        assert_eq!(decide(&m, None, Perm::delete(Resource::Tags)), Ask);
        assert_eq!(decide(&m, None, Perm::read(Resource::Tags)), Allow);
        let needs = |v: &[Perm]| decide_all(&m, None, v);
        assert_eq!(
            needs(&[Perm::read(Resource::Tags), Perm::write(Resource::Activities)]),
            Allow
        );
        assert_eq!(
            needs(&[Perm::write(Resource::Activities), Perm::delete(Resource::Tags)]),
            Ask
        );
        assert_eq!(
            needs(&[
                Perm::delete(Resource::Tags),
                Perm::write(Resource::Tags),
                Perm::read(Resource::Projects)
            ]),
            Deny
        );
        // A cap tightens, never loosens.
        let cap = PolicyMatrix::preset(PolicyPreset::ReadOnly);
        assert_eq!(decide(&m, Some(&cap), Perm::write(Resource::Activities)), Deny);
        assert_eq!(decide(&m, Some(&cap), Perm::read(Resource::Activities)), Allow);
        let ask_all = PolicyMatrix::default();
        assert_eq!(decide(&ask_all, Some(&m), Perm::write(Resource::Tags)), Deny);
    }

    #[test]
    fn readable_lists_the_resources_whose_read_is_allow() {
        let m = with(
            &with(
                &PolicyMatrix::default(),
                cell(Resource::Projects, Ask, Allow, Allow, false),
            ),
            cell(Resource::Tags, Deny, Deny, Deny, false),
        );
        let set = readable(&m, None);
        assert!(!set.contains(Resource::Projects) && !set.contains(Resource::Tags));
        assert_eq!(set.iter().count(), 7);
        assert_eq!(readable(&PolicyMatrix::default(), None), ResourceSet::ALL);
        assert_eq!(readable(&PolicyMatrix::from_cells([]), None), ResourceSet::EMPTY);
    }

    #[test]
    fn legacy_summary_is_the_strictest_per_action_over_resources_that_have_it() {
        let m = with(
            &PolicyMatrix::default(),
            cell(Resource::Tags, Allow, Deny, Allow, false),
        );
        assert_eq!(
            m.legacy_summary(),
            Policy {
                read: Allow,
                write: Deny,
                delete: Ask
            }
        );
        // The always-allow flag never loosens it.
        let f = with(
            &PolicyMatrix::default(),
            cell(Resource::TimeEntries, Allow, Ask, Ask, true),
        );
        assert_eq!(f.legacy_summary(), Policy::default());
        // Read deny on one resource denies its write and delete, so the summary does too.
        let d = with(
            &PolicyMatrix::default(),
            cell(Resource::Reports, Deny, Deny, Deny, false),
        );
        assert_eq!(d.legacy_summary().read, Deny);
        assert_eq!(PolicyMatrix::from_cells([]).legacy_summary().write, Deny);
    }

    #[test]
    fn resource_strings_round_trip_and_actions_match_the_table() {
        for r in Resource::ALL {
            assert_eq!(Resource::parse(r.as_str()), Some(r));
            assert!(r.has(Category::Read));
        }
        assert_eq!(Resource::parse("nope"), None);
        assert_eq!(Resource::Context.actions(), &[Category::Read]);
        assert_eq!(Resource::Reports.actions(), &[Category::Read]);
        assert_eq!(Resource::Timer.actions(), &[Category::Read, Category::Write]);
        assert!(Resource::ALL.iter().filter(|r| r.always_allow_offered()).eq([
            Resource::TimeEntries,
            Resource::Timer,
            Resource::Tasks
        ]
        .iter()));
        let json = serde_json::to_value(Resource::CostCenters).unwrap();
        assert_eq!(json, serde_json::json!("costCenters"));
        assert_eq!(ResourceSet::ALL.iter().count(), 9);
    }

    #[test]
    fn serde_is_camel_case() {
        let json = serde_json::to_value(Policy::default()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"read":"allow","write":"ask","delete":"ask"})
        );
        let c = serde_json::to_value(PolicyMatrix::default().cells[1]).unwrap();
        assert_eq!(
            c,
            serde_json::json!({"resource":"timeEntries","read":"allow","write":"ask","delete":"ask","alwaysAllowWrite":false})
        );
    }
}
