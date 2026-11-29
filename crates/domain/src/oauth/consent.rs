//! Consent: whom a client may act as, how far, and with which scopes, and how its tokens'
//! scopes follow the grant afterwards.
//!
//! A person connects a client as themselves, or as one of their agents in a workspace, as
//! the setting `mcp.identities` and the workspace's agent switch allow. Acting as
//! themselves it may read and write, and administer the workspaces they own or administer;
//! acting as an agent it reads and writes, never more. The scopes a token has are the ones
//! it was given that the grant still has: consenting to fewer narrows every token at once,
//! and refreshing never widens them.

use uuid::Uuid;

use super::{Access, ErrorCode, Grant, Problem};
use crate::agents::{AgentStatus, IdentityMode, Standing};
use crate::auth::{Scope, UserKind};
use crate::workspaces::WorkspaceRole;

/// Whom a client acts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identity {
    /// The person who connects it.
    Person,
    /// One of their agents in the workspace.
    Agent(Uuid),
}

/// Which identities a workspace offers a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modes {
    /// Acting as the person.
    pub person: bool,
    /// Acting as one of their agents.
    pub agents: bool,
}

impl Modes {
    /// What `mcp.identities`, as its texts, allows, in a workspace whose agents are on or
    /// off.
    pub fn of<S: AsRef<str>>(identities: &[S], workspace_agents_on: bool) -> Self {
        Self {
            person: IdentityMode::User.among(identities),
            agents: IdentityMode::Agent.among(identities) && workspace_agents_on,
        }
    }

    /// Whether `identity` is one of them.
    pub fn allow(self, identity: Identity) -> bool {
        match identity {
            Identity::Person => self.person,
            Identity::Agent(_) => self.agents,
        }
    }
}

/// The scopes a client may get acting, as `mode` says, as a person whose role in the
/// workspace is `role` or as one of their agents, in [`Scope::ALL`] order.
pub fn offered_scopes(mode: IdentityMode, role: WorkspaceRole) -> Vec<Scope> {
    Scope::ALL
        .iter()
        .copied()
        .filter(|scope| *scope != Scope::Admin || mode == IdentityMode::User && role.manages())
        .collect()
}

/// Scopes a person cannot choose.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidChoice {
    #[error("choose at least one scope, or deny")]
    None,
    #[error("there is no scope {0:?}: the scopes are read, write and admin")]
    Unknown(String),
    #[error("the {0} scope is not offered here")]
    NotOffered(Scope),
}

/// The scopes a person chose of those `offered`: each once, in [`Scope::ALL`] order.
pub fn chosen_scopes<S: AsRef<str>>(
    chosen: &[S],
    offered: &[Scope],
) -> Result<Vec<Scope>, InvalidChoice> {
    let mut scopes = Vec::with_capacity(chosen.len());
    for text in chosen {
        let text = text.as_ref();
        let scope = Scope::parse(text).ok_or_else(|| InvalidChoice::Unknown(text.to_owned()))?;
        if !offered.contains(&scope) {
            return Err(InvalidChoice::NotOffered(scope));
        }
        scopes.push(scope);
    }
    if scopes.is_empty() {
        return Err(InvalidChoice::None);
    }
    scopes.sort();
    scopes.dedup();
    Ok(scopes)
}

/// The scopes a token has now: those it was given that the grant still has.
pub fn narrowed(given: &[Scope], grant: &[Scope]) -> Vec<Scope> {
    Scope::ALL
        .iter()
        .copied()
        .filter(|scope| given.contains(scope) && grant.contains(scope))
        .collect()
}

/// The scopes a refresh gives: those of the refresh token that the grant still has, or the
/// fewer a `scope` parameter asks for. Never one the refresh token did not have.
pub fn refreshed_scopes(
    asked: Option<&str>,
    had: &[Scope],
    grant: &[Scope],
) -> Result<Vec<Scope>, Problem> {
    let wanted = match asked {
        None => had.to_vec(),
        Some(text) => {
            let wanted = super::request::parse_scope(text).ok_or_else(|| {
                Problem::new(
                    ErrorCode::InvalidScope,
                    "the scopes are read, write and admin",
                )
            })?;
            if let Some(extra) = wanted.iter().find(|scope| !had.contains(scope)) {
                return Err(Problem::new(
                    ErrorCode::InvalidScope,
                    format!("the {extra} scope was not granted"),
                ));
            }
            wanted
        }
    };
    let scopes = narrowed(&wanted, grant);
    if scopes.is_empty() {
        Err(Problem::new(
            ErrorCode::InvalidScope,
            "none of those scopes is granted any more",
        ))
    } else {
        Ok(scopes)
    }
}

/// What decides whether a grant works now, read with it on every use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrantStanding {
    /// The person who consented cannot sign in.
    pub person_disabled: bool,
    /// Whether the person is in a workspace the grant names: one of its own, for workspace
    /// access to some. Always, for every workspace and for full access, which reach the
    /// workspaces they join later.
    pub person_in_reach: bool,
    /// What the client acts as.
    pub kind: UserKind,
    /// The owner of the identity, for an agent.
    pub owner_id: Option<Uuid>,
    /// The workspace of the identity, for an agent.
    pub identity_workspace_id: Option<Uuid>,
    /// For an agent, what decides whether it works.
    pub agent: Standing,
}

/// The settings a grant's standing depends on.
#[derive(Debug, Clone, Copy)]
pub struct AccessSettings<'a, S> {
    /// `mcp.identities`, as its texts.
    pub identities: &'a [S],
    /// `oauth.full_access`.
    pub full_access: bool,
}

impl GrantStanding {
    /// Whether `grant` works now, with `settings`: its person can sign in, and the identity
    /// it acts as is still one `mcp.identities` allows. As the person, they are in a
    /// workspace it names, and for full access, `oauth.full_access` is on. As an agent, the
    /// agent is still theirs, of the grant's workspace, and works: not deleted, nor
    /// suspended, nor switched off.
    pub fn works<S: AsRef<str>>(&self, grant: &Grant, settings: &AccessSettings<'_, S>) -> bool {
        if self.person_disabled {
            return false;
        }
        if !grant.acts_as_agent() {
            return self.kind == UserKind::Human
                && IdentityMode::User.among(settings.identities)
                && self.person_in_reach
                && (grant.access != Access::Full || settings.full_access);
        }
        self.agent_of(grant)
            && self
                .agent
                .status(self.kind, IdentityMode::Agent.among(settings.identities))
                .works()
    }

    /// Why a grant that acts as an agent stopped working when that is the agent's status
    /// alone: its person can sign in and the agent is still theirs, of the grant's
    /// workspace, but it is suspended, switched off or deleted. `None` for a grant that
    /// works, or that stopped for another reason.
    pub fn stopped_agent<S: AsRef<str>>(
        &self,
        grant: &Grant,
        identities: &[S],
    ) -> Option<AgentStatus> {
        if self.person_disabled || !grant.acts_as_agent() || !self.agent_of(grant) {
            return None;
        }
        let status = self
            .agent
            .status(self.kind, IdentityMode::Agent.among(identities));
        (!status.works()).then_some(status)
    }

    /// Whether the identity is an agent of the grant's person, in the grant's one workspace.
    fn agent_of(&self, grant: &Grant) -> bool {
        self.kind == UserKind::Agent
            && self.owner_id == Some(grant.person_id)
            && self.identity_workspace_id.is_some()
            && self.identity_workspace_id == grant.single_workspace()
    }
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::super::Audience;
    use super::*;

    const BOTH: &[&str] = &["user", "agent"];

    /// The settings with `identities` and full access on.
    fn on<'a>(identities: &'a [&'a str]) -> AccessSettings<'a, &'a str> {
        AccessSettings {
            identities,
            full_access: true,
        }
    }

    #[test]
    fn the_setting_and_the_workspace_switch_decide_the_identities() {
        let both = Modes {
            person: true,
            agents: true,
        };
        assert_eq!(Modes::of(BOTH, true), both);
        assert_eq!(
            Modes::of(BOTH, false),
            Modes {
                person: true,
                agents: false
            }
        );
        assert_eq!(
            Modes::of(&["agent"], true),
            Modes {
                person: false,
                agents: true
            }
        );
        assert_eq!(
            Modes::of(&["user"], true),
            Modes {
                person: true,
                agents: false
            }
        );
        let none: [&str; 0] = [];
        assert_eq!(
            Modes::of(&none, true),
            Modes {
                person: false,
                agents: false
            }
        );
        assert!(both.allow(Identity::Person) && both.allow(Identity::Agent(Uuid::nil())));
        assert!(!Modes::of(&["user"], true).allow(Identity::Agent(Uuid::nil())));
        assert!(!Modes::of(&["agent"], true).allow(Identity::Person));
    }

    #[test]
    fn admin_is_offered_to_owners_and_admins_acting_as_themselves() {
        for role in WorkspaceRole::ALL {
            let admin = role.manages();
            assert_eq!(
                offered_scopes(IdentityMode::User, *role).contains(&Scope::Admin),
                admin,
                "{role}"
            );
            assert_eq!(
                offered_scopes(IdentityMode::Agent, *role),
                [Scope::Read, Scope::Write],
                "an agent of an {role} reads and writes alone"
            );
        }
        assert_eq!(
            offered_scopes(IdentityMode::User, WorkspaceRole::Owner),
            Scope::ALL.to_vec()
        );
        assert_eq!(
            offered_scopes(IdentityMode::User, WorkspaceRole::Guest),
            [Scope::Read, Scope::Write]
        );
    }

    #[test]
    fn a_choice_is_some_of_the_scopes_offered() {
        let offered = [Scope::Read, Scope::Write];
        let none: [&str; 0] = [];

        assert_eq!(
            chosen_scopes(&["write", "read", "write"], &offered),
            Ok(vec![Scope::Read, Scope::Write])
        );
        assert_eq!(chosen_scopes(&none, &offered), Err(InvalidChoice::None));
        assert_eq!(
            chosen_scopes(&["read", "admin"], &offered),
            Err(InvalidChoice::NotOffered(Scope::Admin))
        );
        assert_eq!(
            chosen_scopes(&["delete"], &offered),
            Err(InvalidChoice::Unknown("delete".into()))
        );
    }

    #[test]
    fn a_token_keeps_only_what_the_grant_still_has() {
        let all = Scope::ALL;

        assert_eq!(narrowed(all, &[Scope::Read]), [Scope::Read]);
        assert_eq!(
            narrowed(&[Scope::Write, Scope::Read], all),
            [Scope::Read, Scope::Write]
        );
        assert_eq!(narrowed(&[Scope::Admin], &[Scope::Read]), []);
    }

    #[test]
    fn refreshing_never_widens() {
        let had = [Scope::Read, Scope::Write];
        let grant = Scope::ALL;

        assert_eq!(refreshed_scopes(None, &had, grant), Ok(had.to_vec()));
        assert_eq!(
            refreshed_scopes(Some("read"), &had, grant),
            Ok(vec![Scope::Read])
        );
        let wider = refreshed_scopes(Some("read admin"), &had, grant).expect_err("wider");
        assert_eq!(wider.code, ErrorCode::InvalidScope);
        assert!(wider.description.contains("admin"), "{wider}");
        assert_eq!(
            refreshed_scopes(None, &had, &[Scope::Read]),
            Ok(vec![Scope::Read]),
            "a grant narrowed since narrows the refresh"
        );
        let gone = refreshed_scopes(Some("write"), &had, &[Scope::Read]).expect_err("gone");
        assert_eq!(gone.code, ErrorCode::InvalidScope);
        let unknown = refreshed_scopes(Some("read sudo"), &had, grant).expect_err("unknown");
        assert_eq!(unknown.code, ErrorCode::InvalidScope);
    }

    fn grant(as_agent: bool) -> Grant {
        let at = OffsetDateTime::UNIX_EPOCH;
        Grant {
            id: Uuid::from_u128(1),
            client_id: Uuid::from_u128(2),
            person_id: Uuid::from_u128(3),
            user_id: Uuid::from_u128(if as_agent { 4 } else { 3 }),
            access: Access::workspace(Uuid::from_u128(5)),
            scopes: vec![Scope::Read],
            audience: Audience::Mcp,
            created_at: at,
            updated_at: at,
            last_used_at: None,
        }
    }

    const WORKING_AGENT: Standing = Standing {
        deleted: false,
        owner_active: true,
        workspace_agents_on: true,
    };

    fn person() -> GrantStanding {
        GrantStanding {
            person_disabled: false,
            person_in_reach: true,
            kind: UserKind::Human,
            owner_id: None,
            identity_workspace_id: None,
            agent: WORKING_AGENT,
        }
    }

    fn agent() -> GrantStanding {
        GrantStanding {
            kind: UserKind::Agent,
            owner_id: Some(Uuid::from_u128(3)),
            identity_workspace_id: Some(Uuid::from_u128(5)),
            ..person()
        }
    }

    #[test]
    fn a_persons_grant_works_while_they_are_in_the_workspace() {
        let mine = grant(false);

        assert!(person().works(&mine, &on(BOTH)));
        for (standing, why) in [
            (
                GrantStanding {
                    person_in_reach: false,
                    ..person()
                },
                "out of the workspace",
            ),
            (
                GrantStanding {
                    person_disabled: true,
                    ..person()
                },
                "disabled",
            ),
            (
                GrantStanding {
                    kind: UserKind::Agent,
                    ..person()
                },
                "not a person",
            ),
        ] {
            assert!(!standing.works(&mine, &on(BOTH)), "{why}");
        }
        assert!(
            !person().works(&mine, &on(&["agent"])),
            "acting as the person is switched off"
        );
    }

    #[test]
    fn an_agents_grant_works_while_the_agent_does_and_is_theirs() {
        let theirs = grant(true);

        assert!(agent().works(&theirs, &on(BOTH)));
        assert!(
            agent().works(&theirs, &on(&["agent"])),
            "acting as a person may be off"
        );
        for (standing, why) in [
            (
                GrantStanding {
                    owner_id: Some(Uuid::from_u128(9)),
                    ..agent()
                },
                "handed to someone else",
            ),
            (
                GrantStanding {
                    owner_id: None,
                    ..agent()
                },
                "its owner's account is gone",
            ),
            (
                GrantStanding {
                    identity_workspace_id: Some(Uuid::from_u128(9)),
                    ..agent()
                },
                "of another workspace",
            ),
            (
                GrantStanding {
                    person_disabled: true,
                    ..agent()
                },
                "its person disabled",
            ),
            (
                GrantStanding {
                    agent: Standing {
                        owner_active: false,
                        ..WORKING_AGENT
                    },
                    ..agent()
                },
                "suspended",
            ),
            (
                GrantStanding {
                    agent: Standing {
                        deleted: true,
                        ..WORKING_AGENT
                    },
                    ..agent()
                },
                "deleted",
            ),
            (
                GrantStanding {
                    agent: Standing {
                        workspace_agents_on: false,
                        ..WORKING_AGENT
                    },
                    ..agent()
                },
                "agents off in the workspace",
            ),
            (
                GrantStanding {
                    kind: UserKind::Integration,
                    ..agent()
                },
                "an integration",
            ),
            (
                GrantStanding {
                    kind: UserKind::Human,
                    ..agent()
                },
                "a person",
            ),
        ] {
            assert!(!standing.works(&theirs, &on(BOTH)), "{why}");
        }
        assert!(
            !agent().works(&theirs, &on(&["user"])),
            "agents are switched off on the instance"
        );
    }

    fn reaching(access: Access) -> Grant {
        Grant {
            access,
            ..grant(false)
        }
    }

    #[test]
    fn a_grant_of_some_workspaces_works_while_the_person_is_in_one_of_them() {
        let some = reaching(Access::Workspaces(crate::auth::WorkspaceScope::Only(
            [Uuid::from_u128(5), Uuid::from_u128(6)].into(),
        )));

        assert!(person().works(&some, &on(BOTH)));
        let out = GrantStanding {
            person_in_reach: false,
            ..person()
        };
        assert!(!out.works(&some, &on(BOTH)), "in none of them");
    }

    #[test]
    fn every_workspace_and_full_access_work_whatever_the_memberships() {
        for access in [
            Access::Workspaces(crate::auth::WorkspaceScope::All),
            Access::Full,
        ] {
            assert!(
                person().works(&reaching(access.clone()), &on(BOTH)),
                "{access:?}"
            );
        }
    }

    #[test]
    fn full_access_stops_while_turned_off_and_works_again_after() {
        let full = reaching(Access::Full);
        let off = AccessSettings {
            identities: BOTH,
            full_access: false,
        };

        assert!(!person().works(&full, &off));
        assert!(person().works(&full, &on(BOTH)));
        assert!(
            person().works(&grant(false), &off),
            "workspace access does not need it"
        );
    }

    #[test]
    fn acting_as_the_person_stops_at_every_level_without_user_in_mcp_identities() {
        for access in [
            Access::workspace(Uuid::from_u128(5)),
            Access::Workspaces(crate::auth::WorkspaceScope::All),
            Access::Full,
        ] {
            assert!(
                !person().works(&reaching(access.clone()), &on(&["agent"])),
                "{access:?}"
            );
        }
    }

    #[test]
    fn an_agents_grant_works_only_in_its_agents_workspace() {
        let elsewhere = Grant {
            access: Access::workspace(Uuid::from_u128(9)),
            ..grant(true)
        };
        let several = Grant {
            access: Access::Workspaces(crate::auth::WorkspaceScope::Only(
                [Uuid::from_u128(5), Uuid::from_u128(9)].into(),
            )),
            ..grant(true)
        };
        let everywhere = Grant {
            access: Access::Full,
            ..grant(true)
        };

        assert!(agent().works(&grant(true), &on(BOTH)));
        for (wrong, why) in [
            (elsewhere, "another workspace"),
            (several, "several"),
            (everywhere, "full access"),
        ] {
            assert!(!agent().works(&wrong, &on(BOTH)), "{why}");
        }
    }

    #[test]
    fn a_grant_names_its_agents_status_when_that_alone_stops_it() {
        let theirs = grant(true);
        let with = |agent_standing: Standing| GrantStanding {
            agent: agent_standing,
            ..agent()
        };

        assert_eq!(agent().stopped_agent(&theirs, BOTH), None);
        assert_eq!(
            with(Standing {
                owner_active: false,
                ..WORKING_AGENT
            })
            .stopped_agent(&theirs, BOTH),
            Some(AgentStatus::Suspended)
        );
        assert_eq!(
            with(Standing {
                deleted: true,
                ..WORKING_AGENT
            })
            .stopped_agent(&theirs, BOTH),
            Some(AgentStatus::Deleted)
        );
        assert_eq!(
            agent().stopped_agent(&theirs, &["user"]),
            Some(AgentStatus::Disabled)
        );
        for (standing, why) in [
            (
                GrantStanding {
                    owner_id: Some(Uuid::from_u128(9)),
                    ..agent()
                },
                "handed to someone else",
            ),
            (
                GrantStanding {
                    person_disabled: true,
                    ..agent()
                },
                "its person disabled",
            ),
        ] {
            assert_eq!(standing.stopped_agent(&theirs, BOTH), None, "{why}");
        }
        assert_eq!(person().stopped_agent(&grant(false), BOTH), None);
    }
}
