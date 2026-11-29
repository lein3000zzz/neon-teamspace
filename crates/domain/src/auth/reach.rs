//! Where a token works: the account and every workspace its identity is in, or inside some
//! workspaces alone.
//!
//! A person's API token works across the instance, or in the one workspace it is bound to.
//! An OAuth token works in the workspaces its grant names, in every workspace of its
//! person's, or, with full access, across the account. Whatever a token names, it never
//! passes its identity's own memberships: each use still reads the identity's live role in
//! the workspace it acts in.

use std::collections::BTreeSet;

use uuid::Uuid;

/// The workspaces a credential that works inside workspaces may act in. It never passes its
/// identity's own memberships: a workspace it names that its identity is not in, it does not
/// reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceScope {
    /// Every workspace its identity is in, now and later.
    All,
    /// These alone. Made with at least one; deleting a workspace may leave none, and then it
    /// reaches nothing.
    Only(BTreeSet<Uuid>),
}

impl WorkspaceScope {
    /// One workspace alone.
    pub fn one(id: Uuid) -> Self {
        Self::Only(BTreeSet::from([id]))
    }

    /// Whether it names `id`: every workspace does.
    pub fn contains(&self, id: Uuid) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.contains(&id),
        }
    }

    /// The one workspace of a scope of exactly one.
    pub fn single(&self) -> Option<Uuid> {
        match self {
            Self::Only(ids) if ids.len() == 1 => ids.first().copied(),
            _ => None,
        }
    }

    /// Whether it names no workspace at all, as one whose workspaces all went may.
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Only(ids) if ids.is_empty())
    }

    /// Whether every workspace `self` names, `wider` names too.
    pub fn within(&self, wider: &Self) -> bool {
        match (self, wider) {
            (_, Self::All) => true,
            (Self::All, Self::Only(_)) => false,
            (Self::Only(narrow), Self::Only(wide)) => narrow.is_subset(wide),
        }
    }

    /// What both name.
    pub fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::All, other) | (other, Self::All) => other.clone(),
            (Self::Only(a), Self::Only(b)) => Self::Only(a.intersection(b).copied().collect()),
        }
    }

    /// The workspaces it names, in order; `None` for every workspace.
    pub fn ids(&self) -> Option<Vec<Uuid>> {
        match self {
            Self::All => None,
            Self::Only(ids) => Some(ids.iter().copied().collect()),
        }
    }
}

/// Where a token works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// The account's own routes, and every workspace its identity is in: a person's API token
    /// across the instance, and an OAuth token with full access.
    Account,
    /// Inside workspaces alone. The account's and the instance admins' routes refuse it.
    Workspaces(WorkspaceScope),
}

impl Reach {
    /// One workspace alone.
    pub fn workspace(id: Uuid) -> Self {
        Self::Workspaces(WorkspaceScope::one(id))
    }

    /// An API token's reach, from the workspace it is bound to, if any.
    pub fn bound(workspace_id: Option<Uuid>) -> Self {
        workspace_id.map_or(Self::Account, Self::workspace)
    }

    /// Whether it reaches the account's own routes, and so every workspace.
    pub fn account_wide(&self) -> bool {
        matches!(self, Self::Account)
    }

    /// Whether it may act in `workspace_id` at all, as far as the identity is in it.
    pub fn reaches(&self, workspace_id: Uuid) -> bool {
        match self {
            Self::Account => true,
            Self::Workspaces(scope) => scope.contains(workspace_id),
        }
    }

    /// The one workspace of a reach of exactly one.
    pub fn single(&self) -> Option<Uuid> {
        match self {
            Self::Account => None,
            Self::Workspaces(scope) => scope.single(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn only(ids: &[u128]) -> WorkspaceScope {
        WorkspaceScope::Only(ids.iter().copied().map(id).collect())
    }

    #[test]
    fn a_scope_of_one_names_its_workspace_alone() {
        let scope = WorkspaceScope::one(id(1));

        assert!(scope.contains(id(1)));
        assert!(!scope.contains(id(2)));
        assert_eq!(scope.single(), Some(id(1)));
        assert!(!scope.is_empty());
        assert_eq!(scope, only(&[1]));
    }

    #[test]
    fn all_names_every_workspace_and_no_single_one() {
        let all = WorkspaceScope::All;

        assert!(all.contains(id(1)) && all.contains(id(2)));
        assert_eq!(all.single(), None);
        assert!(!all.is_empty());
        assert_eq!(all.ids(), None);
        assert_eq!(only(&[1, 2]).single(), None, "two are not one");
    }

    #[test]
    fn within_orders_scopes_from_one_workspace_to_all() {
        let all = WorkspaceScope::All;
        for (narrow, wide, within) in [
            (only(&[1]), only(&[1, 2]), true),
            (only(&[1, 2]), only(&[1]), false),
            (only(&[1]), all.clone(), true),
            (all.clone(), only(&[1]), false),
            (all.clone(), all.clone(), true),
            (only(&[1]), only(&[1]), true),
            (only(&[]), only(&[1]), true),
            (only(&[3]), only(&[1, 2]), false),
        ] {
            assert_eq!(narrow.within(&wide), within, "{narrow:?} within {wide:?}");
        }
    }

    #[test]
    fn an_intersection_keeps_what_both_name() {
        let all = WorkspaceScope::All;

        assert_eq!(only(&[1, 2]).intersect(&only(&[2, 3])), only(&[2]));
        assert_eq!(all.intersect(&only(&[1])), only(&[1]));
        assert_eq!(only(&[1]).intersect(&all), only(&[1]));
        assert_eq!(only(&[1]).intersect(&only(&[2])), only(&[]));
        assert_eq!(all.intersect(&all), all);
    }

    #[test]
    fn an_empty_scope_reaches_nothing() {
        let none = only(&[]);

        assert!(none.is_empty());
        assert!(!none.contains(id(1)));
        assert_eq!(none.single(), None);
        assert!(!Reach::Workspaces(none).reaches(id(1)));
    }

    #[test]
    fn an_api_tokens_binding_is_its_reach() {
        assert_eq!(Reach::bound(None), Reach::Account);
        assert_eq!(
            Reach::bound(Some(id(1))),
            Reach::Workspaces(WorkspaceScope::one(id(1)))
        );
        assert_eq!(Reach::bound(Some(id(1))).single(), Some(id(1)));
        assert_eq!(Reach::Account.single(), None);
        assert!(Reach::Account.reaches(id(7)));
        assert!(!Reach::workspace(id(1)).reaches(id(2)));
    }

    #[test]
    fn only_the_account_reach_is_account_wide() {
        assert!(Reach::Account.account_wide());
        assert!(!Reach::workspace(id(1)).account_wide());
        assert!(!Reach::Workspaces(WorkspaceScope::All).account_wide());
        assert!(!Reach::Workspaces(only(&[1, 2])).account_wide());
    }
}
