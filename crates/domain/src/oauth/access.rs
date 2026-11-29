//! How far a grant reaches: workspace access, to the workspaces the person chose or to every
//! workspace of theirs, or full access, which acts as the person wherever they may but for
//! what only a browser session does.
//!
//! A client acting as one of the person's agents works in that agent's one workspace alone,
//! with workspace access, as an agent is a member of one workspace. A code and a token keep
//! the access they were given, and a token works within what it was given that its grant
//! still has: narrowing a grant narrows every token at once, and consenting to more later
//! widens no token issued before.

use std::collections::BTreeSet;

use uuid::Uuid;

use super::consent::Identity;
use crate::auth::{Reach, Scope, WorkspaceScope};

text_enum! {
    /// How far a client acting as a person reaches.
    Level {
        /// Inside the workspaces chosen, or all of them.
        Workspaces => "workspaces",
        /// Wherever the person may, but for what only a browser session does.
        Full => "full",
    }
}

/// How far a grant, a code or a token reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// Inside these workspaces, as far as the person is in each.
    Workspaces(WorkspaceScope),
    /// The account, and every workspace the person is in, now and later.
    Full,
}

impl Access {
    /// Workspace access to one workspace: every agent's, and every grant made before access
    /// levels.
    pub fn workspace(id: Uuid) -> Self {
        Self::Workspaces(WorkspaceScope::one(id))
    }

    pub fn level(&self) -> Level {
        match self {
            Self::Workspaces(_) => Level::Workspaces,
            Self::Full => Level::Full,
        }
    }

    /// Where a token of this access works.
    pub fn reach(&self) -> Reach {
        match self {
            Self::Workspaces(scope) => Reach::Workspaces(scope.clone()),
            Self::Full => Reach::Account,
        }
    }

    /// Its one workspace, for workspace access to exactly one.
    pub fn single_workspace(&self) -> Option<Uuid> {
        match self {
            Self::Workspaces(scope) => scope.single(),
            Self::Full => None,
        }
    }

    /// Whether everything `self` reaches, `wider` reaches too: workspace access is within
    /// full access, and never the other way.
    pub fn within(&self, wider: &Self) -> bool {
        match (self, wider) {
            (_, Self::Full) => true,
            (Self::Full, Self::Workspaces(_)) => false,
            (Self::Workspaces(narrow), Self::Workspaces(wide)) => narrow.within(wide),
        }
    }

    /// What both reach.
    pub fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Full, other) | (other, Self::Full) => other.clone(),
            (Self::Workspaces(a), Self::Workspaces(b)) => Self::Workspaces(a.intersect(b)),
        }
    }

    /// Whether it reaches no workspace at all: workspace access to some, all of them gone.
    pub fn reaches_nothing(&self) -> bool {
        matches!(self, Self::Workspaces(scope) if scope.is_empty())
    }

    /// As kept: its level, whether it is every workspace, and the workspaces it names.
    pub fn parts(&self) -> (Level, bool, Vec<Uuid>) {
        match self {
            Self::Full => (Level::Full, false, Vec::new()),
            Self::Workspaces(WorkspaceScope::All) => (Level::Workspaces, true, Vec::new()),
            Self::Workspaces(WorkspaceScope::Only(ids)) => {
                (Level::Workspaces, false, ids.iter().copied().collect())
            }
        }
    }

    /// From the columns; `None` for a combination the constraints forbid. Workspace access
    /// naming no workspace is a grant whose workspaces all went, which reaches nothing.
    pub fn from_parts(level: Level, all: bool, ids: &[Uuid]) -> Option<Self> {
        match (level, all) {
            (Level::Full, false) if ids.is_empty() => Some(Self::Full),
            (Level::Workspaces, true) if ids.is_empty() => {
                Some(Self::Workspaces(WorkspaceScope::All))
            }
            (Level::Workspaces, false) => Some(Self::Workspaces(WorkspaceScope::Only(
                ids.iter().copied().collect(),
            ))),
            _ => None,
        }
    }
}

/// What the person chose on the consent page, or in connected apps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessChoice {
    pub level: Level,
    pub all_workspaces: bool,
    pub workspace_ids: Vec<Uuid>,
}

impl AccessChoice {
    /// Workspace access to one workspace, as a consent naming one workspace means.
    pub fn one(workspace_id: Uuid) -> Self {
        Self {
            level: Level::Workspaces,
            all_workspaces: false,
            workspace_ids: vec![workspace_id],
        }
    }
}

/// An access a person cannot choose.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidAccess {
    #[error("choose at least one workspace, or all of them")]
    NoWorkspace,
    #[error("full access reaches every workspace: name none")]
    FullNamesWorkspaces,
    #[error("all workspaces names no workspace besides")]
    AllAndSome,
    #[error("an agent works in its own workspace alone, with workspace access")]
    AgentReach,
    #[error("no such workspace")]
    NotTheirs(Uuid),
    #[error("full access is turned off on this server")]
    FullOff,
    #[error("this is more than the app has: connect it again from the app to give it more")]
    Wider,
    #[error("keep at least one scope, or disconnect the app")]
    NoScope,
}

/// The access a person chose, for `identity`, among `theirs`, the workspaces they are in (an
/// agent's one workspace for an agent), with full access on or off.
pub fn chosen_access(
    choice: &AccessChoice,
    identity: Identity,
    theirs: &BTreeSet<Uuid>,
    full_on: bool,
) -> Result<Access, InvalidAccess> {
    if let Identity::Agent(_) = identity {
        return match (
            choice.level,
            choice.all_workspaces,
            choice.workspace_ids.as_slice(),
        ) {
            (Level::Workspaces, false, [id]) if theirs.contains(id) => Ok(Access::workspace(*id)),
            (Level::Workspaces, false, [id]) => Err(InvalidAccess::NotTheirs(*id)),
            _ => Err(InvalidAccess::AgentReach),
        };
    }
    match choice.level {
        Level::Full => {
            if choice.all_workspaces || !choice.workspace_ids.is_empty() {
                return Err(InvalidAccess::FullNamesWorkspaces);
            }
            if !full_on {
                return Err(InvalidAccess::FullOff);
            }
            Ok(Access::Full)
        }
        Level::Workspaces if choice.all_workspaces => {
            if !choice.workspace_ids.is_empty() {
                return Err(InvalidAccess::AllAndSome);
            }
            Ok(Access::Workspaces(WorkspaceScope::All))
        }
        Level::Workspaces => {
            if choice.workspace_ids.is_empty() {
                return Err(InvalidAccess::NoWorkspace);
            }
            if let Some(stranger) = choice.workspace_ids.iter().find(|id| !theirs.contains(id)) {
                return Err(InvalidAccess::NotTheirs(*stranger));
            }
            Ok(Access::Workspaces(WorkspaceScope::Only(
                choice.workspace_ids.iter().copied().collect(),
            )))
        }
    }
}

/// The scopes a client acting as the person may get with `access`, in [`Scope::ALL`] order.
/// Read and write always. Admin with full access and with every workspace, which may hold
/// workspaces they own later; with some workspaces, when they own or administer one of them,
/// as `manages` says.
pub fn person_scopes(access: &Access, manages: impl Fn(Uuid) -> bool) -> Vec<Scope> {
    let admin = match access {
        Access::Full | Access::Workspaces(WorkspaceScope::All) => true,
        Access::Workspaces(WorkspaceScope::Only(ids)) => ids.iter().any(|id| manages(*id)),
    };
    Scope::ALL
        .iter()
        .copied()
        .filter(|scope| *scope != Scope::Admin || admin)
        .collect()
}

/// A change from connected apps: the same or narrower in access and in scopes, with
/// something left of each.
pub fn check_narrowing(
    had: &Access,
    had_scopes: &[Scope],
    to: &Access,
    to_scopes: &[Scope],
) -> Result<(), InvalidAccess> {
    if to.reaches_nothing() {
        return Err(InvalidAccess::NoWorkspace);
    }
    if to_scopes.is_empty() {
        return Err(InvalidAccess::NoScope);
    }
    if !to.within(had) || to_scopes.iter().any(|scope| !had_scopes.contains(scope)) {
        return Err(InvalidAccess::Wider);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::IdentityMode;
    use crate::oauth::offered_scopes;
    use crate::workspaces::WorkspaceRole;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn only(ids: &[u128]) -> Access {
        Access::Workspaces(WorkspaceScope::Only(ids.iter().copied().map(id).collect()))
    }

    fn all() -> Access {
        Access::Workspaces(WorkspaceScope::All)
    }

    fn some(ids: &[u128]) -> AccessChoice {
        AccessChoice {
            level: Level::Workspaces,
            all_workspaces: false,
            workspace_ids: ids.iter().copied().map(id).collect(),
        }
    }

    fn every() -> AccessChoice {
        AccessChoice {
            level: Level::Workspaces,
            all_workspaces: true,
            workspace_ids: Vec::new(),
        }
    }

    fn full() -> AccessChoice {
        AccessChoice {
            level: Level::Full,
            all_workspaces: false,
            workspace_ids: Vec::new(),
        }
    }

    fn theirs() -> BTreeSet<Uuid> {
        [id(1), id(2), id(3)].into()
    }

    #[test]
    fn a_choice_of_some_workspaces_names_each_once() {
        assert_eq!(
            chosen_access(&some(&[2, 1, 2]), Identity::Person, &theirs(), true),
            Ok(only(&[1, 2]))
        );
        assert_eq!(
            chosen_access(&AccessChoice::one(id(3)), Identity::Person, &theirs(), true),
            Ok(Access::workspace(id(3)))
        );
    }

    #[test]
    fn a_choice_names_a_workspace_or_all_of_them() {
        assert_eq!(
            chosen_access(&some(&[]), Identity::Person, &theirs(), true),
            Err(InvalidAccess::NoWorkspace)
        );
        assert_eq!(
            chosen_access(&every(), Identity::Person, &theirs(), true),
            Ok(all())
        );
        assert_eq!(
            chosen_access(&every(), Identity::Person, &BTreeSet::new(), true),
            Ok(all()),
            "every workspace needs none yet"
        );
    }

    #[test]
    fn a_workspace_the_person_is_not_in_is_not_theirs() {
        assert_eq!(
            chosen_access(&some(&[1, 9]), Identity::Person, &theirs(), true),
            Err(InvalidAccess::NotTheirs(id(9)))
        );
    }

    #[test]
    fn full_access_and_all_workspaces_name_no_workspace() {
        let mut naming = full();
        naming.workspace_ids = vec![id(1)];
        assert_eq!(
            chosen_access(&naming, Identity::Person, &theirs(), true),
            Err(InvalidAccess::FullNamesWorkspaces)
        );
        naming.workspace_ids.clear();
        naming.all_workspaces = true;
        assert_eq!(
            chosen_access(&naming, Identity::Person, &theirs(), true),
            Err(InvalidAccess::FullNamesWorkspaces)
        );
        let mut both = every();
        both.workspace_ids = vec![id(1)];
        assert_eq!(
            chosen_access(&both, Identity::Person, &theirs(), true),
            Err(InvalidAccess::AllAndSome)
        );
        assert_eq!(
            chosen_access(&full(), Identity::Person, &theirs(), true),
            Ok(Access::Full)
        );
    }

    #[test]
    fn an_agent_keeps_to_its_own_workspace_with_workspace_access() {
        let agent = Identity::Agent(id(7));
        let its = BTreeSet::from([id(1)]);

        assert_eq!(
            chosen_access(&some(&[1]), agent, &its, true),
            Ok(Access::workspace(id(1)))
        );
        for choice in [some(&[1, 2]), some(&[]), every(), full()] {
            assert_eq!(
                chosen_access(&choice, agent, &its, true),
                Err(InvalidAccess::AgentReach),
                "{choice:?}"
            );
        }
        assert_eq!(
            chosen_access(&some(&[2]), agent, &its, true),
            Err(InvalidAccess::NotTheirs(id(2)))
        );
    }

    #[test]
    fn full_access_is_refused_while_turned_off() {
        assert_eq!(
            chosen_access(&full(), Identity::Person, &theirs(), false),
            Err(InvalidAccess::FullOff)
        );
        assert_eq!(
            chosen_access(&every(), Identity::Person, &theirs(), false),
            Ok(all()),
            "workspace access does not need it"
        );
    }

    #[test]
    fn one_workspace_offers_the_scopes_it_offered_before() {
        for role in WorkspaceRole::ALL {
            assert_eq!(
                person_scopes(&Access::workspace(id(1)), |_| role.manages()),
                offered_scopes(IdentityMode::User, *role),
                "{role}"
            );
        }
    }

    #[test]
    fn admin_is_offered_with_all_and_full_and_where_a_chosen_workspace_is_managed() {
        let managed = |workspace: Uuid| workspace == id(2);

        assert_eq!(person_scopes(&Access::Full, |_| false), Scope::ALL);
        assert_eq!(person_scopes(&all(), |_| false), Scope::ALL);
        assert_eq!(person_scopes(&only(&[1, 2]), managed), Scope::ALL);
        assert_eq!(
            person_scopes(&only(&[1, 3]), managed),
            [Scope::Read, Scope::Write]
        );
        assert_eq!(
            person_scopes(&only(&[]), |_| true),
            [Scope::Read, Scope::Write]
        );
    }

    #[test]
    fn narrowing_never_widens() {
        let rw = [Scope::Read, Scope::Write];
        let r = [Scope::Read];
        for (had, to, to_scopes, outcome) in [
            (Access::Full, all(), &rw[..], Ok(())),
            (all(), Access::Full, &rw[..], Err(InvalidAccess::Wider)),
            (only(&[1, 2]), only(&[1]), &rw[..], Ok(())),
            (
                only(&[1]),
                only(&[1, 2]),
                &rw[..],
                Err(InvalidAccess::Wider),
            ),
            (only(&[1]), all(), &rw[..], Err(InvalidAccess::Wider)),
            (Access::Full, only(&[1]), &rw[..], Ok(())),
            (only(&[1]), only(&[1]), &r[..], Ok(())),
            (
                only(&[1]),
                only(&[1]),
                &[Scope::Read, Scope::Admin][..],
                Err(InvalidAccess::Wider),
            ),
            (
                only(&[1]),
                only(&[]),
                &rw[..],
                Err(InvalidAccess::NoWorkspace),
            ),
            (only(&[1]), only(&[1]), &[][..], Err(InvalidAccess::NoScope)),
        ] {
            assert_eq!(
                check_narrowing(&had, &rw, &to, to_scopes),
                outcome,
                "{had:?} to {to:?} with {to_scopes:?}"
            );
        }
    }

    #[test]
    fn a_token_keeps_the_access_it_was_given_that_its_grant_still_has() {
        for (given, grant, kept) in [
            (only(&[1, 2]), only(&[1]), only(&[1])),
            (only(&[1]), only(&[1, 2]), only(&[1])),
            (all(), only(&[1]), only(&[1])),
            (only(&[1]), all(), only(&[1])),
            (Access::Full, all(), all()),
            (all(), Access::Full, all()),
            (Access::Full, Access::Full, Access::Full),
            (Access::Full, only(&[2]), only(&[2])),
            (only(&[1]), only(&[2]), only(&[])),
        ] {
            assert_eq!(given.intersect(&grant), kept, "{given:?} and {grant:?}");
        }
        assert!(only(&[1]).intersect(&only(&[2])).reaches_nothing());
        assert!(!all().reaches_nothing() && !Access::Full.reaches_nothing());
    }

    #[test]
    fn access_round_trips_through_its_parts() {
        for access in [Access::Full, all(), only(&[1]), only(&[1, 2]), only(&[])] {
            let (level, every, ids) = access.parts();
            assert_eq!(Access::from_parts(level, every, &ids), Some(access.clone()));
            assert_eq!(access.level(), level);
        }
        assert_eq!(Access::Full.reach(), Reach::Account);
        assert_eq!(all().reach(), Reach::Workspaces(WorkspaceScope::All));
        assert_eq!(only(&[1]).single_workspace(), Some(id(1)));
        assert_eq!(only(&[1, 2]).single_workspace(), None);
        assert_eq!(Access::Full.single_workspace(), None);
    }

    #[test]
    fn inconsistent_parts_read_as_nothing() {
        assert_eq!(Access::from_parts(Level::Full, true, &[]), None);
        assert_eq!(Access::from_parts(Level::Full, false, &[id(1)]), None);
        assert_eq!(Access::from_parts(Level::Workspaces, true, &[id(1)]), None);
    }

    #[test]
    fn a_grant_made_before_access_levels_reads_as_its_one_workspace() {
        assert_eq!(
            Access::from_parts(Level::Workspaces, false, &[id(1)]),
            Some(Access::Workspaces(WorkspaceScope::one(id(1))))
        );
        assert_eq!(Level::parse("workspaces"), Some(Level::Workspaces));
        assert_eq!(Level::parse("full"), Some(Level::Full));
    }
}
