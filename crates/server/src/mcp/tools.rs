//! The MCP server's tools. Each acts through the app's services, as the API's routes do, in
//! the workspace of the object it is given, the workspace it names, or the one workspace of
//! a connection to one; and answers with the API's objects, as
//! structured content: those its route answers with, but for `create_page`, which answers
//! as `read_page` does, with the page and its markdown, and `get_page_tree`, which nests the
//! pages its routes list flat. Its arguments are checked against the JSON schema it
//! publishes, as their types read them: an unknown field, a missing one or a value of the
//! wrong type is refused. A refusal is a tool error, with the API's code and message.
//!
//! Each tool's action is also a route of the API, taking the same tokens: a test holds the
//! table of them, and fails when a tool has no route or a route goes.
//!
//! A connection **spans** when its OAuth grant reaches more than one workspace: several, every
//! workspace of its person's, or full access. It is offered `list_workspaces`, and with full
//! access `create_workspace`; a tool that works in a workspace and is given no object to find
//! it from takes `workspace_id`, and is refused with `workspace_required` without it; and
//! reads that cover workspaces cover every one it reaches. Every other connection works in its
//! one workspace, exactly as before: see [`spans`].

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use neon_app::comments::{Placing, ThreadQuery};
use neon_app::databases::{Expected, NewDatabase, NewRow, QueryInput};
use neon_app::notifications::InboxQuery;
use neon_app::pages::{ListingQuery, NewPage};
use neon_app::workspaces::NewWorkspace;
use neon_domain::auth::{Principal, Scope};
use neon_domain::pages::PageStyle;
use rmcp::handler::server::common::schema_for_input;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use super::Services;
use crate::http::ApiError;
use crate::http::comments::{CommentList, PostedComment, ThreadList};
use crate::http::content::{EditOperation, edit_page, page_markdown, read_markdown};
use crate::http::database_rows::{ChangedRow, QueryAnswer, Row};
use crate::http::databases::{
    AddProperty, Database, Filter, NumberFormat, OptionChange, Property, PropertyKind, Sort,
    embed_in, embedding,
};
use crate::http::history::{PageVersion, VersionList};
use crate::http::inbox::{Marked, NotificationList};
use crate::http::pages::{Page, PageListing, Placement, TreePage, location};
use crate::http::search::{SearchAcross, SearchResults};
use crate::http::teamspaces::TeamspaceList;
use crate::http::whoami::WhoAmI;
use crate::http::workspaces::{Member, MemberList, Workspace, WorkspaceList, WorkspaceSummary};

/// How deep a tree goes unless asked otherwise, and at most.
const TREE_DEPTH: u8 = 3;
const MAX_TREE_DEPTH: u8 = 10;

/// The most pages a tree holds, read a part at a time.
const MAX_TREE_PAGES: usize = 2000;

/// The most workspaces a read across them covers: more, and the connection names one, as a
/// request to the API does.
pub(crate) use neon_app::workspaces::MAX_SPAN;

/// How many of the workspaces to choose from `workspace_required` names.
const NAMED_SPAN: usize = 20;

/// The sentence of each tool that takes `workspace_id`.
macro_rules! workspace_id_sentence {
    () => {
        " workspace_id names the workspace: needed on a connection to several, which \
         list_workspaces names; on a connection to one, that one when absent."
    };
}

/// Why a tool did not do what it was asked.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub(crate) struct ToolError {
    /// The API's code, such as `not_found`.
    pub(crate) code: &'static str,
    pub(crate) message: String,
    /// The caller's to fix, rather than the server's failure.
    pub(crate) expected: bool,
    /// More of what went wrong, beside the code and message.
    details: Option<(&'static str, Json)>,
}

impl ToolError {
    pub(crate) fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            expected: true,
            details: None,
        }
    }

    /// The tool's answer: an error the caller reads, its code and message also as
    /// structured content.
    pub(crate) fn into_result(self) -> CallToolResult {
        let mut error = json!({"code": self.code, "message": self.message});
        if let Some((key, value)) = self.details {
            error[key] = value;
        }
        let mut result = CallToolResult::error(vec![ContentBlock::text(self.message)]);
        result.structured_content = Some(json!({"error": error}));
        result
    }
}

impl From<ApiError> for ToolError {
    /// The API's answer as a tool's. A wait the API would send as `Retry-After` is the
    /// error's `retry_after`, in whole seconds rounded up, and its message says it too; the
    /// holders of a row a claim was refused for are its `holders`, and the properties a
    /// change to a row found changed its `conflicts`, as the API's error has them.
    fn from(error: ApiError) -> Self {
        let wait = error
            .retry_after()
            .map(|wait| (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1));
        let message = match wait {
            Some(seconds) => format!("{}: try again in {seconds}s", error.message()),
            None => error.message().to_owned(),
        };
        let details = match wait {
            Some(seconds) => Some(("retry_after", json!(seconds))),
            None if !error.holders().is_empty() => Some(("holders", json!(error.holders()))),
            None if !error.conflicts().is_empty() => Some(("conflicts", json!(error.conflicts()))),
            None => None,
        };
        Self {
            code: error.code(),
            message,
            expected: !error.status().is_server_error(),
            details,
        }
    }
}

/// A use case's refusal, as the API answers it.
fn refused(error: impl Into<ApiError>) -> ToolError {
    ToolError::from(error.into())
}

/// Which connections a tool is offered to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Every connection.
    Every,
    /// Those that span workspaces.
    Spanning,
    /// Those with full access.
    Full,
}

/// Whether a connection spans workspaces: its OAuth grant reaches more than one, or every
/// workspace of its person's now and later, or the account. Every other connection, an
/// agent's, a grant's to one workspace, a token bound to one, works in that one.
pub(crate) fn spans(principal: &Principal) -> bool {
    principal.via_grant().is_some() && principal.single_workspace().is_none()
}

/// A tool: its name, what it is for, the scope it needs and the schema of its arguments.
pub(crate) struct Spec {
    pub(crate) name: &'static str,
    title: &'static str,
    description: &'static str,
    /// Which connections it is offered to.
    offered: Offer,
    /// Needs the write scope; otherwise the tool only reads.
    writes: bool,
    /// May remove or overwrite what is there, rather than only add: values, a status, a
    /// page's place.
    destructive: bool,
    /// Called again with the same arguments, changes nothing more.
    idempotent: bool,
    schema: fn() -> Arc<JsonObject>,
}

impl Spec {
    /// Whether the connection of `principal` is offered it.
    pub(crate) fn offered_to(&self, principal: &Principal) -> bool {
        match self.offered {
            Offer::Every => true,
            Offer::Spanning => spans(principal),
            Offer::Full => spans(principal) && principal.account_wide(),
        }
    }

    pub(crate) fn tool(&self) -> Tool {
        let annotations = ToolAnnotations::with_title(self.title)
            .read_only(!self.writes)
            .destructive(self.destructive)
            .idempotent(self.idempotent)
            .open_world(false);
        Tool::new(self.name, self.description, (self.schema)())
            .with_title(self.title)
            .with_annotations(annotations)
    }
}

/// The JSON schema of a tool's arguments.
fn schema<T: JsonSchema + 'static>() -> Arc<JsonObject> {
    schema_for_input::<T>().unwrap_or_else(|_| {
        let mut object = JsonObject::new();
        object.insert("type".to_owned(), json!("object"));
        Arc::new(object)
    })
}

/// Every tool, in the order tools/list gives them. A connection to one workspace is offered
/// those of [`Offer::Every`], in this order, as it always was.
pub(crate) const TOOLS: [Spec; 26] = [
    Spec {
        name: "whoami",
        title: "Who am I",
        description: "Whom this connection acts as: the identity, a person or an agent with the \
                      person it acts for, its scopes, and the workspace it works in with its \
                      role there, or, on a connection to several, its access: list_workspaces \
                      names them; and markdown_dialect, the version of the pages' markdown.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<NoArguments>,
    },
    Spec {
        name: "list_workspaces",
        title: "List workspaces",
        description: "The workspaces this connection works in, by name, each with your role \
                      there as this connection's scopes let it act, and whether you may make \
                      one. Name one as workspace_id to the tools that take it.",
        offered: Offer::Spanning,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<NoArguments>,
    },
    Spec {
        name: "create_workspace",
        title: "Create a workspace",
        description: "Makes a workspace with its default teamspace, General, and you as the \
                      owner of both, as the server lets you make workspaces. A slug is made \
                      from the name when none is given.",
        offered: Offer::Full,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<CreateWorkspaceArguments>,
    },
    Spec {
        name: "list_members",
        title: "List members",
        description: concat!(
            "The workspace's members, people and agents, with their roles. An agent shows the \
             person it acts for. A guest sees only themselves.",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<WorkspaceArguments>,
    },
    Spec {
        name: "list_teamspaces",
        title: "List teamspaces",
        description: concat!(
            "The workspace's teamspaces this connection sees, the default one first, with its \
             role in each. Pages live in teamspaces, or are private.",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<WorkspaceArguments>,
    },
    Spec {
        name: "get_page_tree",
        title: "Get a page tree",
        description: concat!(
            "The pages of a teamspace, or the private pages when no teamspace is named, nested \
             to a depth: each with its kind (page, database), title and how many pages are \
             under it. Databases' rows are left out: query the database. Without a teamspace,",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<TreeArguments>,
    },
    Spec {
        name: "search",
        title: "Search the workspace",
        description: "Pages, databases and rows this connection sees whose title, text, rows' \
                      text values or comments match the query, the best first, each with a \
                      snippet whose runs mark the matches; a part at a time: pass `next` back \
                      as `after`. Words must all be there (two characters or more also find \
                      the words they start), \"quoted words\" in that order, -word leaves out, \
                      OR between two terms finds either; titles also match misspelled. \
                      Filters: teamspace_id, kind (page, database or row), created_by, \
                      edited_by (who changed it last), edited_within such as 7d. Without a \
                      query, the filters list what changed last. Text is found once the \
                      server saved the page, a moment after an edit; comments as they are \
                      written. It searches in every workspace of the connection unless \
                      workspace_id names one, each result with its workspace_id.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<SearchAcross>,
    },
    Spec {
        name: "read_page",
        title: "Read a page",
        description: "A page's blocks as markdown, each block's id on a line of its own before \
                      it, `<!-- block <id> -->`, which edit_page names; the revision they are \
                      at, which edit_page takes as base; and for a row of a database, its \
                      properties with their values and etags, which update_row takes as \
                      expect. Images are `![name](url)` and other files \
                      `:::file [name](url)`, `:::video` or `:::audio`; a url \
                      /api/v1/files/{id} is a file kept on this server, which GET with the same \
                      token reads. Upload one with POST /api/v1/pages/{id}/files. A callout is \
                      a quote opening `> [!kind] Title`, a highlight `==text==`, and another \
                      page shown in this one `![[Title]]{page:<id>}`; written `![[Title]]` \
                      alone, unescaped, it shows the one page of that title you see, of the \
                      first 100 titles a write names. A database \
                      itself has no body: use get_database and query_database. With \
                      version_id, a version of the page from list_versions instead, read-only: \
                      its markdown, with no revision to edit from, for a connection that may \
                      edit the page.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<ReadPageArguments>,
    },
    Spec {
        name: "list_versions",
        title: "List a page's versions",
        description: "A page's history, latest first, a part at a time: pass `next` back as \
                      `after`. Each version is the page's content when the server saved it \
                      changed, with when, who changed it since the version before, and how many \
                      blocks they added, changed and removed. Read one with read_page and its \
                      version_id. Only a connection that may edit the page, as its owner may, \
                      sees its history: one that only views it is refused.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<VersionsArguments>,
    },
    Spec {
        name: "create_page",
        title: "Create a page",
        description: concat!(
            "A page under another page (parent_id), at the top of a teamspace (teamspace_id), \
             or among your private pages (private: true): name one. It starts with the blocks \
             of `markdown`, nested at most 32 levels deep. Answers with its markdown and block \
             ids. Rows of a database are made with create_row. A request holds at most 2 MiB: \
             add more content with edit_page appends. It goes in the workspace of the page or \
             teamspace named; for private: true,",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<CreatePageArguments>,
    },
    Spec {
        name: "edit_page",
        title: "Edit a page",
        description: "Changes a page's blocks, all operations or none, live: whoever has the page \
                      open sees it at once, and what they type meanwhile stays. Operations: \
                      append, insert_after a block, replace_range of sibling blocks (empty \
                      markdown removes them), find_replace of text within one line (once, unless \
                      all), replace_body (blocks that stay the same are kept, but that a \
                      `![[Title]]` alone may now embed the page of that title). Blocks are named \
                      by the ids read_page shows; markdown nests at most 32 levels deep. \
                      replace_range and replace_body need base, the revision read_page gave: \
                      people may edit the page meanwhile, and once it changed they are refused \
                      with edit_conflict, rather than remove what others added; read it again \
                      then. The answer holds the page's markdown with block ids once the edit \
                      was made, and its markdown_revision, the base of the next edit. merge, \
                      alone, merges a copy you edited: base is the markdown read_page gave, ids \
                      and all, and markdown your copy now; what you changed applies wherever \
                      others did not change the same block meanwhile, and never fails for their \
                      edits. A block both changed keeps theirs with yours right after it, and a \
                      comment thread flags it. The answer's markdown is then what your copy \
                      holds, the base of your next merge. A request holds at most 2 MiB: send \
                      large content in several appends.",
        offered: Offer::Every,
        writes: true,
        destructive: true,
        idempotent: false,
        schema: schema::<EditArguments>,
    },
    Spec {
        name: "move_page",
        title: "Move a page",
        description: "Moves a page, with the pages under it, under another page (parent_id), to \
                      the top of a teamspace (teamspace_id) or to your private pages (private: \
                      true), placed among its new siblings. Rows move within their database \
                      only.",
        offered: Offer::Every,
        writes: true,
        destructive: true,
        idempotent: true,
        schema: schema::<MoveArguments>,
    },
    Spec {
        name: "trash_page",
        title: "Trash a page",
        description: "Moves a page, with the pages under it, to the trash, where restore_page \
                      brings it back until the trash is emptied.",
        offered: Offer::Every,
        writes: true,
        destructive: true,
        idempotent: false,
        schema: schema::<PageArguments>,
    },
    Spec {
        name: "restore_page",
        title: "Restore a page",
        description: "Brings a page back from the trash, with the pages trashed with it, under \
                      its parent or, when that is in the trash too, at the top of its space.",
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<PageArguments>,
    },
    Spec {
        name: "get_database",
        title: "Get a database",
        description: "A database's page, its properties (the columns: each with its id, name, \
                      type and options) and its views (each with its filter, sorts and \
                      grouping).",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<DatabaseArguments>,
    },
    Spec {
        name: "query_database",
        title: "Query a database",
        description: "A database's rows, as a view has them or with a filter and sorts of your \
                      own, a part at a time: pass `next` back as `after` for the next part. \
                      Values come by property id; get_database names the properties. A filter \
                      is a condition {property, operator, value} or {\"and\": [...]} / \
                      {\"or\": [...]}; `value` may be `me` for a person property. etags: true \
                      gives each row its properties' etags, which update_row takes as expect.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<QueryArguments>,
    },
    Spec {
        name: "create_database",
        title: "Create a database",
        description: concat!(
            "A database under a page (parent_id), at the top of a teamspace (teamspace_id) or \
             among your private pages (private: true). Inline, it belongs to its parent page, \
             which shows it where a line `:::database <id>` stands in its markdown: embed: \
             true adds that line at the end, or edit_page puts it elsewhere. It starts with a \
             Name title, a Status with Not started, In progress and Done, a table view and a \
             board grouped by status. It goes in the workspace of the page or teamspace named; \
             for private: true,",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<CreateDatabaseArguments>,
    },
    Spec {
        name: "add_property",
        title: "Add a property",
        description: "Adds a property, a column, to a database: a type of title, text, \
                      number, select, multi_select, status, date, person, checkbox, url, \
                      unique_id, created_time or last_edited_time, as the databases reference \
                      lists them, with options for a select, multi-select or status. A board \
                      agents claim tasks on needs a person property, such as Assignee: \
                      claim_task names whoever claims a row there.",
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<AddPropertyArguments>,
    },
    Spec {
        name: "create_row",
        title: "Create a row",
        description: "Adds a row to a database with its values, by property id or name: the \
                      title property's is the row's title, options by name or id, people by \
                      member id. Its body is a page: edit it with edit_page.",
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<CreateRowArguments>,
    },
    Spec {
        name: "update_row",
        title: "Update a row",
        description: "Sets the values named, by property id or name, of a row named by row_id, \
                      or by database_id and its unique id such as NW-42; null clears one, and \
                      the others stay. expect names the etag each property should be at, as \
                      read_page gave it: if someone changed one since, nothing changes and the \
                      call is refused with property_conflict, listing each such property with \
                      its value and etag now in conflicts; with partial: true, the other values \
                      change and the answer lists those in conflicts.",
        offered: Offer::Every,
        writes: true,
        destructive: true,
        idempotent: true,
        schema: schema::<UpdateRowArguments>,
    },
    Spec {
        name: "claim_task",
        title: "Claim a task",
        description: "Takes a row nobody holds: names you in its database's first person \
                      property, or the one named, and moves it to the first status in \
                      progress, at once. Held already, it answers already_claimed with who \
                      holds it, and changes nothing. Name the row by row_id, or by database_id \
                      and its unique id such as NW-42.",
        offered: Offer::Every,
        writes: true,
        destructive: true,
        idempotent: false,
        schema: schema::<ClaimArguments>,
    },
    Spec {
        name: "list_comments",
        title: "List comments",
        description: "A page's threads of comments, oldest first, a part at a time, each with \
                      its first comment and its latest replies, their markdown and authors, and \
                      comment_count. An inline thread names the block its text is in \
                      (anchor.block_id) and the text it was made on (anchor.quote), or is \
                      detached once that text is gone. Resolved threads show unless \
                      include_resolved is false. Pass next back as after for the next part. \
                      With thread_id, lists that thread's comments instead, every one in \
                      order, a part at a time, after then naming a comment.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<ListCommentsArguments>,
    },
    Spec {
        name: "add_comment",
        title: "Add a comment",
        description: "Comments on a page: starts a thread on the whole page, or on the text of \
                      one block (block_id, as read_page names blocks), or replies in a thread \
                      (thread_id). The markdown is inline content alone, at most 10000 \
                      characters; mention someone as @[Name](user:<id>), with an id \
                      list_members gives, or a page as @[Title](page:<id>). Those it mentions \
                      who cannot see the page are told nothing, and come back in unnotified.",
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: false,
        schema: schema::<AddCommentArguments>,
    },
    Spec {
        name: "get_inbox",
        title: "Get the inbox",
        description: "Your notifications, in the workspace named or in every workspace of the \
                      connection, with invitations to workspaces for a connection with full \
                      access, newest first, a part at a time: mentions of you in pages and \
                      comments, replies in threads you are in, comments on pages you follow, \
                      and rows assigned to you, each with its page, the comment it is about \
                      and who did it. unread: true for the unread ones alone; pass next back \
                      as before for the next part. workspace_id names a workspace to keep \
                      to; on a connection to one, that one when absent.",
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<InboxArguments>,
    },
    Spec {
        name: "mark_read",
        title: "Mark notifications read",
        description: "Marks notifications of your inbox read, by their ids, or all of them \
                      (all: true); read: false marks the ones named unread again. Ids are \
                      marked all or none: one not found marks nothing. With all, workspace_id \
                      keeps to one workspace; every workspace of the connection when absent, \
                      on a connection to one, that one.",
        offered: Offer::Every,
        writes: true,
        destructive: false,
        idempotent: true,
        schema: schema::<MarkReadArguments>,
    },
    Spec {
        name: "list_pages",
        title: "List a workspace's pages",
        description: concat!(
            "Every page and database of the workspace this connection sees, flat, those in the \
             trash too (with trashed_at), a part at a time: pass `next` back as `after`. Each \
             has its place, title, updated_at and content_seq, which grows whenever its \
             content changes: compare each with what you hold, as updated_at does not move \
             with a trash, a restore or a move of a page above. With \
             changed_since, the `cursor` an earlier list_pages gave, only the pages changed \
             since; when complete is true it lists every page instead, as after a change to \
             what you may see. rows: true lists databases' rows too.",
            workspace_id_sentence!()
        ),
        offered: Offer::Every,
        writes: false,
        destructive: false,
        idempotent: true,
        schema: schema::<ListPagesArguments>,
    },
];

/// The tools the connection of `principal` is offered, in [`TOOLS`]' order.
pub(crate) fn list(principal: &Principal) -> Vec<Tool> {
    TOOLS
        .iter()
        .filter(|spec| spec.offered_to(principal))
        .map(Spec::tool)
        .collect()
}

pub(crate) fn find(name: &str) -> Option<&'static Spec> {
    TOOLS.iter().find(|spec| spec.name == name)
}

/// The arguments of a call, as their type reads them.
/// A tool's arguments, or `invalid_arguments` naming the field that does not fit, as
/// `teamspace_id` or `filter.and[0]`, and why.
fn arguments<T: DeserializeOwned>(arguments: JsonObject) -> Result<T, ToolError> {
    serde_path_to_error::deserialize(Json::Object(arguments)).map_err(|error| {
        let path = error.path().to_string();
        let why = error.into_inner();
        let message = if path == "." {
            format!("the arguments do not fit the tool's schema: {why}")
        } else {
            format!("the arguments do not fit the tool's schema: `{path}`: {why}")
        };
        ToolError::invalid("invalid_arguments", message)
    })
}

fn answer(value: impl serde::Serialize) -> Result<Json, ToolError> {
    serde_json::to_value(value).map_err(|error| ToolError {
        code: "internal",
        message: format!("the answer does not serialize: {error}"),
        expected: false,
        details: None,
    })
}

/// The workspace a tool acts in: the one named, which the connection must reach and its
/// identity be in, or the connection's one workspace when it has one. On a spanning
/// connection with none named, `workspace_required`. A workspace outside the reach answers
/// as one that is not there.
pub(crate) async fn workspace_of(
    s: &Services,
    principal: &Principal,
    named: Option<Uuid>,
) -> Result<Uuid, ToolError> {
    let id = match named {
        Some(id) => {
            s.workspaces.admits(principal, id).await.map_err(refused)?;
            id
        }
        None => match principal.single_workspace() {
            Some(id) => id,
            None => return Err(workspace_required(s, principal).await),
        },
    };
    tracing::Span::current().record("mcp.workspace_id", tracing::field::display(id));
    Ok(id)
}

/// The workspaces a reading tool covers: the one named, the connection's one workspace, or
/// every workspace the connection reaches and its identity is in, by name. More than
/// [`MAX_SPAN`] without one named is `workspace_required`.
pub(crate) async fn workspaces_of(
    s: &Services,
    principal: &Principal,
    named: Option<Uuid>,
) -> Result<Vec<Uuid>, ToolError> {
    if named.is_some() || principal.single_workspace().is_some() {
        return Ok(vec![workspace_of(s, principal, named).await?]);
    }
    let reached = reached(s, principal).await?;
    if reached.len() > MAX_SPAN {
        return Err(workspace_required(s, principal).await);
    }
    tracing::Span::current().record("mcp.workspaces", reached.len());
    Ok(reached.into_iter().map(|(id, _)| id).collect())
}

/// The workspaces the connection reaches and its identity is in, by name.
async fn reached(s: &Services, principal: &Principal) -> Result<Vec<(Uuid, String)>, ToolError> {
    Ok(s.workspaces
        .list_workspaces(principal)
        .await
        .map_err(refused)?
        .into_iter()
        .map(|(workspace, _)| (workspace.id, workspace.name))
        .collect())
}

/// The refusal of a call that needs a workspace named, with some of those to choose from.
pub(crate) async fn workspace_required(s: &Services, principal: &Principal) -> ToolError {
    let named: Vec<Json> = match reached(s, principal).await {
        Ok(reached) => reached
            .into_iter()
            .take(NAMED_SPAN)
            .map(|(id, name)| json!({"id": id, "name": name}))
            .collect(),
        Err(error) => return error,
    };
    ToolError {
        code: "workspace_required",
        message: "this connection works in several workspaces: name one with workspace_id, as \
                  list_workspaces gives them"
            .to_owned(),
        expected: true,
        details: Some(("workspaces", Json::Array(named))),
    }
}

/// Runs a tool for the principal.
pub(crate) async fn call(
    services: &Services,
    principal: &Principal,
    spec: &Spec,
    given: JsonObject,
) -> Result<Json, ToolError> {
    if spec.writes && !principal.can(Scope::Write) {
        return Err(ToolError::invalid(
            "insufficient_scope",
            format!(
                "{} changes the workspace, and this token lacks the write scope",
                spec.name
            ),
        ));
    }
    let s = services;
    match spec.name {
        "whoami" => {
            arguments::<NoArguments>(given)?;
            let identity = s.workspaces.identity(principal).await.map_err(refused)?;
            answer(WhoAmI::new(principal, identity))
        }
        "list_workspaces" => {
            arguments::<NoArguments>(given)?;
            let listed = s
                .workspaces
                .list_workspaces(principal)
                .await
                .map_err(refused)?;
            answer(WorkspaceList {
                workspaces: listed
                    .iter()
                    .map(|(workspace, role)| WorkspaceSummary::new(workspace, *role))
                    .collect(),
                can_create: s.workspaces.may_create_workspace(principal),
            })
        }
        "create_workspace" => {
            let CreateWorkspaceArguments {
                name,
                slug,
                icon,
                hue_override,
            } = arguments(given)?;
            let created = s
                .workspaces
                .create_workspace(
                    principal,
                    NewWorkspace {
                        name,
                        slug,
                        icon,
                        hue: hue_override,
                    },
                )
                .await
                .map_err(refused)?;
            answer(Workspace::from(created))
        }
        "list_members" => {
            let WorkspaceArguments { workspace_id } = arguments(given)?;
            let workspace_id = workspace_of(s, principal, workspace_id).await?;
            let members = s
                .workspaces
                .list_members(principal, workspace_id)
                .await
                .map_err(refused)?;
            answer(MemberList {
                members: members.into_iter().map(Member::from).collect(),
            })
        }
        "list_teamspaces" => {
            let WorkspaceArguments { workspace_id } = arguments(given)?;
            let workspace_id = workspace_of(s, principal, workspace_id).await?;
            let list = s
                .workspaces
                .list_teamspaces(principal, workspace_id)
                .await
                .map_err(refused)?;
            answer(TeamspaceList::from(list))
        }
        "get_page_tree" => tree(s, principal, arguments(given)?).await,
        "list_pages" => {
            let ListPagesArguments {
                workspace_id,
                changed_since,
                after,
                limit,
                rows,
            } = arguments(given)?;
            let workspace_id = workspace_of(s, principal, workspace_id).await?;
            let listing = s
                .pages
                .list_pages(
                    principal,
                    workspace_id,
                    ListingQuery {
                        changed_since: changed_since.as_deref(),
                        after: after.as_deref(),
                        limit: limit.map(i64::from),
                        rows,
                    },
                )
                .await
                .map_err(refused)?;
            answer(PageListing::from(listing))
        }
        "search" => search(s, principal, arguments(given)?).await,
        "read_page" => {
            let ReadPageArguments {
                page_id,
                version_id,
            } = arguments(given)?;
            match version_id {
                Some(version_id) => {
                    let content = s
                        .history
                        .version(principal, page_id, version_id)
                        .await
                        .map_err(refused)?;
                    answer(PageVersion::new(content)?)
                }
                None => answer(page_markdown(&s.sync, &s.databases, principal, page_id).await?),
            }
        }
        "list_versions" => {
            let VersionsArguments {
                page_id,
                after,
                limit,
            } = arguments(given)?;
            let list = s
                .history
                .versions(principal, page_id, after.as_deref(), limit)
                .await
                .map_err(refused)?;
            answer(VersionList::from(list))
        }
        "create_page" => create_page(s, principal, arguments(given)?).await,
        "edit_page" => {
            let EditArguments {
                page_id,
                operations,
                base,
            } = arguments(given)?;
            let edited = edit_page(&s.sync, &s.comments, principal, page_id, operations, base)
                .await
                .map_err(refused)?;
            answer(edited)
        }
        "move_page" => {
            let MoveArguments {
                page_id,
                parent_id,
                teamspace_id,
                private,
                placement,
            } = arguments(given)?;
            let to = location(parent_id, teamspace_id, private)?;
            let placement = placement.map(Into::into).unwrap_or_default();
            let moved = s
                .pages
                .move_page(principal, page_id, to, placement)
                .await
                .map_err(refused)?;
            answer(Page::from(moved))
        }
        "trash_page" => {
            let PageArguments { page_id } = arguments(given)?;
            let trashed = s
                .pages
                .trash_page(principal, page_id)
                .await
                .map_err(refused)?;
            answer(Page::from(trashed))
        }
        "restore_page" => {
            let PageArguments { page_id } = arguments(given)?;
            let restored = s
                .pages
                .restore_page(principal, page_id)
                .await
                .map_err(refused)?;
            answer(Page::from(restored))
        }
        "get_database" => {
            let DatabaseArguments { database_id } = arguments(given)?;
            let database = s
                .databases
                .database(principal, database_id)
                .await
                .map_err(refused)?;
            answer(Database::from(database))
        }
        "query_database" => query(s, principal, arguments(given)?).await,
        "create_database" => create_database(s, principal, arguments(given)?).await,
        "add_property" => {
            let AddPropertyArguments {
                database_id,
                name,
                kind,
                number_format,
                currency,
                prefix,
                options,
                placement,
            } = arguments(given)?;
            let new = AddProperty {
                name,
                kind,
                number_format,
                currency,
                prefix,
                options,
                placement,
            };
            let property = s
                .databases
                .add_property(principal, database_id, new.into())
                .await
                .map_err(refused)?;
            answer(Property::from(property))
        }
        "create_row" => {
            let CreateRowArguments {
                database_id,
                values,
                placement,
            } = arguments(given)?;
            let new = NewRow {
                values,
                placement: placement.map(Into::into).unwrap_or_default(),
                group: None,
            };
            let row = s
                .databases
                .create_row(principal, database_id, new)
                .await
                .map_err(refused)?;
            answer(Row::from(row))
        }
        "update_row" => {
            let UpdateRowArguments {
                row_id,
                database_id,
                unique_id,
                values,
                expect,
                partial,
            } = arguments(given)?;
            let row_id = row_named(s, principal, row_id, database_id, unique_id).await?;
            let expected = Expected {
                etags: expect.unwrap_or_default(),
                partial,
            };
            let updated = s
                .databases
                .update_row_expecting(principal, row_id, values, expected)
                .await
                .map_err(refused)?;
            answer(ChangedRow::from(updated))
        }
        "claim_task" => {
            let ClaimArguments {
                row_id,
                database_id,
                unique_id,
                person_property,
            } = arguments(given)?;
            let row_id = row_named(s, principal, row_id, database_id, unique_id).await?;
            let row = s
                .databases
                .claim_row(principal, row_id, person_property.as_deref())
                .await
                .map_err(refused)?;
            answer(Row::from(row))
        }
        "list_comments" => list_comments(s, principal, arguments(given)?).await,
        "add_comment" => add_comment(s, principal, arguments(given)?).await,
        "get_inbox" => {
            let InboxArguments {
                unread,
                before,
                limit,
                workspace_id,
            } = arguments(given)?;
            let query = InboxQuery {
                workspace_id: inbox_workspace(s, principal, workspace_id).await?,
                unread,
                archived: false,
                before,
                limit: limit.map(usize::from),
            };
            let page = s.inbox.inbox(principal, query).await.map_err(refused)?;
            answer(NotificationList::from(page))
        }
        "mark_read" => {
            let MarkReadArguments {
                notification_ids,
                all,
                read,
                workspace_id,
            } = arguments(given)?;
            let marked = if all {
                if !read {
                    return Err(ToolError::invalid(
                        "invalid_arguments",
                        "all marks every notification read: name the ones to mark unread",
                    ));
                }
                let workspace_id = inbox_workspace(s, principal, workspace_id).await?;
                s.inbox
                    .mark_all_read(principal, workspace_id)
                    .await
                    .map_err(refused)?
            } else {
                if notification_ids.is_empty() {
                    return Err(ToolError::invalid(
                        "invalid_arguments",
                        "name the notifications to mark, or all: true",
                    ));
                }
                if workspace_id.is_some() {
                    return Err(ToolError::invalid(
                        "invalid_arguments",
                        "workspace_id keeps all: true to one workspace; notifications named \
                         by id are each of their own",
                    ));
                }
                s.inbox
                    .mark_many(principal, &notification_ids, read)
                    .await
                    .map_err(refused)?
            };
            answer(Marked { marked })
        }
        other => Err(ToolError {
            code: "internal",
            message: format!("the tool {other} has no implementation"),
            expected: false,
            details: None,
        }),
    }
}

/// No arguments: an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WorkspaceArguments {
    /// The workspace, a UUID, as list_workspaces names it: needed on a connection to
    /// several; on a connection to one, that one when absent.
    #[serde(default)]
    workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateWorkspaceArguments {
    /// 1 to 100 characters.
    name: String,
    /// Lowercase letters, digits and dashes, unique on the server; made from the name when
    /// absent, with a short suffix when another workspace has it.
    #[serde(default)]
    slug: Option<String>,
    /// An emoji or up to 16 characters.
    #[serde(default)]
    icon: Option<String>,
    /// 0 to 359; the id's hue when absent.
    #[serde(default)]
    #[schemars(range(min = 0, max = 359))]
    hue_override: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PageArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadPageArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
    /// A version of the page to read instead, from list_versions.
    #[serde(default)]
    version_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VersionsArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
    /// The `next` of the part before.
    #[serde(default)]
    after: Option<String>,
    /// Versions in the part, 1 to 100; 100 when absent.
    #[serde(default)]
    #[schemars(range(min = 1, max = 100))]
    limit: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DatabaseArguments {
    /// The database's id, a UUID: its page's.
    database_id: Uuid,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TreeArguments {
    /// The teamspace whose pages to list; your private pages when absent.
    #[serde(default)]
    teamspace_id: Option<Uuid>,
    /// The workspace whose private pages to list, without a teamspace: needed on a
    /// connection to several; on a connection to one, that one when absent.
    #[serde(default)]
    workspace_id: Option<Uuid>,
    /// How many levels of pages to give, 1 to 10; 3 when absent. Pages at the last level
    /// still tell how many pages are under them.
    #[serde(default)]
    #[schemars(range(min = 1, max = 10))]
    depth: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListPagesArguments {
    /// The workspace whose pages to list.
    #[serde(default)]
    workspace_id: Option<Uuid>,
    /// The `cursor` an earlier list_pages gave: only the pages changed since it began. It
    /// counts for the same `rows` only: with the other, every page is listed.
    #[serde(default)]
    changed_since: Option<String>,
    /// The `next` of the part before; the listing goes on as it began.
    #[serde(default)]
    after: Option<String>,
    /// Pages in the part, 1 to 1000; 1000 when absent.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1000))]
    limit: Option<u16>,
    /// True to list databases' rows too.
    #[serde(default)]
    rows: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreatePageArguments {
    /// The page to put it under. Name this, teamspace_id, or private: true.
    #[serde(default)]
    parent_id: Option<Uuid>,
    /// The teamspace to put it at the top of.
    #[serde(default)]
    teamspace_id: Option<Uuid>,
    /// True to make it one of your private pages.
    #[serde(default)]
    private: bool,
    /// Where among its siblings: "first", "last", {"after": id} or {"before": id}; "last"
    /// when absent.
    #[serde(default)]
    placement: Option<Placement>,
    /// Up to 500 characters; empty shows as Untitled.
    #[serde(default)]
    title: String,
    /// An emoji or up to 16 characters.
    #[serde(default)]
    icon: Option<String>,
    /// Its content, as markdown.
    #[serde(default)]
    markdown: Option<String>,
    /// The workspace, for private: true on a connection to several; the parent's or the
    /// teamspace's when absent, or the connection's one workspace.
    #[serde(default)]
    workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
    /// Made in order, all or none: 1 to 50.
    operations: Vec<EditOperation>,
    /// The revision read_page, or the last edit_page, gave for the page the operations were
    /// made from. Needed by replace_range and replace_body, which are refused with
    /// edit_conflict once the page is at another revision.
    #[serde(default)]
    base: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveArguments {
    /// The page to move, a UUID.
    page_id: Uuid,
    /// The page to move it under. Name this, teamspace_id, or private: true.
    #[serde(default)]
    parent_id: Option<Uuid>,
    /// The teamspace to move it to the top of.
    #[serde(default)]
    teamspace_id: Option<Uuid>,
    /// True to move it to the top of your private pages.
    #[serde(default)]
    private: bool,
    /// Where among its new siblings; "last" when absent.
    #[serde(default)]
    placement: Option<Placement>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct QueryArguments {
    /// The database's id, a UUID.
    database_id: Uuid,
    /// The view whose filter, sorts and grouping to use; every row, in manual order, when
    /// absent.
    #[serde(default)]
    view_id: Option<Uuid>,
    /// In place of the view's filter.
    #[serde(default)]
    filter: Option<Filter>,
    /// In place of the view's sorts.
    #[serde(default)]
    sorts: Option<Vec<Sort>>,
    /// Rows in the part, 1 to 1000; 100 when absent.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1000))]
    limit: Option<usize>,
    /// The `next` of the part before.
    #[serde(default)]
    after: Option<String>,
    /// Your UTC offset in minutes, which `today` is told at; 0 when absent.
    #[serde(default)]
    utc_offset_minutes: Option<i16>,
    /// True to have each row with its properties' etags, which update_row takes as expect.
    #[serde(default)]
    etags: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateDatabaseArguments {
    /// The page to put it under. Name this, teamspace_id, or private: true.
    #[serde(default)]
    parent_id: Option<Uuid>,
    /// The teamspace to put it at the top of.
    #[serde(default)]
    teamspace_id: Option<Uuid>,
    /// True to make it one of your private pages.
    #[serde(default)]
    private: bool,
    /// Embedded in the page it goes under, which parent_id names: the page shows it where a
    /// block `:::database <id>` stands in its markdown.
    #[serde(default)]
    inline: bool,
    /// With inline, also adds that block at the end of the parent page. Leave it out to
    /// place the block yourself with edit_page.
    #[serde(default)]
    embed: bool,
    /// Where among its siblings; "last" when absent.
    #[serde(default)]
    placement: Option<Placement>,
    /// Up to 500 characters.
    #[serde(default)]
    title: String,
    /// An emoji or up to 16 characters.
    #[serde(default)]
    icon: Option<String>,
    /// The workspace, for private: true on a connection to several; the parent's or the
    /// teamspace's when absent, or the connection's one workspace.
    #[serde(default)]
    workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddPropertyArguments {
    /// The database's id, a UUID.
    database_id: Uuid,
    /// 1 to 100 characters, unique in the database, ignoring case.
    name: String,
    /// What it holds.
    #[serde(rename = "type")]
    kind: PropertyKind,
    /// For a number: plain when absent.
    #[serde(default)]
    number_format: Option<NumberFormat>,
    /// For a number in the currency format, such as EUR.
    #[serde(default)]
    currency: Option<String>,
    /// For a unique id: 1 to 10 letters and digits, starting with a letter.
    #[serde(default)]
    prefix: Option<String>,
    /// For a select, multi-select or status, at most 200; a status without them gets Not
    /// started, In progress and Done.
    #[serde(default)]
    options: Option<Vec<OptionChange>>,
    /// Among the properties; "last" when absent.
    #[serde(default)]
    placement: Option<Placement>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateRowArguments {
    /// The database's id, a UUID.
    database_id: Uuid,
    /// Values by property id or name: a title, text or URL as a string, a number as a
    /// number, a select or status by option name or id, a multi-select as a list of them, a
    /// date as {"start": "2026-11-22", "end": ...}, a person as a list of member ids, a
    /// checkbox as true.
    #[serde(default)]
    values: Map<String, Json>,
    /// Where among the rows; "last" when absent.
    #[serde(default)]
    placement: Option<Placement>,
}

/// The row a call names: by its id, or by its database and unique id.
async fn row_named(
    s: &Services,
    principal: &Principal,
    row_id: Option<Uuid>,
    database_id: Option<Uuid>,
    unique_id: Option<String>,
) -> Result<Uuid, ToolError> {
    match (row_id, database_id, unique_id) {
        (Some(row_id), None, None) => Ok(row_id),
        (None, Some(database_id), Some(unique_id)) => Ok(s
            .databases
            .row_by_unique_id(principal, database_id, &unique_id)
            .await
            .map_err(refused)?
            .id),
        _ => Err(ToolError::invalid(
            "invalid_arguments",
            "name the row by row_id, or by database_id and unique_id",
        )),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateRowArguments {
    /// The row's id, a UUID: its page's. Or name database_id and unique_id.
    #[serde(default)]
    row_id: Option<Uuid>,
    /// With unique_id: the database the row is in.
    #[serde(default)]
    database_id: Option<Uuid>,
    /// With database_id: the row's unique id, such as NW-42, or its number alone.
    #[serde(default)]
    unique_id: Option<String>,
    /// The values to set, by property id or name, as create_row takes them; null clears
    /// one.
    values: Map<String, Json>,
    /// The etag each property should be at, by property id or name, as read_page or
    /// query_database with etags gave it: a property at another etag changed since, and is
    /// not changed.
    #[serde(default)]
    expect: Option<BTreeMap<String, String>>,
    /// When a property is not at the etag expect names: true to change the others' values
    /// and list it in the answer's conflicts; false or absent to change nothing.
    #[serde(default)]
    partial: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ClaimArguments {
    /// The row's id, a UUID: its page's. Or name database_id and unique_id.
    #[serde(default)]
    row_id: Option<Uuid>,
    /// With unique_id: the database the row is in.
    #[serde(default)]
    database_id: Option<Uuid>,
    /// With database_id: the row's unique id, such as NW-42, or its number alone.
    #[serde(default)]
    unique_id: Option<String>,
    /// The person property to name you in, by id or name; the database's first when
    /// absent.
    #[serde(default)]
    person_property: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListCommentsArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
    /// False to leave resolved threads out; true when absent.
    #[serde(default = "yes")]
    include_resolved: bool,
    /// To list one thread's comments, every one in order: its id, as list_comments gives
    /// it.
    #[serde(default)]
    thread_id: Option<Uuid>,
    /// The next of the part before: a thread's id, or with thread_id a comment's.
    #[serde(default)]
    after: Option<Uuid>,
    /// Threads in the part, or with thread_id comments, 1 to 100; 50 when absent.
    #[serde(default)]
    #[schemars(range(min = 1, max = 100))]
    limit: Option<u8>,
}

async fn list_comments(
    s: &Services,
    principal: &Principal,
    given: ListCommentsArguments,
) -> Result<Json, ToolError> {
    let ListCommentsArguments {
        page_id,
        include_resolved,
        thread_id,
        after,
        limit,
    } = given;
    let limit = limit.map(usize::from);
    let Some(thread_id) = thread_id else {
        let query = ThreadQuery {
            resolved: (!include_resolved).then_some(false),
            after,
            limit,
        };
        let list = s
            .comments
            .threads(principal, page_id, query)
            .await
            .map_err(refused)?;
        return answer(ThreadList::from(list));
    };
    on_page(s, principal, page_id, thread_id).await?;
    let part = s
        .comments
        .comments(principal, thread_id, after, limit)
        .await
        .map_err(refused)?;
    answer(CommentList::from(part))
}

/// Refuses a thread that is not on the page named, as not found.
async fn on_page(
    s: &Services,
    principal: &Principal,
    page_id: Uuid,
    thread_id: Uuid,
) -> Result<(), ToolError> {
    let (thread, _) = s
        .comments
        .thread(principal, thread_id)
        .await
        .map_err(refused)?;
    if thread.thread.page_id != page_id {
        return Err(ToolError::invalid(
            "not_found",
            "the page has no such thread",
        ));
    }
    Ok(())
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddCommentArguments {
    /// The page's id, a UUID.
    page_id: Uuid,
    /// The comment: markdown limited to inline content, at most 10000 characters.
    markdown: String,
    /// To start a thread on one block's text: its id, as read_page names it.
    #[serde(default)]
    block_id: Option<String>,
    /// To reply in a thread of the page: its id, as list_comments gives it.
    #[serde(default)]
    thread_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InboxArguments {
    /// True for the unread notifications alone.
    #[serde(default)]
    unread: bool,
    /// The next of the part before.
    #[serde(default)]
    before: Option<Uuid>,
    /// Notifications in the part, 1 to 200; 50 when absent.
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    limit: Option<u8>,
    /// Only this workspace's; every workspace of the connection when absent, or the
    /// connection's one workspace.
    #[serde(default)]
    workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MarkReadArguments {
    /// The notifications to mark, by id.
    #[serde(default)]
    notification_ids: Vec<Uuid>,
    /// True to mark every notification of the inbox read.
    #[serde(default)]
    all: bool,
    /// False to mark the ones named unread again; true when absent.
    #[serde(default = "yes")]
    read: bool,
    /// With all: only this workspace's; every workspace of the connection when absent, or
    /// the connection's one workspace.
    #[serde(default)]
    workspace_id: Option<Uuid>,
}

/// The workspace an inbox keeps to: the one named, which the connection must reach, the
/// connection's one workspace, or none, for every workspace a spanning connection reaches.
async fn inbox_workspace(
    s: &Services,
    principal: &Principal,
    named: Option<Uuid>,
) -> Result<Option<Uuid>, ToolError> {
    if named.is_none() && principal.single_workspace().is_none() {
        return Ok(None);
    }
    Ok(Some(workspace_of(s, principal, named).await?))
}

/// A search: in the workspace named; on a connection to one, in that one; else in the
/// teamspace's when one is named, or across every workspace of the connection.
async fn search(
    s: &Services,
    principal: &Principal,
    given: SearchAcross,
) -> Result<Json, ToolError> {
    let (named, params) = given.split();
    let input = params.input()?;
    let results = if named.is_some() || principal.single_workspace().is_some() {
        let workspace_id = workspace_of(s, principal, named).await?;
        s.search
            .search(principal, workspace_id, input)
            .await
            .map_err(refused)?
    } else if let Some(teamspace_id) = input.teamspace_id {
        let workspace_id = s
            .workspaces
            .workspace_of_teamspace(principal, teamspace_id)
            .await
            .map_err(refused)?;
        s.search
            .search(principal, workspace_id, input)
            .await
            .map_err(refused)?
    } else {
        let workspace_ids = workspaces_of(s, principal, None).await?;
        s.search
            .search_across(principal, &workspace_ids, input)
            .await
            .map_err(refused)?
    };
    answer(SearchResults::from(results))
}

/// The workspace a new page or database goes in: the one named; the connection's one
/// workspace; else the parent page's or the teamspace's, or for a private one, none, which a
/// spanning connection must name.
async fn new_page_workspace(
    s: &Services,
    principal: &Principal,
    named: Option<Uuid>,
    parent_id: Option<Uuid>,
    teamspace_id: Option<Uuid>,
) -> Result<Uuid, ToolError> {
    if named.is_some() || principal.single_workspace().is_some() {
        return workspace_of(s, principal, named).await;
    }
    match (parent_id, teamspace_id) {
        (Some(parent_id), _) => s
            .pages
            .workspace_of_page(principal, parent_id)
            .await
            .map_err(refused),
        (None, Some(teamspace_id)) => s
            .workspaces
            .workspace_of_teamspace(principal, teamspace_id)
            .await
            .map_err(refused),
        (None, None) => workspace_of(s, principal, None).await,
    }
}

async fn add_comment(
    s: &Services,
    principal: &Principal,
    given: AddCommentArguments,
) -> Result<Json, ToolError> {
    let AddCommentArguments {
        page_id,
        markdown,
        block_id,
        thread_id,
    } = given;
    let posted = match (thread_id, block_id) {
        (Some(_), Some(_)) => {
            return Err(ToolError::invalid(
                "invalid_arguments",
                "name thread_id to reply, or block_id to start a thread on a block, not both",
            ));
        }
        (Some(thread_id), None) => {
            on_page(s, principal, page_id, thread_id).await?;
            s.comments
                .reply(principal, thread_id, &markdown)
                .await
                .map_err(refused)?
        }
        (None, block_id) => {
            let placing = block_id.map_or(Placing::Page, Placing::Block);
            s.comments
                .start_thread(principal, page_id, &markdown, placing)
                .await
                .map_err(refused)?
        }
    };
    answer(PostedComment::from(posted))
}

async fn create_page(
    s: &Services,
    principal: &Principal,
    given: CreatePageArguments,
) -> Result<Json, ToolError> {
    let at = location(given.parent_id, given.teamspace_id, given.private)?;
    let markdown = given.markdown.as_deref().map(read_markdown).transpose()?;
    let workspace_id = new_page_workspace(
        s,
        principal,
        given.workspace_id,
        given.parent_id,
        given.teamspace_id,
    )
    .await?;
    let content = match markdown {
        Some((document, embeds)) => s
            .sync
            .new_page_content(principal, workspace_id, at, document, &embeds)
            .await
            .map_err(refused)?,
        None => None,
    };
    let new = NewPage {
        title: given.title,
        icon: given.icon,
        cover: None,
        style: PageStyle::default(),
        content,
    };
    let placement = given.placement.map(Into::into).unwrap_or_default();
    let created = s
        .pages
        .create_page(principal, workspace_id, at, placement, new)
        .await
        .map_err(refused)?;
    answer(page_markdown(&s.sync, &s.databases, principal, created.page.id).await?)
}

async fn create_database(
    s: &Services,
    principal: &Principal,
    given: CreateDatabaseArguments,
) -> Result<Json, ToolError> {
    let at = location(given.parent_id, given.teamspace_id, given.private)?;
    let placement = given.placement.map(Into::into).unwrap_or_default();
    let embed = embedding(given.embed, given.inline, given.parent_id)?;
    let workspace_id = new_page_workspace(
        s,
        principal,
        given.workspace_id,
        given.parent_id,
        given.teamspace_id,
    )
    .await?;
    let created = s
        .databases
        .create_database(
            principal,
            workspace_id,
            at,
            placement,
            NewDatabase {
                title: given.title,
                icon: given.icon,
                inline: given.inline,
            },
        )
        .await
        .map_err(refused)?;
    if let Some(parent) = embed {
        embed_in(&s.sync, principal, parent, created.page.page.id).await?;
    }
    answer(Database::from(created))
}

async fn query(
    s: &Services,
    principal: &Principal,
    given: QueryArguments,
) -> Result<Json, ToolError> {
    let input = QueryInput {
        view_id: given.view_id,
        filter: given.filter.map(Into::into),
        sorts: given
            .sorts
            .map(|sorts| sorts.into_iter().map(Into::into).collect()),
        limit: given.limit,
        after: given.after,
        utc_offset_minutes: given.utc_offset_minutes,
        etags: given.etags,
    };
    let answered = s
        .databases
        .query(principal, given.database_id, input)
        .await
        .map_err(refused)?;
    answer(QueryAnswer::from(answered))
}

/// A page of a tree, with the pages under it to the depth asked.
#[derive(Debug, serde::Serialize)]
struct Node {
    #[serde(flatten)]
    page: TreePage,
    /// The pages under it; absent past the depth asked, when `child_count` still tells
    /// how many there are.
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Vec<Node>>,
}

async fn tree(
    s: &Services,
    principal: &Principal,
    given: TreeArguments,
) -> Result<Json, ToolError> {
    let depth = given.depth.unwrap_or(TREE_DEPTH);
    if !(1..=MAX_TREE_DEPTH).contains(&depth) {
        return Err(ToolError::invalid(
            "invalid_arguments",
            format!("a tree is 1 to {MAX_TREE_DEPTH} levels deep"),
        ));
    }
    // A teamspace's tree finds its workspace from the teamspace; one named besides must be
    // the teamspace's. The private pages are a workspace's, which a spanning connection
    // names.
    let private = match (given.teamspace_id, given.workspace_id) {
        (None, named) => Some(workspace_of(s, principal, named).await?),
        (Some(teamspace), Some(named)) => {
            let workspace_id = workspace_of(s, principal, Some(named)).await?;
            let its = s
                .workspaces
                .workspace_of_teamspace(principal, teamspace)
                .await
                .map_err(refused)?;
            if its != workspace_id {
                return Err(ToolError::invalid("not_found", "no such teamspace"));
            }
            None
        }
        (Some(_), None) => None,
    };
    let mut pages = Vec::new();
    let mut after: Option<String> = None;
    let mut truncated = false;
    loop {
        let part = match (given.teamspace_id, private) {
            (Some(teamspace), _) => {
                s.pages
                    .teamspace_tree(principal, teamspace, after.as_deref(), None)
                    .await
            }
            (None, Some(workspace_id)) => {
                s.pages
                    .private_tree(principal, workspace_id, after.as_deref(), None)
                    .await
            }
            (None, None) => return Err(ToolError::invalid("not_found", "no such workspace")),
        }
        .map_err(refused)?;
        pages.extend(part.pages.into_iter().map(TreePage::from));
        match part.next {
            Some(next) if pages.len() < MAX_TREE_PAGES => after = Some(next),
            Some(_) => {
                truncated = true;
                break;
            }
            None => break,
        }
    }
    answer(json!({
        "teamspace_id": given.teamspace_id,
        "private": given.teamspace_id.is_none(),
        "pages": nest(pages, depth),
        "truncated": truncated,
    }))
}

/// The pages of a tree, each before the pages under it, nested to `depth` levels.
fn nest(pages: Vec<TreePage>, depth: u8) -> Vec<Node> {
    // The level of each page: its parent's plus one, at the top when its parent is not
    // listed.
    let mut levels: HashMap<Uuid, u8> = HashMap::new();
    let mut children: HashMap<Option<Uuid>, Vec<TreePage>> = HashMap::new();
    for page in pages {
        let level = page
            .parent_id
            .and_then(|parent| levels.get(&parent))
            .map_or(1, |level| level.saturating_add(1));
        levels.insert(page.id, level);
        let parent = page.parent_id.filter(|_| level > 1);
        children.entry(parent).or_default().push(page);
    }
    fn build(
        parent: Option<Uuid>,
        level: u8,
        depth: u8,
        children: &mut HashMap<Option<Uuid>, Vec<TreePage>>,
    ) -> Vec<Node> {
        children
            .remove(&parent)
            .unwrap_or_default()
            .into_iter()
            .map(|page| {
                let id = page.id;
                let under = (level < depth).then(|| build(Some(id), level + 1, depth, children));
                Node {
                    page,
                    children: under,
                }
            })
            .collect()
    }
    build(None, 1, depth, &mut children)
}

#[cfg(test)]
mod tests;
