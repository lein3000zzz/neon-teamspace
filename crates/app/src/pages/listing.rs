//! A workspace's pages as a client that keeps a copy of them lists them: every page the
//! caller may see, in the trash or not, flat, in the order of their ids, a part at a time;
//! and, from a cursor an earlier listing gave, only the pages changed since.
//!
//! Each page comes with its place and title, `updated_at`, the number of its document's
//! latest change, and when it went to the trash, so a client that compares each of them with
//! what it holds finds renames, moves, trashes and edits without reading each page:
//! `updated_at` alone does not move with a trash, a restore or a move of a page above. Whom a
//! page shows to is the rules' to say, as for every read: the candidates come from the store,
//! and the rules keep those the caller may see, an agent only what its owner sees too.
//!
//! A cursor names the oldest transaction running as the listing began, as
//! [`oldest_running`](neon_store::pages::oldest_running) gives it, and what decides which
//! pages the caller may see. From it, a listing gives the pages changed by that transaction
//! or a later one, which takes in every change the earlier listing could not see, and some
//! it did: a page may come again unchanged. Once what decides the caller's access changed,
//! as a share, a teamspace joined or left, or a new role, when the listing asks for rows and
//! the cursor's did not or the other way round, or once the cursor cannot be trusted, the
//! listing is complete instead, and says so: a client then treats what it holds and the
//! listing lacks as gone from its reach.

use neon_domain::auth::Principal;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use uuid::Uuid;

use super::operations::in_workspace;
use super::trees::{INVALID_CURSOR, list_limit};
use super::{Facts, PageError, PageService, PageView, hide_parents};
use crate::standing::owner_of;
use neon_store::pages as repo;

/// How many batches of candidates a listing reads, at most, looking for pages the caller
/// may see, before it answers with what it found and where to go on.
const LIST_ROUNDS: usize = 10;

/// The longest cursor or continuation taken.
const MAX_TOKEN: usize = 256;

/// A page as a listing gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedPage {
    /// The page, with what the caller may do with it; the page above it is left out when
    /// they may not see that one.
    pub view: PageView,
    /// The number of its document's latest change, which grows with every change to it.
    pub content_seq: i64,
}

/// A part of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageListing {
    pub pages: Vec<ListedPage>,
    /// Where the next part starts, when there may be more: the listing goes on as it began.
    pub next: Option<String>,
    /// What to list from next time, for the pages changed since this listing began.
    pub cursor: String,
    /// Whether the listing holds every page the caller may see, rather than those changed
    /// since a cursor.
    pub complete: bool,
}

/// What a listing is asked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct ListingQuery<'a> {
    /// A cursor an earlier listing gave: only the pages changed since.
    pub changed_since: Option<&'a str>,
    /// The `next` of the part before, which carries how the listing began: the other
    /// fields but `limit` are not read with it.
    pub after: Option<&'a str>,
    /// Pages in the part, 1 to [`MAX_LIST`](super::MAX_LIST).
    pub limit: Option<i64>,
    /// Lists databases' rows too.
    pub rows: bool,
}

/// How a listing goes: when it began, as a cursor, from which cursor, and how far it got.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Progress {
    /// The oldest transaction running as the listing began.
    began: i64,
    /// What decided the caller's access as it began.
    access: String,
    /// The transaction the cursor listed from named: only the pages changed since.
    since: Option<i64>,
    rows: bool,
    /// The last page read.
    last: Option<Uuid>,
}

impl Progress {
    fn cursor(&self) -> String {
        format!("{}.{}", self.began, self.access)
    }

    fn continuation(&self, last: Uuid) -> String {
        let since = self
            .since
            .map_or_else(|| "all".to_owned(), |since| since.to_string());
        let rows = if self.rows { "rows" } else { "pages" };
        format!("{}.{}.{since}.{rows}.{last}", self.began, self.access)
    }

    fn resume(token: &str) -> Result<Self, PageError> {
        let invalid = || PageError::InvalidInput(INVALID_CURSOR.to_owned());
        if token.len() > MAX_TOKEN {
            return Err(invalid());
        }
        let mut parts = token.split('.');
        let (Some(began), Some(access), Some(since), Some(rows), Some(last), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(invalid());
        };
        Ok(Self {
            began: transaction(began).ok_or_else(invalid)?,
            access: mark(access).ok_or_else(invalid)?,
            since: match since {
                "all" => None,
                since => Some(transaction(since).ok_or_else(invalid)?),
            },
            rows: match rows {
                "rows" => true,
                "pages" => false,
                _ => return Err(invalid()),
            },
            last: Some(Uuid::try_parse(last).map_err(|_| invalid())?),
        })
    }
}

/// A transaction's number, as a token holds it.
fn transaction(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// What decided someone's access, as a token holds it.
fn mark(text: &str) -> Option<String> {
    (text.len() == 16
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    .then(|| text.to_owned())
}

/// A cursor's transaction and access mark.
fn read_cursor(cursor: &str) -> Result<(i64, String), PageError> {
    let invalid = || PageError::InvalidInput(INVALID_CURSOR.to_owned());
    if cursor.len() > MAX_TOKEN {
        return Err(invalid());
    }
    let (began, access) = cursor.split_once('.').ok_or_else(invalid)?;
    Ok((
        transaction(began).ok_or_else(invalid)?,
        mark(access).ok_or_else(invalid)?,
    ))
}

/// What decides which pages of the workspace the principal may see, and an agent's owner,
/// with whether the listing gives rows, as 16 hex digits that change whenever any of it
/// does: a cursor counts only for a listing of the same rows.
async fn access_mark(
    conn: &mut PgConnection,
    principal: &Principal,
    workspace_id: Uuid,
    rows: bool,
) -> Result<String, PageError> {
    let mut hash = Sha256::new();
    hash.update(workspace_id.as_bytes());
    hash.update(principal.user.id.as_bytes());
    hash.update([u8::from(rows)]);
    hash.update(repo::access_marks(&mut *conn, workspace_id, principal.user.id).await?);
    if let Some(owner) = owner_of(principal) {
        hash.update(b"\0owner\0");
        hash.update(owner.as_bytes());
        hash.update(repo::access_marks(&mut *conn, workspace_id, owner).await?);
    }
    let digest = hash.finalize();
    Ok(digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

impl PageService {
    /// The pages of a workspace the caller may see, in the trash or not, rows only when
    /// asked, in the order of their ids: every one, or with `changed_since`, those changed
    /// since that cursor's listing began, which some it gave already may come with. Once
    /// what decides the caller's access changed since, or the cursor tells nothing, every one
    /// again, and the listing says it is complete.
    pub async fn list_pages(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        query: ListingQuery<'_>,
    ) -> Result<PageListing, PageError> {
        self.observe("list_pages", async {
            let limit = list_limit(query.limit)?;
            let size = usize::try_from(limit).unwrap_or(usize::MAX);
            let mut conn = self.pool().acquire().await?;
            in_workspace(&mut conn, principal, workspace_id).await?;
            let mut progress = match query.after {
                Some(after) => Progress::resume(after)?,
                None => {
                    let access =
                        access_mark(&mut conn, principal, workspace_id, query.rows).await?;
                    let began = repo::oldest_running(&mut *conn).await?;
                    let since = match query.changed_since.map(read_cursor).transpose()? {
                        // A cursor past the transactions there have been comes from another
                        // database, as one restored from a backup: it tells nothing.
                        Some((since, mark)) if mark == access && since <= began => Some(since),
                        _ => None,
                    };
                    Progress {
                        began,
                        access,
                        since,
                        rows: query.rows,
                        last: None,
                    }
                }
            };
            let mut pages: Vec<ListedPage> = Vec::new();
            let mut more = true;
            'rounds: for _ in 0..LIST_ROUNDS {
                let batch = repo::listing(
                    &mut *conn,
                    workspace_id,
                    progress.last,
                    progress.since,
                    progress.rows,
                    limit,
                )
                .await?;
                let exhausted = batch.len() < size;
                let ids: Vec<Uuid> = batch.iter().map(|(id, _)| *id).collect();
                let mut seen = Facts::read(&mut conn, principal, &ids)
                    .await?
                    .seen(principal)?;
                let count = batch.len();
                for (index, (id, content_seq)) in batch.into_iter().enumerate() {
                    progress.last = Some(id);
                    if let Some(view) = seen.remove(&id).flatten() {
                        pages.push(ListedPage { view, content_seq });
                        if pages.len() == size {
                            more = !(exhausted && index + 1 == count);
                            break 'rounds;
                        }
                    }
                }
                if exhausted {
                    more = false;
                    break;
                }
            }
            let mut views: Vec<PageView> = pages.iter().map(|page| page.view.clone()).collect();
            hide_parents(&mut conn, principal, &mut views).await?;
            for (page, view) in pages.iter_mut().zip(views) {
                page.view = view;
            }
            Ok(PageListing {
                pages,
                next: progress
                    .last
                    .filter(|_| more)
                    .map(|last| progress.continuation(last)),
                cursor: progress.cursor(),
                complete: progress.since.is_none(),
            })
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(since: Option<i64>, rows: bool) -> Progress {
        Progress {
            began: 7_310,
            access: "aaaabbbbccccdddd".to_owned(),
            since,
            rows,
            last: None,
        }
    }

    #[test]
    fn continuations_carry_how_a_listing_began() {
        let last = Uuid::from_u128(0x0193_a5b2_0000_7000_8000_0000_0000_00a1);
        for (since, rows) in [(None, false), (Some(7_000), true), (Some(0), false)] {
            let began = progress(since, rows);
            let token = began.continuation(last);
            let resumed = Progress::resume(&token).expect("resumes");
            assert_eq!(
                resumed,
                Progress {
                    last: Some(last),
                    ..began
                }
            );
        }
        assert_eq!(
            progress(Some(7_000), true).continuation(last),
            "7310.aaaabbbbccccdddd.7000.rows.0193a5b2-0000-7000-8000-0000000000a1"
        );
        assert_eq!(progress(None, false).cursor(), "7310.aaaabbbbccccdddd");
    }

    #[test]
    fn tokens_from_no_listing_are_refused() {
        let id = "0193a5b2-0000-7000-8000-0000000000a1";
        for bad in [
            String::new(),
            "7310".to_owned(),
            "7310.aaaabbbbccccdddd.all.pages".to_owned(),
            format!("7310.aaaabbbbccccdddd.all.pages.{id}.more"),
            format!("x.aaaabbbbccccdddd.all.pages.{id}"),
            format!("-1.aaaabbbbccccdddd.all.pages.{id}"),
            format!("7310.AAAABBBBCCCCDDDD.all.pages.{id}"),
            format!("7310.0123.all.pages.{id}"),
            format!("7310.aaaabbbbccccdddd.some.pages.{id}"),
            format!("7310.aaaabbbbccccdddd.all.rowz.{id}"),
            "7310.aaaabbbbccccdddd.all.pages.nope".to_owned(),
            format!("99999999999999999999.aaaabbbbccccdddd.all.pages.{id}"),
            "1".repeat(MAX_TOKEN + 1),
        ] {
            assert!(Progress::resume(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            read_cursor("7310.aaaabbbbccccdddd").ok(),
            Some((7_310, "aaaabbbbccccdddd".to_owned()))
        );
        for bad in [
            "",
            "7310",
            "7310.",
            ".aaaabbbbccccdddd",
            "+7.aaaabbbbccccdddd",
            "7310.xyz",
        ] {
            assert!(read_cursor(bad).is_err(), "{bad:?}");
        }
    }
}
