//! Subscriptions to resources: each a task that follows, through the [`Broadcaster`], what
//! changes the resource, and tells its session `notifications/resources/updated`, at most
//! once every `mcp.notification_interval`. Nothing is polled.
//!
//! | Resource | Follows |
//! |---|---|
//! | a page | its document's changes, in the page's room; for a row, its changes in its database's room too |
//! | a database | its schema and views changing |
//! | a view's rows | its database's rows, schema and that view changing |
//! | the caller's tasks | the rows of the databases that name them, in the room of each workspace the resource covers |
//! | the caller's inbox | their inbox's room, which hears each change to it |
//!
//! The first change is told at once; those that come within the interval after are told
//! together once it ends. A workspace's room tells of every database in it, those the
//! caller cannot see too, and an inbox's room of every change to it, in every workspace, so
//! a change there has the tasks or the inbox read again, as the connection sees them, at
//! most once an interval, and is told only when what the connection sees of them changed.
//! What the connection sees is its principal's now: the session hands each subscription the
//! principal of each request and of each look its watcher takes, so a connection narrowed
//! hears no more of the workspaces it lost, and one given more hears of them too; the
//! tasks or the inbox are read again then, and told of if what they show changed. A
//! subscription ends when its session does, when it is dropped, and when the caller can no
//! longer see its resource, which the session's watcher checks; the watcher also follows
//! again the tasks of a connection whose workspaces changed, in their rooms.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::select_all;
use neon_app::settings::mcp as keys;
use neon_app::sync::{Broadcaster, ClientId, Next, Outbox, OutboxReceiver, Room, changes_document};
use neon_domain::auth::Principal;
use neon_domain::pages::PageKind;
use rmcp::model::ResourceUpdatedNotificationParam;
use rmcp::{Peer, RoleServer};
use serde_json::Value as Json;
use tokio::sync::watch as held;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until};
use tracing::{debug, warn};
use uuid::Uuid;

use super::Services;
use super::resources::{self, Resource};

/// How many messages, and bytes of them, may wait for a subscription to read them. One that
/// falls behind joins its room again, and tells of a change.
const QUEUE: usize = 256;
const QUEUE_BYTES: usize = 32 * 1024 * 1024;

/// A resource subscribed to. Dropped, its task stops and leaves its rooms.
pub(crate) struct Watch {
    pub(crate) resource: Resource,
    /// The workspaces whose rooms it follows the caller's tasks in.
    pub(crate) workspaces: Vec<Uuid>,
    /// The session's peer, which it tells of changes.
    pub(crate) peer: Peer<RoleServer>,
    /// The principal its task reads the resource as, the connection's now.
    principal: held::Sender<Principal>,
    task: AbortHandle,
}

impl Watch {
    /// Reads the resource as `principal` from now on, if it is not the principal it reads
    /// as already: the connection's, as a request or a look at the session found it. The
    /// caller's tasks or inbox are read again, and told of if what they show changed.
    pub(crate) fn read_as(&self, principal: &Principal) {
        self.principal.send_if_modified(|held| {
            if held == principal {
                return false;
            }
            held.clone_from(principal);
            true
        });
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts following a resource the caller sees, for its session's `peer`: its rooms are
/// joined, and for the caller's tasks or inbox those read, before this returns, so no change
/// made after is missed.
pub(crate) async fn spawn(
    services: Services,
    principal: Principal,
    resource: Resource,
    peer: Peer<RoleServer>,
) -> Watch {
    let (mut joined, workspaces) = rooms(&services, &principal, resource).await;
    // The tasks or inbox as the caller saw them once the room was joined, which later ones
    // are told against.
    let shown = read_shown(&services, &principal, resource)
        .await
        .unwrap_or_default();
    follow_rows(&mut joined, &shown);
    let (sender, receiver) = held::channel(principal);
    let task = tokio::spawn(follow(
        services,
        receiver,
        resource,
        peer.clone(),
        joined,
        shown,
    ));
    Watch {
        resource,
        workspaces,
        peer,
        principal: sender,
        task: task.abort_handle(),
    }
}

/// The workspaces whose rooms a subscription to the caller's tasks follows: the one it
/// names, or those the connection covers. None for another resource.
pub(crate) async fn task_workspaces(
    s: &Services,
    principal: &Principal,
    resource: Resource,
) -> Vec<Uuid> {
    match resource {
        Resource::Tasks => resources::covered(s, principal)
            .await
            .unwrap_or_else(|error| {
                warn!(%error, "cannot read the workspaces a subscription follows tasks in");
                Vec::new()
            }),
        Resource::WorkspaceTasks(id) => vec![id],
        _ => Vec::new(),
    }
}

/// Which messages of a room change the resource.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Interest {
    /// A page's document changing.
    Document,
    /// A row changing, its values, title or place, trashed or restored.
    Row(Uuid),
    /// A database's schema or views changing.
    Schema,
    /// A view's rows: any row, the schema, or that view changing.
    View(Uuid),
    /// The rows that may name `user`, or named them when last looked at, and the schemas of
    /// the databases they may be in: changes that may change the caller's tasks.
    Tasks { user: String, rows: HashSet<Uuid> },
    /// The caller's inbox changing: any message of its room.
    Inbox,
}

impl Interest {
    fn wants(&self, message: &[u8]) -> bool {
        match self {
            Self::Document => return changes_document(message),
            Self::Inbox => return true,
            _ => {}
        }
        let Ok(event) = serde_json::from_slice::<Json>(message) else {
            return false;
        };
        let kind = event["type"].as_str().unwrap_or_default();
        let row = event["row_id"]
            .as_str()
            .or_else(|| event["row"]["id"].as_str())
            .and_then(|id| Uuid::try_parse(id).ok());
        match self {
            Self::Document | Self::Inbox => false,
            Self::Row(id) => kind.starts_with("row_") && row == Some(*id),
            Self::Schema => matches!(kind, "schema_changed" | "view_changed"),
            Self::View(view) => match kind {
                "view_changed" => event["view_id"].as_str() == Some(view.to_string().as_str()),
                other => other.starts_with("row_") || other == "schema_changed",
            },
            Self::Tasks { user, rows } => {
                let names = |values: &Json| {
                    values.as_object().is_some_and(|values| {
                        values.values().any(|value| {
                            value
                                .as_array()
                                .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(user)))
                        })
                    })
                };
                kind == "schema_changed"
                    || row.is_some_and(|row| rows.contains(&row))
                    || names(&event["values"])
                    || names(&event["row"]["values"])
            }
        }
    }
}

/// A room joined, left when dropped.
struct Joined {
    broadcaster: Arc<dyn Broadcaster>,
    room: Room,
    client: ClientId,
    receiver: OutboxReceiver,
    interest: Interest,
}

impl Joined {
    fn new(broadcaster: &Arc<dyn Broadcaster>, room: Room, interest: Interest) -> Self {
        let client = ClientId::next();
        let (outbox, receiver) = Outbox::new(QUEUE, QUEUE_BYTES);
        broadcaster.join(room, client, outbox);
        Self {
            broadcaster: Arc::clone(broadcaster),
            room,
            client,
            receiver,
            interest,
        }
    }

    /// The room joined again with an empty queue, after falling behind.
    fn rejoin(&mut self) {
        self.broadcaster.leave(self.room, self.client);
        self.client = ClientId::next();
        let (outbox, receiver) = Outbox::new(QUEUE, QUEUE_BYTES);
        self.broadcaster.join(self.room, self.client, outbox);
        self.receiver = receiver;
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        self.broadcaster.leave(self.room, self.client);
    }
}

/// The rooms that tell of the resource's changes, with what to look for in each, and the
/// workspaces whose rooms it follows the caller's tasks in.
async fn rooms(
    s: &Services,
    principal: &Principal,
    resource: Resource,
) -> (Vec<Joined>, Vec<Uuid>) {
    let workspaces = task_workspaces(s, principal, resource).await;
    let joined = joined(s, principal, resource, &workspaces).await;
    (joined, workspaces)
}

async fn joined(
    s: &Services,
    principal: &Principal,
    resource: Resource,
    workspaces: &[Uuid],
) -> Vec<Joined> {
    let b = &s.broadcaster;
    let database = |id| Room::Database {
        id,
        members_hidden: true,
    };
    match resource {
        Resource::Page(id) => {
            let mut joined = vec![Joined::new(b, Room::Page(id), Interest::Document)];
            if let Ok(view) = s.pages.page(principal, id).await
                && view.page.kind == PageKind::Row
                && let Some(database_id) = view.page.parent_id
            {
                joined.push(Joined::new(b, database(database_id), Interest::Row(id)));
            }
            joined
        }
        Resource::Database(id) => vec![Joined::new(b, database(id), Interest::Schema)],
        Resource::View { database: id, view } => {
            vec![Joined::new(b, database(id), Interest::View(view))]
        }
        Resource::Tasks | Resource::WorkspaceTasks(_) => workspaces
            .iter()
            .map(|workspace| {
                let interest = Interest::Tasks {
                    user: principal.user.id.to_string(),
                    rows: HashSet::new(),
                };
                Joined::new(b, Room::Workspace(*workspace), interest)
            })
            .collect(),
        Resource::Inbox | Resource::WorkspaceInbox(_) => vec![Joined::new(
            b,
            Room::Inbox(principal.user.id),
            Interest::Inbox,
        )],
    }
}

/// The caller's tasks or inbox as the resource reads them: the rows of the tasks, and a
/// digest of what it shows.
#[derive(Debug, Clone, Default)]
struct Shown {
    rows: HashSet<Uuid>,
    digest: u64,
}

impl Shown {
    fn of(value: &impl serde::Serialize, rows: HashSet<Uuid>) -> Self {
        let mut hasher = DefaultHasher::new();
        serde_json::to_string(value)
            .unwrap_or_default()
            .hash(&mut hasher);
        Self {
            rows,
            digest: hasher.finish(),
        }
    }
}

/// Whether what a resource shows is read again on each change, and told only when it
/// changed: the caller's tasks and inbox.
fn digested(resource: Resource) -> bool {
    matches!(
        resource,
        Resource::Tasks
            | Resource::WorkspaceTasks(_)
            | Resource::Inbox
            | Resource::WorkspaceInbox(_)
    )
}

/// The caller's tasks or inbox now, as the connection sees them; `None` for another
/// resource, and when they cannot be read, which is logged.
async fn read_shown(s: &Services, principal: &Principal, resource: Resource) -> Option<Shown> {
    let read = match resource {
        Resource::Tasks | Resource::WorkspaceTasks(_) => {
            resources::tasks(s, principal, resource).await.map(|list| {
                let rows = list.tasks.iter().map(|task| task.row.id).collect();
                Shown::of(&list, rows)
            })
        }
        Resource::Inbox | Resource::WorkspaceInbox(_) => resources::inbox(s, principal, resource)
            .await
            .map(|list| Shown::of(&list, HashSet::new())),
        _ => return None,
    };
    match read {
        Ok(shown) => Some(shown),
        Err(error) => {
            warn!(%error, "cannot read what a subscription follows");
            None
        }
    }
}

/// Follows the rows the caller's tasks are now, as `shown`.
fn follow_rows(joined: &mut [Joined], shown: &Shown) {
    for room in joined {
        if let Interest::Tasks { rows, .. } = &mut room.interest {
            rows.clone_from(&shown.rows);
        }
    }
}

/// What happened while a subscription waited.
enum Event {
    /// A message from the room at this index, or its closing.
    Heard(usize, Next),
    /// The connection's principal changed, and with it, maybe, what it sees.
    Principal,
    /// The subscription was dropped.
    Dropped,
    /// The time to tell of the changes heard.
    Due,
}

async fn follow(
    s: Services,
    mut principal: held::Receiver<Principal>,
    resource: Resource,
    peer: Peer<RoleServer>,
    mut joined: Vec<Joined>,
    mut shown: Shown,
) {
    let uri = resource.uri();
    if joined.is_empty() {
        return;
    }
    // When the caller was last told, or their tasks last read: the next is an interval on.
    let mut last: Option<Instant> = None;
    let mut due: Option<Instant> = None;
    loop {
        let event = {
            let heard =
                select_all(joined.iter_mut().enumerate().map(|(index, room)| {
                    Box::pin(async move { (index, room.receiver.next().await) })
                }));
            tokio::select! {
                ((index, next), _, _) = heard => Event::Heard(index, next),
                changed = principal.changed() => match changed {
                    Ok(()) => Event::Principal,
                    Err(_) => Event::Dropped,
                },
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => Event::Due,
            }
        };
        match event {
            Event::Heard(index, Next::Send(message)) => {
                if joined[index].interest.wants(&message) {
                    schedule(&mut due, last, &s);
                }
            }
            Event::Heard(index, Next::Close(reason)) => {
                debug!(
                    reason = reason.name(),
                    "a subscription fell behind; it joins again"
                );
                joined[index].rejoin();
                schedule(&mut due, last, &s);
            }
            // The tasks or the inbox the connection sees now may not be those it saw: they
            // are read again, and told of only if they changed. What else it subscribes to,
            // the session's watcher checks it still sees.
            Event::Principal => {
                if digested(resource) {
                    schedule(&mut due, last, &s);
                }
            }
            Event::Dropped => return,
            Event::Due => {
                due = None;
                last = Some(Instant::now());
                if digested(resource) {
                    // What changed may be in a database the caller cannot see, or in a
                    // workspace the connection does not reach: they hear only of a change to
                    // what they see, as it sees now.
                    let reader = principal.borrow().clone();
                    let Some(now) = read_shown(&s, &reader, resource).await else {
                        continue;
                    };
                    follow_rows(&mut joined, &now);
                    let changed = now.digest != shown.digest;
                    shown = now;
                    if !changed {
                        continue;
                    }
                }
                let told = peer
                    .notify_resource_updated(ResourceUpdatedNotificationParam::new(uri.clone()))
                    .await;
                if told.is_err() {
                    // The session is gone.
                    return;
                }
            }
        }
    }
}

/// Sets when to tell of a change, as [`due_at`] says, at the interval the settings say now.
fn schedule(due: &mut Option<Instant>, last: Option<Instant>, s: &Services) {
    let interval: Duration = *s.settings.current().get(keys::NOTIFICATION_INTERVAL);
    *due = due_at(*due, last, interval, Instant::now());
}

/// When to tell of a change heard at `now`: when one is due already, with it; else at once,
/// unless the last was told within `interval`, then once that ends.
fn due_at(
    due: Option<Instant>,
    last: Option<Instant>,
    interval: Duration,
    now: Instant,
) -> Option<Instant> {
    due.or_else(|| Some(last.map_or(now, |last| (last + interval).max(now))))
}

#[cfg(test)]
mod tests {
    use axum::body::Bytes;
    use serde_json::json;

    use super::*;

    fn message(value: Json) -> Bytes {
        Bytes::from(value.to_string())
    }

    #[test]
    fn each_resource_wants_the_changes_that_change_it() {
        let (row, other, view) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let updated = |id: Uuid| {
            message(json!({"type": "row_updated", "row_id": id.to_string(), "values": {}}))
        };
        let created = |values: Json| {
            message(
                json!({"type": "row_created", "row": {"id": other.to_string(), "values": values}}),
            )
        };
        let schema = message(json!({"type": "schema_changed"}));
        let view_changed =
            |id: Uuid| message(json!({"type": "view_changed", "view_id": id.to_string()}));

        assert!(Interest::Row(row).wants(&updated(row)));
        assert!(!Interest::Row(row).wants(&updated(other)));
        assert!(!Interest::Row(row).wants(&schema));
        assert!(Interest::Schema.wants(&schema));
        assert!(Interest::Schema.wants(&view_changed(other)));
        assert!(!Interest::Schema.wants(&updated(row)));
        assert!(Interest::View(view).wants(&updated(other)));
        assert!(Interest::View(view).wants(&view_changed(view)));
        assert!(!Interest::View(view).wants(&view_changed(other)));

        let user = Uuid::from_u128(9).to_string();
        let tasks = Interest::Tasks {
            user: user.clone(),
            rows: HashSet::from([row]),
        };
        assert!(tasks.wants(&updated(row)));
        assert!(!tasks.wants(&updated(other)));
        assert!(tasks.wants(&created(json!({"p": [user.clone()]}))));
        assert!(!tasks.wants(&created(json!({"p": ["someone else"]}))));
        assert!(tasks.wants(&message(json!({
            "type": "row_updated",
            "row_id": other.to_string(),
            "values": {"p": [user]}
        }))));
        assert!(!tasks.wants(b"not json"));
        assert!(!Interest::Document.wants(b"{\"type\": \"row_updated\"}"));
    }

    #[test]
    fn a_change_is_told_at_once_then_at_most_once_an_interval() {
        let interval = Duration::from_secs(2);
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);

        // Never told: at once.
        assert_eq!(due_at(None, None, interval, at(0.0)), Some(at(0.0)));
        // Told a second ago: once the interval since is over.
        assert_eq!(
            due_at(None, Some(at(1.0)), interval, at(2.0)),
            Some(at(3.0))
        );
        // Told long ago: at once.
        assert_eq!(
            due_at(None, Some(at(0.0)), interval, at(5.0)),
            Some(at(5.0))
        );
        // One due already: the change goes with it.
        assert_eq!(
            due_at(Some(at(3.0)), Some(at(1.0)), interval, at(2.5)),
            Some(at(3.0))
        );
    }
}
