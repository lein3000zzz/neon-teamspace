//! `/api/v1/pages/{id}/markdown`: a page's content as markdown with its blocks' ids, and
//! edits of it that name those blocks, made through the page's live document so whoever has
//! it open sees them at once.
//!
//! Reading needs a session or a token with `read`, editing one with `write`. The markdown
//! is the one the docs' block id section describes: a line `<!-- block <id> -->` before each
//! block, which markdown sent back may keep or leave out. Each read has a revision, which an
//! edit that replaces a range or the body names as its `base`, and is refused with
//! `409 edit_conflict` once the page is at another: see [`neon_app::sync::revision`]. Markdown a caller sends, here, to
//! a new page or over MCP, nests at most [`MAX_DEPTH`] levels of blocks: deeper is refused,
//! as an incoming webhook refuses it, rather than read at the last level as an import is.
//!
//! A `merge` operation takes a copy of the page made elsewhere, with the markdown it was made
//! from, and merges it into the page as it is now, never refused for what changed meanwhile:
//! see [`neon_blocks::edit::Merge`]. Each block both changed apart gets a thread of comments
//! by the caller, and the answer tells the markdown the merge left, which the copy's next
//! merge is based on.

use std::collections::{HashMap, HashSet};

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use neon_app::comments::CommentService;
use neon_app::databases::{DatabaseService, RowDetails, etag};
use neon_app::pages::{ClientRefClaim, ClientRefTarget, client_ref_request};
use neon_app::sync::{Edited, SyncService, revision_of_markdown};
use neon_blocks::edit::{Applied, Conflict, Edit, MAX_MERGE_BLOCKS, Merge};
use neon_blocks::embeds::TitleEmbeds;
use neon_blocks::markdown::{
    MAX_DEPTH, TooDeep, to_markdown_with_ids, try_from_markdown_with_embeds,
    try_from_markdown_with_ids_and_embeds,
};
use neon_blocks::{Block, Document, Inline};
use neon_domain::pages::PageKind as DomainPageKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::answers::AnsweredFor;
use super::client_refs::{Kept, RUNNING_FOR, claim, replayed, run_claimed};
use super::databases::PropertyKind;
use super::error::{ApiError, ErrorBody};
use super::extract::{Json as Body, JsonBytes, Path};
use super::pages::Page;
use super::principal::Authenticated;

/// A page's content as markdown.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PageMarkdown {
    pub page: Page,
    /// Its blocks as markdown, each after a line `<!-- block <id> -->` that names it.
    #[schema(example = "<!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->\n# Plan\n")]
    pub markdown: String,
    /// The revision of what `markdown` shows, which changes whenever it does: an edit that
    /// replaces a range or the body sends it as its `base`.
    #[schema(example = "AAAAAAAAAAAAAAAAAAAAAA")]
    pub revision: String,
    /// For a row: each property of its database, in order, with the row's value and its
    /// etag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<RowProperty>>,
}

/// A property of a row's database, with the row's value of it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RowProperty {
    pub id: Uuid,
    #[schema(example = "Status")]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyKind,
    /// The value as rows give it, by id; null without one.
    pub value: Option<Json>,
    /// The value as people read it: options and people by name, numbers in their format;
    /// null without one.
    #[schema(example = "In progress")]
    pub text: Option<String>,
    /// A short hash of `value`, the same as long as the value is, null included: a change to
    /// the row names it in `expect` to change the property only while it is as read.
    #[schema(example = "kq3Hn0Wv1bQyXl2s")]
    pub etag: String,
}

impl PageMarkdown {
    pub fn new(page: Page, document: &neon_blocks::Document, row: Option<RowDetails>) -> Self {
        let markdown = to_markdown_with_ids(document);
        Self {
            page,
            revision: revision_of_markdown(&markdown),
            markdown,
            properties: row.map(|details| {
                details
                    .properties
                    .into_iter()
                    .map(|(property, text)| {
                        let value = details.row.values.get(&property.id.to_string()).cloned();
                        RowProperty {
                            etag: etag(value.as_ref()),
                            value,
                            kind: property.kind().into(),
                            id: property.id,
                            name: property.name,
                            text,
                        }
                    })
                    .collect()
            }),
        }
    }
}

/// One change to a page's blocks. Markdown may hold the lines naming blocks that reading
/// it gives; they are left out.
#[derive(Debug, Clone, Deserialize, ToSchema, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditOperation {
    /// Adds the blocks of `markdown` at the end of the page, before the empty paragraph
    /// the editor keeps last.
    Append { markdown: String },
    /// Adds the blocks of `markdown` right after the block `block_id`, beside it under the
    /// same block.
    InsertAfter { block_id: String, markdown: String },
    /// Replaces the blocks from `from` to `to`, siblings in order, both included, with the
    /// blocks of `markdown`, or removes them when it is empty. `to` is `from` when absent.
    ReplaceRange {
        from: String,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        markdown: String,
    },
    /// Replaces `find`, matched exactly within one line of a block's text, with
    /// `replace`, which takes the styles of the first character it replaces. Unless `all`,
    /// `find` must be in the page once; with `all`, it is replaced at most 10000 times.
    FindReplace {
        find: String,
        replace: String,
        #[serde(default)]
        all: bool,
    },
    /// Replaces every block with those of `markdown`, but those that come out the same,
    /// which stay as they are with their ids. The markdown reading gives, sent back with
    /// its lines naming blocks, changes nothing, but that a paragraph that is `![[Title]]`
    /// alone becomes an embed once exactly one page the caller sees has that title.
    ReplaceBody { markdown: String },
    /// Merges a copy of the page into it as it is now: `base` is the markdown with block
    /// ids the copy was made from, as reading gave it, and `markdown` the copy now, with or
    /// without those lines. What the copy changed since `base` applies where the page did
    /// not change it meanwhile; a block both changed apart keeps the page's version with the
    /// copy's right after it, flagged with a thread of comments. A paragraph of `markdown`
    /// that is `![[Title]]` alone embeds the page of that title, as the other operations
    /// read it, so a copy that writes the page's embeds as Obsidian does keeps them; one
    /// `base` holds as the same text, the copy left as it was, stays text. An edit's only
    /// operation; it needs no `base` revision. Each of `base` and `markdown` holds at most
    /// 20000 blocks.
    Merge { base: String, markdown: String },
}

/// The blocks of markdown a caller sends, with the paragraphs among them that embed a page by
/// title alone, refused with `invalid_input` when they nest deeper than [`MAX_DEPTH`] levels.
pub(crate) fn read_markdown(markdown: &str) -> Result<(Document, TitleEmbeds), ApiError> {
    try_from_markdown_with_embeds(markdown).map_err(too_deep)
}

fn too_deep(_: TooDeep) -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "invalid_input",
        format!("the markdown nests blocks more than {MAX_DEPTH} levels deep"),
    )
}

/// The blocks of a merge's markdown, with the ids its lines name and the paragraphs among
/// them that embed a page by title alone, refused with `invalid_input` when they nest too
/// deep or are more than [`MAX_MERGE_BLOCKS`].
fn read_merged(markdown: &str, what: &str) -> Result<(Vec<Block>, TitleEmbeds), ApiError> {
    let (document, embeds) = try_from_markdown_with_ids_and_embeds(markdown).map_err(too_deep)?;
    if document.walk().count() > MAX_MERGE_BLOCKS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            format!("a merge's {what} holds at most {MAX_MERGE_BLOCKS} blocks"),
        ));
    }
    Ok((document.blocks, embeds))
}

/// The text of a paragraph, as a merge matches one that reads as an embed by title alone.
fn text_of(block: &Block) -> String {
    block
        .kind
        .inline_content()
        .map(Inline::plain_text)
        .unwrap_or_default()
}

/// The paragraphs of a merge's base that read as embeds by title alone, which the page holds
/// as text: those the copy's paragraphs name by id, with their text, and how many of each
/// text the others are, for the copy's paragraphs without an id to match.
#[derive(Default)]
struct HeldText {
    by_id: HashSet<(String, String)>,
    by_text: HashMap<String, usize>,
}

impl HeldText {
    fn new(base: &[Block], held: &TitleEmbeds, copy: &[Block]) -> Self {
        fn ids<'a>(blocks: &'a [Block], into: &mut HashSet<&'a str>) {
            for block in blocks {
                into.extend(block.id.as_deref());
                ids(&block.children, into);
            }
        }
        let mut named = HashSet::new();
        ids(copy, &mut named);
        let mut found = Self::default();
        for block in held.paragraphs(base) {
            match block.id.as_deref() {
                Some(id) if named.contains(id) => {
                    found.by_id.insert((id.to_owned(), text_of(block)));
                }
                _ => *found.by_text.entry(text_of(block)).or_default() += 1,
            }
        }
        found
    }

    /// Whether the copy's paragraph is one of these, as the page held it: the same block with
    /// the same text, or, without an id, one more paragraph of that text than were matched.
    fn kept(&mut self, block: &Block) -> bool {
        let text = text_of(block);
        match &block.id {
            Some(id) => self.by_id.contains(&(id.clone(), text)),
            None => match self.by_text.get_mut(&text) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    true
                }
                _ => false,
            },
        }
    }
}

impl EditOperation {
    /// The edit the operation makes, with the paragraphs of the blocks it writes that embed a
    /// page by title alone.
    pub(crate) fn read(self) -> Result<(Edit, TitleEmbeds), ApiError> {
        let read = |markdown: &str| {
            read_markdown(markdown).map(|(document, embeds)| (document.blocks, embeds))
        };
        Ok(match self {
            Self::Append { markdown } => {
                let (blocks, embeds) = read(&markdown)?;
                (Edit::Append { blocks }, embeds)
            }
            Self::InsertAfter { block_id, markdown } => {
                let (blocks, embeds) = read(&markdown)?;
                (Edit::InsertAfter { block_id, blocks }, embeds)
            }
            Self::ReplaceRange { from, to, markdown } => {
                let (blocks, embeds) = read(&markdown)?;
                let to = to.unwrap_or_else(|| from.clone());
                (Edit::ReplaceRange { from, to, blocks }, embeds)
            }
            Self::FindReplace { find, replace, all } => (
                Edit::FindReplace { find, replace, all },
                TitleEmbeds::default(),
            ),
            Self::ReplaceBody { markdown } => {
                let (blocks, embeds) = read(&markdown)?;
                (Edit::ReplaceBody { blocks }, embeds)
            }
            Self::Merge { base, markdown } => {
                // The copy's embeds by title alone are the pages they name, as other edits
                // read them; the base is the page as it was read, and stays as it was. A
                // paragraph of such text the page held when the copy was made, which the copy
                // kept as it was, stays text: the copy changed nothing there.
                let (base, held) = read_merged(&base, "base")?;
                let (blocks, mut embeds) = read_merged(&markdown, "markdown")?;
                let mut kept = HeldText::new(&base, &held, &blocks);
                embeds.retain(&blocks, |block| !kept.kept(block));
                let merge = Merge {
                    base,
                    blocks,
                    related: false,
                };
                (Edit::Merge(merge), embeds)
            }
        })
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EditPage {
    /// Made in order, all or none: 1 to 50, or one `merge`.
    pub operations: Vec<EditOperation>,
    /// The revision of the page the operations were made from, as reading it or the last
    /// edit answered. Needed by `replace_range` and `replace_body`, which are refused with
    /// `edit_conflict` once the page is at another revision. A merge does without it.
    #[serde(default)]
    pub base: Option<String>,
    /// A key of the client's own for this request, 1 to 64 printable ASCII characters such
    /// as a UUID: sent again by the same caller within a day, the request does nothing
    /// again and answers as the first did; with another request, it is refused with
    /// `client_ref_reused`.
    #[serde(default)]
    #[schema(example = "0193a5b2-0000-7000-8000-00000000c0de")]
    pub client_ref: Option<String>,
}

/// What an edit did.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EditedPage {
    pub page: Page,
    /// What each operation did, in order.
    pub results: Vec<EditResult>,
    /// The page's revision after the edit, when it was made on its `base`, or merged: the
    /// next edit may name it without reading again. Null otherwise, as the page may hold
    /// changes the caller has not read.
    pub revision: Option<String>,
    /// The page's blocks once the edit was made, as reading it then would have given them:
    /// each after a line `<!-- block <id> -->`, the blocks the edit added with their new
    /// ids, and what anyone else changed before it, merged. After a merge, what the copy
    /// now holds, and the `base` of its next merge. For an edit sent again with its
    /// `client_ref`, the page's blocks as they are now.
    #[schema(example = "<!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->\n# Plan\n")]
    pub markdown: String,
    /// The revision of `markdown`, set whatever the edit was based on: as `markdown` shows
    /// every change the page holds, the next edit may name it as its base.
    #[schema(example = "AAAAAAAAAAAAAAAAAAAAAA")]
    pub markdown_revision: String,
}

/// What one operation did.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EditResult {
    /// The ids of the blocks it added, in order, those under them left out.
    pub added: Vec<String>,
    /// How many blocks it removed, those under them left out.
    pub removed: usize,
    /// The ids of the blocks it removed, in order, those under them left out.
    pub removed_ids: Vec<String>,
    /// How many times it replaced the text it was to find.
    pub replaced: usize,
    /// The ids of the blocks a merge changed in place, in order: they keep their ids and
    /// colours, and, while their type stays the same, the comments on the text they keep. A
    /// block whose type changed was written anew in place, and comments on its text
    /// detached. Empty for other operations.
    pub changed: Vec<String>,
    /// The ids of the blocks a merge moved, in order. Empty for other operations.
    pub moved: Vec<String>,
    /// The blocks a merge found changed in the page and in the copy apart, in order. Empty
    /// for other operations.
    pub conflicts: Vec<MergeConflict>,
}

/// A block a merge found changed in the page and in the copy merged, each another way.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MergeConflict {
    pub kind: ConflictKind,
    /// The block flagged: the page's own, which stays, or for `deleted_in_page` the copy's
    /// version, put back.
    pub block_id: String,
    /// For `changed`, the copy's version, written right after the page's.
    pub copy_id: Option<String>,
    /// The thread of comments flagging it, started by the caller: on the block, or on the
    /// page for a block without text. For `deleted_in_copy`, which leaves the page as it
    /// was, the caller's open thread flagging it already, when the same copy was merged
    /// before. Null when none could be started, as when the caller comments too fast; the
    /// merge stands all the same.
    pub thread_id: Option<Uuid>,
}

/// How the page and the copy changed a block apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// Both changed it: the page's version stays, the copy's is right after it.
    Changed,
    /// The copy deleted it and the page changed it: it stays.
    DeletedInCopy,
    /// The page deleted it and the copy changed it: the copy's version is back.
    DeletedInPage,
}

impl From<neon_blocks::edit::ConflictKind> for ConflictKind {
    fn from(kind: neon_blocks::edit::ConflictKind) -> Self {
        match kind {
            neon_blocks::edit::ConflictKind::Changed => Self::Changed,
            neon_blocks::edit::ConflictKind::DeletedInCopy => Self::DeletedInCopy,
            neon_blocks::edit::ConflictKind::DeletedInPage => Self::DeletedInPage,
        }
    }
}

impl MergeConflict {
    fn new(conflict: Conflict, thread_id: Option<Uuid>) -> Self {
        Self {
            kind: conflict.kind.into(),
            block_id: conflict.block_id,
            copy_id: conflict.copy_id,
            thread_id,
        }
    }
}

impl EditResult {
    /// What an operation did, its conflicts flagged by the threads given, in order.
    fn new(applied: Applied, threads: Vec<Option<Uuid>>) -> Self {
        let mut threads = threads.into_iter();
        Self {
            added: applied.added,
            removed: applied.removed,
            removed_ids: applied.removed_ids,
            replaced: applied.replaced,
            changed: applied.changed,
            moved: applied.moved,
            conflicts: applied
                .conflicts
                .into_iter()
                .map(|conflict| MergeConflict::new(conflict, threads.next().flatten()))
                .collect(),
        }
    }
}

/// What a key keeps of an edit's answer: all but the page's markdown, which may be large,
/// and an edit sent again reads anew.
#[derive(Debug, Serialize, Deserialize)]
struct KeptEdit<P, R> {
    page: P,
    results: R,
    revision: Option<String>,
}

/// An edit's answer as a key keeps it.
fn kept_edit(edited: &EditedPage) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(&KeptEdit {
        page: &edited.page,
        results: &edited.results,
        revision: edited.revision.clone(),
    })
}

/// An edit's answer given again: what the key kept, with the page's markdown as it is now.
#[derive(Debug, Serialize)]
struct ReplayedEdit {
    #[serde(flatten)]
    kept: KeptEdit<Json, Json>,
    markdown: String,
    markdown_revision: String,
}

/// Answers an edit sent again with its key, which kept `kept` of the first answer, with the
/// page's markdown read anew as the caller reads it.
async fn replay_edit(
    state: &AppState,
    principal: &neon_domain::auth::Principal,
    id: Uuid,
    status: u16,
    kept: &[u8],
) -> Result<Response, ApiError> {
    let kept: KeptEdit<Json, Json> =
        serde_json::from_slice(kept).map_err(|_| ApiError::internal())?;
    let (_, document) = state.sync.read(principal, id).await?;
    let markdown = to_markdown_with_ids(&document);
    let body = serde_json::to_vec(&ReplayedEdit {
        kept,
        markdown_revision: revision_of_markdown(&markdown),
        markdown,
    })
    .map_err(|_| ApiError::internal())?;
    replayed(status, body)
}

impl From<Edited> for EditedPage {
    fn from(edited: Edited) -> Self {
        let markdown = to_markdown_with_ids(&edited.document);
        Self {
            page: edited.page.into(),
            results: edited
                .applied
                .into_iter()
                .map(|applied| EditResult::new(applied, Vec::new()))
                .collect(),
            revision: edited.revision,
            markdown_revision: revision_of_markdown(&markdown),
            markdown,
        }
    }
}

/// Makes the operations of an edit of a page's content as the principal, through REST and
/// MCP alike, and starts a thread of comments, as them, on each block a merge found changed
/// apart.
pub(crate) async fn edit_page(
    sync: &SyncService,
    comments: &CommentService,
    principal: &neon_domain::auth::Principal,
    id: Uuid,
    operations: Vec<EditOperation>,
    base: Option<String>,
) -> Result<EditedPage, ApiError> {
    let edits = operations
        .into_iter()
        .map(EditOperation::read)
        .collect::<Result<_, _>>()?;
    let mut edited = sync.edit_with_embeds(principal, id, edits, base).await?;
    let mut results = Vec::with_capacity(edited.applied.len());
    for applied in std::mem::take(&mut edited.applied) {
        let threads = if applied.conflicts.is_empty() {
            Vec::new()
        } else {
            comments
                .flag_conflicts(principal, id, &applied.conflicts)
                .await
        };
        results.push(EditResult::new(applied, threads));
    }
    let mut page = EditedPage::from(edited);
    page.results = results;
    Ok(page)
}

/// A page's content as markdown, with a row's properties: what reading it shows.
pub(crate) async fn page_markdown(
    sync: &SyncService,
    databases: &DatabaseService,
    principal: &neon_domain::auth::Principal,
    id: Uuid,
) -> Result<PageMarkdown, ApiError> {
    let (view, document) = sync.read(principal, id).await?;
    let row = match view.page.kind {
        DomainPageKind::Row => Some(databases.row_details(principal, id).await?),
        _ => None,
    };
    Ok(PageMarkdown::new(view.into(), &document, row))
}

#[utoipa::path(
    get,
    path = "/pages/{id}/markdown",
    tag = "pages",
    summary = "A page's content as markdown",
    description = "Its blocks as markdown, each block's id on a line of its own before it, \
                   `<!-- block <id> -->`, which the edits name, and for a row its properties \
                   with their values and etags, which `PATCH /rows/{id}` names in `expect`; and \
                   the revision they are at, which an edit replacing blocks names as its base. \
                   The markdown is Neon's dialect, version 2: GitHub-flavoured markdown with \
                   callouts, highlights and page embeds as Obsidian writes them, and Obsidian's \
                   math and wikilinks kept as written. A \
                   database has no body of its own: read its rows.",
    params(("id" = Uuid, Path, description = "The page's id.")),
    responses(
        (status = OK, description = "The page and its markdown.", body = PageMarkdown),
        (status = BAD_REQUEST, description = "invalid_input: a database.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn get_markdown(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
) -> Result<Body<PageMarkdown>, ApiError> {
    Ok(Body(
        page_markdown(&state.sync, &state.databases, &principal, id).await?,
    ))
}

#[utoipa::path(
    patch,
    path = "/pages/{id}/markdown",
    tag = "pages",
    summary = "Edit a page's content",
    description = "Makes the operations in order, all or none, through the page's live \
                   document: whoever has the page open sees the change at once, and what they \
                   type meanwhile merges with it. Operations name blocks by the ids reading the \
                   markdown shows. replace_range and replace_body need base, the revision the \
                   markdown they were made from was read at: once the page is at another, they \
                   are refused, as they would remove what was added or changed since. merge, \
                   an edit's only operation, takes a copy of the page edited elsewhere with the \
                   markdown it was made from, and merges it into the page as it is now: what \
                   the copy changed applies where the page did not change it meanwhile, and a \
                   block both changed apart keeps the page's version with the copy's right after \
                   it, flagged with a thread of comments by the caller. It is never refused for \
                   what changed meanwhile. Editing needs edit access to the page, out of the \
                   trash. A paragraph that other operations write as `![[Title]]` alone embeds \
                   the one page of that title out of the trash the caller sees in the \
                   workspace, its case aside, of the first 100 titles the operations name \
                   together, and stays text otherwise, as it does escaped, \
                   `!\\[\\[Title\\]\\]`. The answer holds the page's markdown and its \
                   revision once the edit was made, as reading it then would have given them, \
                   so the next edit needs no read first, and the next merge has its base. With \
                   `client_ref`, an edit sent again is not made twice: it answers as the first \
                   did, with `Idempotent-Replayed: true`, but for `markdown` and \
                   `markdown_revision`, which show the page as it is now, a base for the next \
                   edit. A page holds at most 16 MiB. Each user has 100 edits at once, through \
                   this route and MCP together, then two a second.",
    params(("id" = Uuid, Path, description = "The page's id.")),
    request_body = EditPage,
    responses(
        (status = OK, description = "What each operation did.", body = EditedPage),
        (status = BAD_REQUEST, description = "invalid_input: no operations or more than 50, a merge beside other operations, a merge's base or markdown holding more than 20000 blocks, markdown nesting blocks more than 32 levels deep, a database, or a client_ref that is not 1 to 64 printable ASCII characters; base_required: replace_range or replace_body without base; edit_refused: an operation names a block the page lacks or blocks that are no range, or its text is not in the page, there more than once, or with all more than 10000 times, or its blocks would go in so far into a long page that one edit's writes pass more than 4000000 blocks, or take longer than a second, and nothing changed.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden: the caller views the page and does not edit it, or it is in the trash; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "edit_conflict: the page is no longer at base, and the edit replaces blocks; base_unrelated: a merge's base is not this page's, none of its blocks in the page or its history and none of its text in the page; nothing changed. client_ref_reused: the client_ref was sent with another request; or client_ref_in_progress, with Retry-After: the request first sent with it still runs.", body = ErrorBody),
        (status = PAYLOAD_TOO_LARGE, description = "document_too_large: the page would grow past what it holds, or the operations' markdown makes more than 100000 blocks, table rows and cells, runs of text, line breaks and mentions together.", body = ErrorBody),
        (status = TOO_MANY_REQUESTS, description = "rate_limited: too many edits of pages' content; Retry-After says when to try again.", body = ErrorBody),
        (status = SERVICE_UNAVAILABLE, description = "unavailable: the server is stopping; or busy, with Retry-After: the caller has 8 large answers on their way already, and the edit, whose answer may be large, was not made: read them, then send it again.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn edit_markdown(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
    answered_for: Option<Extension<AnsweredFor>>,
    JsonBytes(body, bytes): JsonBytes<EditPage>,
) -> Result<Response, ApiError> {
    // The answer holds the page's markdown, which may be large: its turn is taken before the
    // edit is made, so a client refused one is refused an edit not made.
    if let Some(Extension(answered_for)) = &answered_for {
        answered_for.turn_ahead()?;
    }
    let request = client_ref_request("edit_page", &[id], &bytes);
    let client_ref = body.client_ref.clone();
    let work = {
        let state = state.clone();
        let principal = principal.clone();
        async move {
            let edited = edit_page(
                &state.sync,
                &state.comments,
                &principal,
                id,
                body.operations,
                body.base,
            )
            .await?;
            Ok((StatusCode::OK, edited))
        }
    };
    let Some(client_ref) = client_ref else {
        let (status, edited) = work.await?;
        return Ok((status, Body(edited)).into_response());
    };
    let target = ClientRefTarget::Page(id);
    match claim(
        &state,
        &principal,
        &client_ref,
        request,
        target,
        RUNNING_FOR,
    )
    .await?
    {
        ClientRefClaim::Run(ticket) => {
            run_claimed(&state, ticket, work, Kept::Part(kept_edit)).await
        }
        ClientRefClaim::Answered { status, body } => {
            replay_edit(&state, &principal, id, status, &body).await
        }
    }
}
