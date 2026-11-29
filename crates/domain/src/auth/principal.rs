//! Who a request acts as, and what that lets it do.

use uuid::Uuid;

use super::reach::{Reach, WorkspaceScope};
use super::token::Scope;
use super::user::User;
use crate::workspaces::WorkspaceRole;

/// How a request proved who it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// A browser session's cookie. The user themself, with every scope.
    Session { id: Uuid },
    /// An API token or an OAuth access token, limited to its scopes as its owner's role
    /// allows them now, and to where it works.
    Token {
        id: Uuid,
        name: String,
        scopes: Vec<Scope>,
        /// Where it works.
        reach: Reach,
        /// The OAuth grant it was issued from; `None` for an API token.
        grant_id: Option<Uuid>,
    },
}

/// An authenticated identity, and how: a person, or an agent acting for its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub user: User,
    pub credential: Credential,
}

impl Principal {
    /// Signed in at a browser, not with a token. Managing passwords, sessions and tokens
    /// needs this.
    pub fn via_session(&self) -> bool {
        matches!(self.credential, Credential::Session { .. })
    }

    /// The session's id, for a browser session.
    pub fn session_id(&self) -> Option<Uuid> {
        match self.credential {
            Credential::Session { id } => Some(id),
            Credential::Token { .. } => None,
        }
    }

    /// The OAuth grant its token was issued from, for an OAuth access token.
    pub fn via_grant(&self) -> Option<Uuid> {
        match self.credential {
            Credential::Session { .. } => None,
            Credential::Token { grant_id, .. } => grant_id,
        }
    }

    /// A session, or a token whose reach is the account: a person's API token across the
    /// instance, or an OAuth token with full access. The account's routes need this.
    pub fn account_wide(&self) -> bool {
        match &self.credential {
            Credential::Session { .. } => true,
            Credential::Token { reach, .. } => reach.account_wide(),
        }
    }

    /// Whether it may act in `workspace_id` at all, as far as its identity is in it: a
    /// session reaches every workspace, a token as its reach says.
    pub fn reaches(&self, workspace_id: Uuid) -> bool {
        match &self.credential {
            Credential::Session { .. } => true,
            Credential::Token { reach, .. } => reach.reaches(workspace_id),
        }
    }

    /// The one workspace of a token that reaches one: a bound API token's, an agent's, a
    /// grant's to one workspace. Unset for a session, and for a token across the account
    /// or of several workspaces.
    pub fn single_workspace(&self) -> Option<Uuid> {
        match &self.credential {
            Credential::Session { .. } => None,
            Credential::Token { reach, .. } => reach.single(),
        }
    }

    /// The workspaces a token inside workspaces is kept to; `None` for a session and for a
    /// token across the account.
    pub fn workspace_scope(&self) -> Option<&WorkspaceScope> {
        match &self.credential {
            Credential::Token {
                reach: Reach::Workspaces(scope),
                ..
            } => Some(scope),
            _ => None,
        }
    }

    /// Why what belongs to the account refuses a token inside workspaces, as its holder
    /// reads it: a token of one workspace is told so, as it always was.
    pub fn bound_refusal(&self) -> &'static str {
        if self.single_workspace().is_some() {
            "this API token is bound to one workspace, and works on its routes alone"
        } else {
            "this token works inside some workspaces alone: the account's routes need a \
             browser session, an API token across the instance, or a connection with full \
             access"
        }
    }

    /// Whether the principal's scopes allow `scope`. A session has every scope. Every
    /// scope brings read, so a token with any scope reads.
    pub fn can(&self, scope: Scope) -> bool {
        match &self.credential {
            Credential::Session { .. } => true,
            Credential::Token { scopes, .. } => {
                scope == Scope::Read && !scopes.is_empty() || scopes.contains(&scope)
            }
        }
    }

    /// Whether its workspace role, rather than its instance role, decides what the admin
    /// scope does: a token inside workspaces, and every OAuth token, which manages only with
    /// the admin scope.
    fn role_capped(&self) -> bool {
        !self.account_wide() || self.via_grant().is_some()
    }

    /// An instance admin, through a session or an account-wide token with the admin scope.
    /// A token inside workspaces never is.
    pub fn is_admin(&self) -> bool {
        self.user.is_admin() && self.can(Scope::Admin) && self.account_wide()
    }

    /// The scopes the principal has, in [`Scope::ALL`] order. Admin shows for an instance
    /// admin, and for every token whose workspace role decides it: those inside workspaces,
    /// and every OAuth token.
    pub fn scopes(&self) -> Vec<Scope> {
        let capped = self.role_capped();
        Scope::ALL
            .iter()
            .copied()
            .filter(|scope| self.can(*scope))
            .filter(|scope| *scope != Scope::Admin || self.user.is_admin() || capped)
            .collect()
    }

    /// The role the rules see the principal in, in `workspace_id`, where its identity's
    /// role is `role`: none in a workspace its token does not reach, and, without the admin
    /// scope, member at most for a token inside workspaces and for every OAuth token, so
    /// that it manages nothing.
    pub fn role_in(
        &self,
        workspace_id: Uuid,
        role: Option<WorkspaceRole>,
    ) -> Option<WorkspaceRole> {
        if !self.reaches(workspace_id) {
            return None;
        }
        match role {
            Some(role) if role.manages() && self.role_capped() && !self.can(Scope::Admin) => {
                Some(WorkspaceRole::Member)
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::auth::{Email, Role, UserKind};

    fn user(role: Role) -> User {
        let now = OffsetDateTime::UNIX_EPOCH;
        User {
            id: Uuid::now_v7(),
            kind: UserKind::Human,
            email: Some(Email::parse("ada@example.com").expect("valid")),
            display_name: "Ada".into(),
            role,
            hue_override: None,
            email_verified_at: Some(now),
            disabled_at: None,
            created_at: now,
            updated_at: now,
            workspace_id: None,
            owner_id: None,
        }
    }

    fn reaching(role: Role, scopes: &[Scope], reach: Reach, grant_id: Option<Uuid>) -> Principal {
        Principal {
            user: user(role),
            credential: Credential::Token {
                id: Uuid::now_v7(),
                name: "ci".into(),
                scopes: scopes.to_vec(),
                reach,
                grant_id,
            },
        }
    }

    fn bound_token(role: Role, scopes: &[Scope], workspace_id: Option<Uuid>) -> Principal {
        reaching(role, scopes, Reach::bound(workspace_id), None)
    }

    fn token(role: Role, scopes: &[Scope]) -> Principal {
        bound_token(role, scopes, None)
    }

    fn oauth(role: Role, scopes: &[Scope], reach: Reach) -> Principal {
        reaching(role, scopes, reach, Some(Uuid::now_v7()))
    }

    fn session(role: Role) -> Principal {
        Principal {
            user: user(role),
            credential: Credential::Session { id: Uuid::now_v7() },
        }
    }

    fn several(ids: &[Uuid]) -> Reach {
        Reach::Workspaces(WorkspaceScope::Only(ids.iter().copied().collect()))
    }

    #[test]
    fn a_session_has_every_scope_its_role_allows() {
        let admin = session(Role::Admin);
        let member = session(Role::User);

        assert!(admin.via_session() && admin.session_id().is_some());
        assert!(Scope::ALL.iter().all(|scope| admin.can(*scope)));
        assert!(admin.is_admin());
        assert!(!member.is_admin());
        assert_eq!(member.scopes(), [Scope::Read, Scope::Write]);
        assert_eq!(admin.scopes(), Scope::ALL);
        assert_eq!(admin.single_workspace(), None);
        assert!(admin.account_wide() && admin.workspace_scope().is_none());
        assert_eq!(admin.via_grant(), None);
    }

    #[test]
    fn a_token_has_its_scopes_and_read_with_any() {
        let writer = token(Role::User, &[Scope::Write]);
        let reader = token(Role::User, &[Scope::Read]);
        let nothing = token(Role::User, &[]);

        assert!(!writer.via_session() && writer.session_id().is_none());
        assert!(writer.can(Scope::Read) && writer.can(Scope::Write));
        assert!(reader.can(Scope::Read) && !reader.can(Scope::Write));
        assert!(!nothing.can(Scope::Read));
        assert_eq!(writer.scopes(), [Scope::Read, Scope::Write]);
    }

    #[test]
    fn admin_needs_both_the_role_and_the_scope() {
        assert!(token(Role::Admin, &[Scope::Admin]).is_admin());
        assert!(!token(Role::Admin, &[Scope::Read, Scope::Write]).is_admin());
        assert!(!token(Role::User, &[Scope::Admin]).is_admin());
        assert_eq!(
            token(Role::Admin, &[Scope::Admin]).scopes(),
            [Scope::Read, Scope::Admin]
        );
    }

    #[test]
    fn a_bound_token_works_in_its_workspace_alone_and_is_never_an_instance_admin() {
        let here = Uuid::from_u128(1);
        let there = Uuid::from_u128(2);
        let bound = bound_token(Role::Admin, &[Scope::Admin], Some(here));
        let across = token(Role::User, &[Scope::Read]);

        assert_eq!(bound.single_workspace(), Some(here));
        assert!(bound.reaches(here) && !bound.reaches(there));
        assert!(!bound.account_wide());
        assert!(
            !bound.is_admin(),
            "an instance admin's bound token stays out"
        );
        assert_eq!(bound.scopes(), [Scope::Read, Scope::Admin]);
        assert!(across.reaches(here) && across.reaches(there));
        assert!(across.account_wide());
        assert_eq!(
            bound.role_in(there, Some(WorkspaceRole::Owner)),
            None,
            "another workspace is out of its reach"
        );
        assert_eq!(
            across.role_in(there, Some(WorkspaceRole::Owner)),
            Some(WorkspaceRole::Owner)
        );
        assert_eq!(session(Role::User).role_in(there, None), None);
    }

    #[test]
    fn a_bound_token_manages_only_with_the_admin_scope() {
        let here = Uuid::from_u128(1);
        let writer = bound_token(Role::User, &[Scope::Read, Scope::Write], Some(here));
        let admin = bound_token(Role::User, &[Scope::Write, Scope::Admin], Some(here));
        let across = token(Role::User, &[Scope::Write]);

        for role in WorkspaceRole::ALL {
            let capped = if role.manages() {
                WorkspaceRole::Member
            } else {
                *role
            };
            assert_eq!(writer.role_in(here, Some(*role)), Some(capped), "{role}");
            assert_eq!(admin.role_in(here, Some(*role)), Some(*role), "{role}");
            assert_eq!(across.role_in(here, Some(*role)), Some(*role), "{role}");
        }
        assert_eq!(writer.role_in(here, None), None);
    }

    #[test]
    fn a_token_of_several_workspaces_reaches_those_alone_and_never_the_account() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let token = oauth(Role::Admin, &[Scope::Read, Scope::Admin], several(&[a, b]));

        assert!(token.reaches(a) && token.reaches(b) && !token.reaches(c));
        assert!(!token.account_wide() && !token.is_admin());
        assert_eq!(token.single_workspace(), None);
        assert_eq!(
            token.workspace_scope(),
            Some(&WorkspaceScope::Only([a, b].into()))
        );
        assert_eq!(token.role_in(c, Some(WorkspaceRole::Owner)), None);
        assert_eq!(
            token.role_in(a, Some(WorkspaceRole::Owner)),
            Some(WorkspaceRole::Owner)
        );
        assert_eq!(token.role_in(b, None), None, "not a member of it");
    }

    #[test]
    fn every_workspace_reaches_any_workspace_but_never_the_account_or_the_instance() {
        let all = oauth(
            Role::Admin,
            Scope::ALL,
            Reach::Workspaces(WorkspaceScope::All),
        );
        let anywhere = Uuid::from_u128(42);

        assert!(all.reaches(anywhere));
        assert!(!all.account_wide());
        assert!(!all.is_admin(), "an instance admin's token stays out");
        assert_eq!(all.single_workspace(), None);
        assert_eq!(all.workspace_scope(), Some(&WorkspaceScope::All));
        assert_eq!(all.scopes(), Scope::ALL, "admin decides its workspace role");
    }

    #[test]
    fn full_access_is_account_wide_and_an_instance_admin_only_with_the_admin_scope() {
        let grant = Uuid::now_v7();
        let full = |role, scopes: &[Scope]| reaching(role, scopes, Reach::Account, Some(grant));

        let admin = full(Role::Admin, &[Scope::Read, Scope::Write, Scope::Admin]);
        assert!(admin.account_wide() && admin.is_admin());
        assert_eq!(admin.via_grant(), Some(grant));
        assert_eq!(admin.workspace_scope(), None);
        assert!(!full(Role::Admin, &[Scope::Read, Scope::Write]).is_admin());
        assert!(!full(Role::User, &[Scope::Admin]).is_admin());
        assert_eq!(
            full(Role::User, &[Scope::Read, Scope::Admin]).scopes(),
            [Scope::Read, Scope::Admin],
            "admin shows, as it decides the workspace role"
        );
        assert!(full(Role::User, &[Scope::Read]).reaches(Uuid::from_u128(9)));
    }

    #[test]
    fn an_oauth_token_manages_only_with_the_admin_scope_at_every_level() {
        let here = Uuid::from_u128(1);
        for reach in [
            Reach::workspace(here),
            several(&[here, Uuid::from_u128(2)]),
            Reach::Workspaces(WorkspaceScope::All),
            Reach::Account,
        ] {
            let writer = oauth(Role::User, &[Scope::Read, Scope::Write], reach.clone());
            let admin = oauth(Role::User, &[Scope::Write, Scope::Admin], reach.clone());
            for role in WorkspaceRole::ALL {
                let capped = if role.manages() {
                    WorkspaceRole::Member
                } else {
                    *role
                };
                assert_eq!(
                    writer.role_in(here, Some(*role)),
                    Some(capped),
                    "{reach:?} {role}"
                );
                assert_eq!(
                    admin.role_in(here, Some(*role)),
                    Some(*role),
                    "{reach:?} {role}"
                );
            }
        }
    }

    #[test]
    fn an_api_token_across_the_instance_keeps_its_role_as_before() {
        let here = Uuid::from_u128(1);
        let across = token(Role::User, &[Scope::Read, Scope::Write]);

        for role in WorkspaceRole::ALL {
            assert_eq!(across.role_in(here, Some(*role)), Some(*role), "{role}");
        }
        assert_eq!(across.scopes(), [Scope::Read, Scope::Write]);
        assert_eq!(
            token(Role::User, &[Scope::Admin]).scopes(),
            [Scope::Read],
            "admin across the instance is the instance admins' alone"
        );
    }
}
