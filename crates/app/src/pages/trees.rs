//! Lists of pages: the tree of a teamspace, of the caller's private pages and of the pages
//! shared with them, and a workspace's trash.
//!
//! A tree comes in the order a sidebar shows it, each page then the pages under it, up to
//! [`MAX_LIST`] at a time. A list that has more says where the next part starts, an opaque
//! cursor to pass back.

use std::collections::HashMap;

use neon_domain::auth::Principal;
use neon_domain::pages::{PageAccess, PageKind, Space};
use neon_domain::workspaces::{Action, PageSpace};
use neon_store::pages::{self as repo, TreeNode};
use neon_store::teamspaces;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use super::operations::{in_workspace, teamspace_space};
use super::{
    Facts, NO_TEAMSPACE, NO_WORKSPACE, PageError, PageService, PageView, Seat, access_of,
    check_space, hide_parents,
};
use crate::standing::Standing;

/// The most pages a list answers with at once, and how many unless told fewer.
pub const MAX_LIST: i64 = 1000;

/// How many batches of the trash a list reads, at most, looking for pages the caller may
/// see, before it answers with what it found and where to go on.
const TRASH_ROUNDS: usize = 10;

/// The longest cursor taken.
const MAX_CURSOR: usize = 8192;

/// A page in a tree, as a sidebar shows it. Rows are not in trees: their database is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreePage {
    pub id: Uuid,
    pub kind: PageKind,
    pub parent_id: Option<Uuid>,
    pub space: Space,
    pub title: String,
    pub icon: Option<String>,
    /// How many pages are under it, out of the trash, rows left out.
    pub child_count: i64,
    /// When its title, icon, cover or style last changed, or it moved, and for a row its
    /// values, for a database its properties and views; not with a trash, a restore, a move
    /// of a page above it, or fresh positions given to its siblings.
    pub updated_at: OffsetDateTime,
    /// The number of its document's latest change, which grows with every change to it.
    pub content_seq: i64,
    pub access: PageAccess,
    /// The caller is a guest, who knows no other member: whose private page it is stays
    /// unshown.
    pub members_hidden: bool,
}

/// A part of a tree, and where the next part starts when there is more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    pub pages: Vec<TreePage>,
    pub next: Option<String>,
}

/// A part of a workspace's trash, latest first, and where the next part starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrashList {
    pub pages: Vec<PageView>,
    pub next: Option<String>,
}

/// The most pages a list of the recently changed holds.
pub const MAX_RECENT: usize = 50;

/// How many of a workspace's latest pages are read to find those the caller may see.
const RECENT_CANDIDATES: i64 = 500;

impl PageService {
    /// The pages and databases of a workspace that the caller may see, out of the trash,
    /// the most recently changed first, rows left out: at most `limit`, up to
    /// [`MAX_RECENT`].
    pub async fn recent_pages(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        limit: usize,
    ) -> Result<Vec<PageView>, PageError> {
        self.observe("recent_pages", async {
            let mut conn = self.pool().acquire().await?;
            in_workspace(&mut conn, principal, workspace_id).await?;
            recent_in(&mut conn, principal, &[workspace_id], limit).await
        })
        .await
    }

    /// The pages and databases the caller sees in the workspaces of `workspace_ids`, as
    /// [`recent_pages`](Self::recent_pages) gives them in one: for a connection that works
    /// in several. Those of a workspace its token does not reach, or that they are not in,
    /// are not theirs to see.
    pub async fn recent_pages_across(
        &self,
        principal: &Principal,
        workspace_ids: &[Uuid],
        limit: usize,
    ) -> Result<Vec<PageView>, PageError> {
        self.observe("recent_pages_across", async {
            let mut conn = self.pool().acquire().await?;
            recent_in(&mut conn, principal, workspace_ids, limit).await
        })
        .await
    }

    /// A teamspace's pages out of the trash, for everyone who may see the teamspace in
    /// full: a private one's for its members only.
    pub async fn teamspace_tree(
        &self,
        principal: &Principal,
        teamspace_id: Uuid,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Tree, PageError> {
        self.observe("teamspace_tree", async {
            let limit = list_limit(limit)?;
            let cursor = cursor.map(tree_cursor).transpose()?;
            let user = principal.user.id;
            let mut conn = self.pool().acquire().await?;
            let teamspace = teamspaces::find(&mut *conn, teamspace_id)
                .await?
                .ok_or(PageError::NotFound(NO_TEAMSPACE))?;
            let workspace_id = teamspace.workspace_id;
            let standing = Standing::read(&mut conn, principal, workspace_id).await?;
            let space = teamspace_space(&mut conn, workspace_id, teamspace_id, user).await?;
            let theirs = match standing.owner_id() {
                Some(owner) => {
                    teamspace_space(&mut conn, workspace_id, teamspace_id, owner).await?
                }
                None => space,
            };
            check_space(&standing, space, theirs, Action::ListPages, NO_TEAMSPACE)?;
            let nodes = repo::space_tree(
                &mut *conn,
                workspace_id,
                Space::Teamspace(teamspace_id),
                user,
                cursor,
                limit + 1,
            )
            .await?;
            let owners = OwnerSeats::read(&mut conn, &standing, &nodes, |_| Some(theirs)).await?;
            Ok(tree(nodes, limit, |_| Some(space), &standing, &owners))
        })
        .await
    }

    /// The caller's private pages in a workspace, out of the trash.
    pub async fn private_tree(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Tree, PageError> {
        self.observe("private_tree", async {
            let limit = list_limit(limit)?;
            let cursor = cursor.map(tree_cursor).transpose()?;
            let user = principal.user.id;
            let mut conn = self.pool().acquire().await?;
            let standing = in_workspace(&mut conn, principal, workspace_id).await?;
            let space = PageSpace::Private { own: true };
            // An agent's owner may not see its private pages, so it lists none.
            let theirs = PageSpace::Private {
                own: standing.owner_id().is_none(),
            };
            check_space(&standing, space, theirs, Action::ListPages, NO_WORKSPACE)?;
            let nodes = repo::space_tree(
                &mut *conn,
                workspace_id,
                Space::Private { owner: user },
                user,
                cursor,
                limit + 1,
            )
            .await?;
            let owners = OwnerSeats::read(&mut conn, &standing, &nodes, |_| Some(theirs)).await?;
            Ok(tree(nodes, limit, |_| Some(space), &standing, &owners))
        })
        .await
    }

    /// The pages of a workspace shared with the caller, out of the trash, each with the
    /// pages under it: how guests find theirs, and members the pages they reach through
    /// shares alone. Pages in a teamspace the caller is in are left out, as its tree holds
    /// them.
    pub async fn shared_tree(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Tree, PageError> {
        self.observe("shared_tree", async {
            let limit = list_limit(limit)?;
            let cursor = cursor.map(tree_cursor).transpose()?;
            let user = principal.user.id;
            let mut conn = self.pool().acquire().await?;
            let standing = in_workspace(&mut conn, principal, workspace_id).await?;
            let nodes =
                repo::shared_tree(&mut *conn, workspace_id, user, cursor, limit + 1).await?;
            let mine = spaces_of(&mut conn, workspace_id, &nodes, user).await?;
            let theirs = match standing.owner_id() {
                Some(owner) => spaces_of(&mut conn, workspace_id, &nodes, owner).await?,
                None => mine.clone(),
            };
            let owners =
                OwnerSeats::read(&mut conn, &standing, &nodes, |space| theirs.get(space)).await?;
            Ok(tree(
                nodes,
                limit,
                |space| mine.get(space),
                &standing,
                &owners,
            ))
        })
        .await
    }

    /// The pages of a workspace in the trash that the caller could edit, latest first. A
    /// page trashed with the pages under it is listed alone, standing for them.
    pub async fn trash(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<TrashList, PageError> {
        self.observe("list_trash", async {
            let limit = list_limit(limit)?;
            let mut after = cursor.map(trash_cursor).transpose()?;
            let mut conn = self.pool().acquire().await?;
            in_workspace(&mut conn, principal, workspace_id).await?;
            let mut list = TrashList::default();
            'rounds: {
                for _ in 0..TRASH_ROUNDS {
                    let batch = repo::trashed(&mut *conn, workspace_id, after, limit).await?;
                    let exhausted = i64::try_from(batch.len()).unwrap_or(i64::MAX) < limit;
                    let ids: Vec<Uuid> = batch.iter().map(|page| page.id).collect();
                    let mut seen = Facts::read(&mut conn, principal, &ids)
                        .await?
                        .seen(principal)?;
                    for page in batch {
                        after = page.trashed_at.map(|at| (at, page.id));
                        if let Some(view) = seen.remove(&page.id).flatten() {
                            list.pages.push(view);
                            if i64::try_from(list.pages.len()).unwrap_or(i64::MAX) == limit {
                                list.next = after.map(|(at, id)| trash_position(at, id));
                                break 'rounds;
                            }
                        }
                    }
                    if exhausted {
                        break 'rounds;
                    }
                }
                list.next = after.map(|(at, id)| trash_position(at, id));
            }
            hide_parents(&mut conn, principal, &mut list.pages).await?;
            Ok(list)
        })
        .await
    }
}

/// The space each page of a tree is in, as `user` stands to it, by the space's id.
#[derive(Clone)]
struct Spaces {
    user: Uuid,
    teamspaces: HashMap<Uuid, PageSpace>,
}

impl Spaces {
    fn get(&self, space: Space) -> Option<PageSpace> {
        match space {
            Space::Teamspace(id) => self.teamspaces.get(&id).copied(),
            Space::Private { owner } => Some(PageSpace::Private {
                own: owner == self.user,
            }),
        }
    }
}

async fn spaces_of(
    conn: &mut PgConnection,
    workspace_id: Uuid,
    nodes: &[TreeNode],
    user: Uuid,
) -> Result<Spaces, PageError> {
    let mut teamspaces = HashMap::new();
    for node in nodes {
        if let Space::Teamspace(id) = node.space
            && !teamspaces.contains_key(&id)
        {
            teamspaces.insert(
                id,
                teamspace_space(&mut *conn, workspace_id, id, user).await?,
            );
        }
    }
    Ok(Spaces { user, teamspaces })
}

/// Where an agent's owner stands to each page of a tree, by page id; empty for a person,
/// who stands where the tree says.
struct OwnerSeats(Option<HashMap<Uuid, Seat>>);

impl OwnerSeats {
    async fn read(
        conn: &mut PgConnection,
        standing: &Standing,
        nodes: &[TreeNode],
        space_of: impl Fn(Space) -> Option<PageSpace>,
    ) -> Result<Self, PageError> {
        let Some(owner) = standing.owner_id() else {
            return Ok(Self(None));
        };
        let ids: Vec<Uuid> = nodes.iter().map(|node| node.id).collect();
        let shares: HashMap<Uuid, Option<PageAccess>> = repo::facts(&mut *conn, &ids, owner)
            .await?
            .into_iter()
            .map(|facts| (facts.page.id, facts.shared))
            .collect();
        Ok(Self(Some(
            nodes
                .iter()
                .filter_map(|node| {
                    let space = space_of(node.space)?;
                    Some((node.id, (space, shares.get(&node.id).copied().flatten())))
                })
                .collect(),
        )))
    }

    /// Where the owner stands to a node the principal stands to as `mine`.
    fn of(&self, node: &TreeNode, mine: Seat) -> Seat {
        match &self.0 {
            None => mine,
            Some(seats) => seats
                .get(&node.id)
                .copied()
                .unwrap_or((PageSpace::Private { own: false }, None)),
        }
    }
}

/// The nodes of a tree with what the principal may do with each, the `limit` first, and
/// where the rest start, when there are more.
fn tree(
    mut nodes: Vec<TreeNode>,
    limit: i64,
    space_of: impl Fn(Space) -> Option<PageSpace>,
    standing: &Standing,
    owners: &OwnerSeats,
) -> Tree {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = nodes.len() > limit;
    nodes.truncate(limit);
    let next = more
        .then(|| nodes.last().map(|node| node.path.clone()))
        .flatten();
    let pages = nodes
        .into_iter()
        .filter_map(|node| {
            let mine = (space_of(node.space)?, node.shared);
            let access = access_of(standing, mine, owners.of(&node, mine))?;
            Some(TreePage {
                id: node.id,
                kind: node.kind,
                parent_id: node.parent_id,
                space: node.space,
                title: node.title,
                icon: node.icon,
                child_count: node.child_count,
                updated_at: node.updated_at,
                content_seq: node.content_seq,
                access,
                members_hidden: standing.members_hidden(),
            })
        })
        .collect();
    Tree { pages, next }
}

pub(super) fn list_limit(limit: Option<i64>) -> Result<i64, PageError> {
    match limit {
        None => Ok(MAX_LIST),
        Some(limit) if (1..=MAX_LIST).contains(&limit) => Ok(limit),
        Some(_) => Err(PageError::InvalidInput(format!(
            "a list holds 1 to {MAX_LIST} pages at a time"
        ))),
    }
}

pub(super) const INVALID_CURSOR: &str =
    "this cursor comes from no list: pass back the one a list answered";

/// A tree's cursor: the place in the tree of the last page listed, made of position keys,
/// ids and the `!` between levels.
fn tree_cursor(cursor: &str) -> Result<&str, PageError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '!' || c == '-';
    if cursor.is_empty() || cursor.len() > MAX_CURSOR || !cursor.chars().all(allowed) {
        return Err(PageError::InvalidInput(INVALID_CURSOR.to_owned()));
    }
    Ok(cursor)
}

/// Where a trash list goes on from: when the last page listed went to the trash, in
/// microseconds, and its id.
fn trash_position(at: OffsetDateTime, id: Uuid) -> String {
    format!("{}.{id}", at.unix_timestamp_nanos() / 1000)
}

fn trash_cursor(cursor: &str) -> Result<(OffsetDateTime, Uuid), PageError> {
    let invalid = || PageError::InvalidInput(INVALID_CURSOR.to_owned());
    let (micros, id) = cursor.split_once('.').ok_or_else(invalid)?;
    let nanos = micros
        .parse::<i128>()
        .ok()
        .and_then(|micros| micros.checked_mul(1000))
        .ok_or_else(invalid)?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| invalid())?;
    Ok((at, Uuid::try_parse(id).map_err(|_| invalid())?))
}

/// The pages and databases the principal sees in the workspaces of `workspace_ids`, the
/// most recently changed first, at most `limit` and [`MAX_RECENT`].
async fn recent_in(
    conn: &mut PgConnection,
    principal: &Principal,
    workspace_ids: &[Uuid],
    limit: usize,
) -> Result<Vec<PageView>, PageError> {
    let ids = repo::recent(&mut *conn, workspace_ids, RECENT_CANDIDATES).await?;
    let mut seen = Facts::read(&mut *conn, principal, &ids)
        .await?
        .seen(principal)?;
    let mut list: Vec<PageView> = ids
        .iter()
        .filter_map(|id| seen.remove(id).flatten())
        .take(limit.min(MAX_RECENT))
        .collect();
    hide_parents(&mut *conn, principal, &mut list).await?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_stay_within_bounds() {
        assert_eq!(list_limit(None).ok(), Some(MAX_LIST));
        assert_eq!(list_limit(Some(1)).ok(), Some(1));
        assert_eq!(list_limit(Some(MAX_LIST)).ok(), Some(MAX_LIST));
        for bad in [0, -1, MAX_LIST + 1] {
            assert!(list_limit(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn cursors_are_checked() {
        assert!(tree_cursor("a0!a1V").is_ok());
        assert!(tree_cursor("0193a5b2-0000-7000-8000-0000000000a1!a0").is_ok());
        for bad in ["", "a0 a1", "a0;drop", &"a".repeat(MAX_CURSOR + 1)] {
            assert!(tree_cursor(bad).is_err(), "{bad:?}");
        }

        let at = OffsetDateTime::from_unix_timestamp(1_795_348_800).expect("a time");
        let id = Uuid::from_u128(0x0193_a5b2_0000_7000_8000_0000_0000_00a1);
        let cursor = trash_position(at, id);
        assert_eq!(
            cursor,
            "1795348800000000.0193a5b2-0000-7000-8000-0000000000a1"
        );
        assert_eq!(trash_cursor(&cursor).ok(), Some((at, id)));
        for bad in [
            "",
            "123",
            "x.0193a5b2-0000-7000-8000-0000000000a1",
            "1.nope",
            // Past what an i128 of nanoseconds holds, and past what a time does.
            "170141183460469231731687303715884105727.0193a5b2-0000-7000-8000-0000000000a1",
            "-170141183460469231731687303715884105728.0193a5b2-0000-7000-8000-0000000000a1",
            "9223372036854775807.0193a5b2-0000-7000-8000-0000000000a1",
        ] {
            assert!(trash_cursor(bad).is_err(), "{bad:?}");
        }
    }
}
