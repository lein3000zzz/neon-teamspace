//! Hearing of access changes, and looking again at the connections they may concern.
//!
//! The page, workspace and auth services tell an [`AccessListener`] whose access may have
//! changed, once each change commits. It hands the change to the sync service's watcher
//! and returns at once. The watcher finds the open connections the change may concern: of
//! the person it names and of their agents and integrations, whose access theirs bounds,
//! or everyone's, in its workspace, and for a change to a page, on
//! that page, a page under it, or a page that is gone. For each, at most
//! [`RECHECKS_AT_ONCE`] at a time, it checks again that the session or token holds and
//! asks the rules what its person may do with the page now, and the connection's document
//! closes it, makes it read-only, or lets it edit again. Every
//! [`Limits::revalidate_interval`](super::Limits::revalidate_interval) it looks so at every
//! connection.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

use neon_domain::auth::Principal;

use super::broadcast::ClientId;
use super::{Inner, Recheck};
use crate::pages::{AccessChange, AccessChanges};
use crate::standing::owner_of;

/// How many connections the watcher looks at again at once.
pub(crate) const RECHECKS_AT_ONCE: usize = 8;

/// Tells the sync service of access changes. Give it to the page, workspace and auth
/// services.
pub struct AccessListener {
    changes: mpsc::UnboundedSender<AccessChange>,
    epoch: Arc<AtomicU64>,
}

/// What an [`AccessListener`] hears, for the sync service to watch.
pub struct AccessFeed {
    pub(crate) changes: mpsc::UnboundedReceiver<AccessChange>,
    /// How many changes were heard. A connection admitted before a change and joined after
    /// it looks again at its access, as the watcher may have missed it.
    pub(crate) epoch: Arc<AtomicU64>,
}

/// A listener for the services that change access, and the feed for the sync service.
pub fn access_feed() -> (Arc<AccessListener>, AccessFeed) {
    let (changes, received) = mpsc::unbounded_channel();
    let epoch = Arc::new(AtomicU64::new(0));
    (
        Arc::new(AccessListener {
            changes,
            epoch: Arc::clone(&epoch),
        }),
        AccessFeed {
            changes: received,
            epoch,
        },
    )
}

impl AccessChanges for AccessListener {
    fn access_changed(&self, change: AccessChange) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        // Once the sync service stops, nobody needs to hear.
        let _ = self.changes.send(change);
    }
}

impl AccessChange {
    /// Whether the change may concern what `principal` may do in `workspace_id`: a change
    /// for them, or for the owner of an agent or integration, whose access bounds its own.
    /// Which pages a change to a teamspace reaches is the rules' to say again, so every
    /// page of the workspace counts; a change to a page is narrowed further by
    /// `subtree`. A change to whom tokens act as, or to full access, concerns every agent
    /// and integration, every OAuth token, and every token inside workspaces.
    pub fn concerns(&self, workspace_id: Uuid, principal: &Principal) -> bool {
        let (workspace, user) = match *self {
            Self::Agents => return tokens_follow_settings(principal),
            Self::Pages {
                workspace_id,
                user_id,
                ..
            }
            | Self::Teamspace {
                workspace_id,
                user_id,
                ..
            }
            | Self::Workspace {
                workspace_id,
                user_id,
            } => (Some(workspace_id), user_id),
            Self::Account { user_id } => (None, Some(user_id)),
        };
        workspace.is_none_or(|workspace| workspace == workspace_id)
            && user
                .is_none_or(|user| user == principal.user.id || owner_of(principal) == Some(user))
    }

    /// Whether the change may concern what `principal` may do in any workspace it reaches:
    /// for a connection that works in more than one workspace, which looks again when a
    /// change to any of them concerns it.
    pub fn concerns_principal(&self, principal: &Principal) -> bool {
        match *self {
            Self::Agents => tokens_follow_settings(principal),
            Self::Pages { workspace_id, .. }
            | Self::Teamspace { workspace_id, .. }
            | Self::Workspace { workspace_id, .. } => {
                principal.reaches(workspace_id) && self.concerns(workspace_id, principal)
            }
            Self::Account { .. } => self.concerns(Uuid::nil(), principal),
        }
    }

    /// Whether the change may concern a connection that works in `covers`, the workspaces
    /// `principal` reaches that its identity is in, as last read: a change for everyone in a
    /// workspace concerns it in one of those alone, so that one with every workspace or full
    /// access does not look again at each change anywhere on the instance; any other, as
    /// [`concerns_principal`](Self::concerns_principal) says, as a change for its identity
    /// may be their joining a workspace it does not cover yet.
    pub fn concerns_covering(&self, principal: &Principal, covers: &HashSet<Uuid>) -> bool {
        match *self {
            Self::Pages {
                workspace_id,
                user_id: None,
                ..
            }
            | Self::Teamspace {
                workspace_id,
                user_id: None,
                ..
            }
            | Self::Workspace {
                workspace_id,
                user_id: None,
            } => covers.contains(&workspace_id) && principal.reaches(workspace_id),
            _ => self.concerns_principal(principal),
        }
    }

    /// The page whose subtree the change is to, if it is to one.
    pub(crate) fn subtree(&self) -> Option<Uuid> {
        match *self {
            Self::Pages { page_id, .. } => Some(page_id),
            Self::Teamspace { .. }
            | Self::Workspace { .. }
            | Self::Account { .. }
            | Self::Agents => None,
        }
    }
}

/// Whether whom tokens act as, and full access, decide whether `principal` works: an agent
/// or integration, an OAuth token, or a token inside workspaces.
pub(crate) fn tokens_follow_settings(principal: &Principal) -> bool {
    owner_of(principal).is_some() || principal.via_grant().is_some() || !principal.account_wide()
}

/// Looks again at the connections each change concerns, and at every connection every
/// `every`, until the service stops or is gone. Changes that came together are looked at
/// together, each connection once. It holds the service only while it looks.
pub(crate) async fn watch(
    inner: Weak<Inner>,
    stop: CancellationToken,
    every: Duration,
    mut changes: mpsc::UnboundedReceiver<AccessChange>,
) {
    let mut revalidate = interval_at(Instant::now() + every, every);
    revalidate.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let batch = tokio::select! {
            () = stop.cancelled() => return,
            change = changes.recv() => match change {
                Some(change) => {
                    let mut batch = vec![change];
                    while let Ok(change) = changes.try_recv() {
                        batch.push(change);
                    }
                    Some(batch)
                }
                None => return,
            },
            _ = revalidate.tick() => None,
        };
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let connections = match &batch {
            Some(batch) => inner.concerned(batch).await,
            None => inner.connections(|_, _| true),
        };
        debug!(
            changes = batch.as_ref().map_or(0, Vec::len),
            connections = connections.len(),
            "looking again at connections' access"
        );
        recheck_all(&inner, connections).await;
    }
}

/// Looks again at each connection, a few at a time.
async fn recheck_all(inner: &Inner, connections: Vec<Recheck>) {
    futures_util::stream::iter(connections)
        .for_each_concurrent(RECHECKS_AT_ONCE, |connection| async move {
            if let Err(error) = inner.recheck(connection).await {
                warn!(%error, "cannot look again at a connection's access; it keeps it for now");
            }
        })
        .await;
}

impl Inner {
    /// The open connections any of `changes` may concern, each once.
    async fn concerned(&self, changes: &[AccessChange]) -> Vec<Recheck> {
        let mut found: HashMap<ClientId, Recheck> = HashMap::new();
        for change in changes {
            let candidates =
                self.connections(|workspace, principal| change.concerns(workspace, principal));
            let candidates = match change.subtree() {
                Some(root) if !candidates.is_empty() => self.within(root, candidates).await,
                _ => candidates,
            };
            for connection in candidates {
                found.entry(connection.client).or_insert(connection);
            }
        }
        found.into_values().collect()
    }

    /// The connections on `root`, a page under it, or a page that is gone. When the pages
    /// cannot be read, all of them, to be safe.
    async fn within(&self, root: Uuid, connections: Vec<Recheck>) -> Vec<Recheck> {
        let pages: Vec<Uuid> = connections
            .iter()
            .map(|connection| connection.page_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        match neon_store::pages::within(&self.pool, root, &pages).await {
            Ok(under) => {
                let under: HashSet<Uuid> = under.into_iter().collect();
                connections
                    .into_iter()
                    .filter(|connection| under.contains(&connection.page_id))
                    .collect()
            }
            Err(error) => {
                warn!(%error, "cannot tell which open pages a change reaches; looking at all");
                connections
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use neon_domain::auth::{Credential, Reach, Role, Scope, User, UserKind, WorkspaceScope};
    use time::OffsetDateTime;

    use super::*;

    const WORKSPACE: Uuid = Uuid::from_u128(1);
    const OWNER: Uuid = Uuid::from_u128(2);

    fn principal(kind: UserKind, workspace_id: Option<Uuid>, token: bool) -> Principal {
        reaching(kind, Reach::bound(workspace_id), None, token)
    }

    fn reaching(kind: UserKind, reach: Reach, grant_id: Option<Uuid>, token: bool) -> Principal {
        let now = OffsetDateTime::UNIX_EPOCH;
        let human = kind.is_human();
        Principal {
            user: User {
                id: Uuid::from_u128(3),
                kind,
                email: None,
                display_name: "Someone".into(),
                role: Role::User,
                hue_override: None,
                email_verified_at: None,
                disabled_at: None,
                created_at: now,
                updated_at: now,
                workspace_id: (!human).then_some(WORKSPACE),
                owner_id: (!human).then_some(OWNER),
            },
            credential: if token {
                Credential::Token {
                    id: Uuid::from_u128(4),
                    name: "a token".into(),
                    scopes: vec![Scope::Read, Scope::Write],
                    reach,
                    grant_id,
                }
            } else {
                Credential::Session {
                    id: Uuid::from_u128(4),
                }
            },
        }
    }

    #[test]
    fn whom_tokens_act_as_concerns_agents_and_tokens_bound_to_a_workspace() {
        let change = AccessChange::Agents;

        assert!(change.concerns(
            WORKSPACE,
            &principal(UserKind::Agent, Some(WORKSPACE), true)
        ));
        assert!(change.concerns(
            WORKSPACE,
            &principal(UserKind::Integration, Some(WORKSPACE), true)
        ));
        // A person's token bound to the workspace, as an OAuth token acting as them is.
        assert!(change.concerns(
            WORKSPACE,
            &principal(UserKind::Human, Some(WORKSPACE), true)
        ));
        assert!(!change.concerns(WORKSPACE, &principal(UserKind::Human, None, true)));
        assert!(!change.concerns(WORKSPACE, &principal(UserKind::Human, None, false)));
        // OAuth tokens at every level, full access among them, as oauth.full_access is one
        // of the settings this tells of.
        let grant = Some(Uuid::from_u128(5));
        for reach in [Reach::Workspaces(WorkspaceScope::All), Reach::Account] {
            assert!(change.concerns(WORKSPACE, &reaching(UserKind::Human, reach, grant, true)));
        }
    }

    #[test]
    fn a_change_concerns_a_connection_of_several_workspaces_in_any_of_them() {
        let other = Uuid::from_u128(6);
        let several = reaching(
            UserKind::Human,
            Reach::Workspaces(WorkspaceScope::Only([WORKSPACE, other].into())),
            Some(Uuid::from_u128(5)),
            true,
        );
        let removed = |workspace_id| AccessChange::Workspace {
            workspace_id,
            user_id: Some(several.user.id),
        };

        assert!(removed(WORKSPACE).concerns_principal(&several));
        assert!(removed(other).concerns_principal(&several));
        assert!(!removed(Uuid::from_u128(7)).concerns_principal(&several));
        assert!(
            !AccessChange::Workspace {
                workspace_id: WORKSPACE,
                user_id: Some(Uuid::from_u128(8)),
            }
            .concerns_principal(&several),
            "someone else's"
        );
        assert!(
            AccessChange::Account {
                user_id: several.user.id
            }
            .concerns_principal(&several)
        );
        assert!(AccessChange::Agents.concerns_principal(&several));
    }

    #[test]
    fn a_change_for_everyone_concerns_a_wide_connection_only_where_it_covers() {
        let (covered, elsewhere) = (WORKSPACE, Uuid::from_u128(6));
        let covers = HashSet::from([covered]);
        let grant = Some(Uuid::from_u128(5));
        for reach in [Reach::Workspaces(WorkspaceScope::All), Reach::Account] {
            let wide = reaching(UserKind::Human, reach, grant, true);
            let trashed = |workspace_id| AccessChange::Pages {
                workspace_id,
                page_id: Uuid::from_u128(9),
                user_id: None,
            };
            let deleted = |workspace_id| AccessChange::Workspace {
                workspace_id,
                user_id: None,
            };
            let opened = |workspace_id| AccessChange::Teamspace {
                workspace_id,
                teamspace_id: Uuid::from_u128(10),
                user_id: None,
            };
            for change in [trashed(covered), deleted(covered), opened(covered)] {
                assert!(change.concerns_covering(&wide, &covers), "{change:?}");
            }
            // Anywhere else on the instance, it reaches but does not cover.
            for change in [trashed(elsewhere), deleted(elsewhere), opened(elsewhere)] {
                assert!(change.concerns_principal(&wide), "{change:?}");
                assert!(!change.concerns_covering(&wide, &covers), "{change:?}");
            }
            // Joining a workspace it does not cover yet, and what is the identity's or the
            // settings', concern it wherever.
            for change in [
                AccessChange::Workspace {
                    workspace_id: elsewhere,
                    user_id: Some(wide.user.id),
                },
                AccessChange::Pages {
                    workspace_id: elsewhere,
                    page_id: Uuid::from_u128(9),
                    user_id: Some(wide.user.id),
                },
                AccessChange::Account {
                    user_id: wide.user.id,
                },
                AccessChange::Agents,
            ] {
                assert!(change.concerns_covering(&wide, &covers), "{change:?}");
            }
            assert!(
                !AccessChange::Workspace {
                    workspace_id: elsewhere,
                    user_id: Some(Uuid::from_u128(8)),
                }
                .concerns_covering(&wide, &covers),
                "someone else's"
            );
        }
    }
}
