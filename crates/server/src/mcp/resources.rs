//! The MCP server's resources, named by `neon://` URIs:
//!
//! | URI | What it reads |
//! |---|---|
//! | `neon://page/{id}` | the page's blocks as markdown with their ids, then its page as JSON, with a row's properties |
//! | `neon://database/{id}` | the database's page, properties and views, as JSON |
//! | `neon://database/{id}/view/{view}` | the rows the view shows, as JSON, at most 1000 |
//! | `neon://me/tasks` | the rows assigned to the caller, as JSON, at most 100: in the connection's workspace, or in every workspace of a spanning one |
//! | `neon://me/inbox` | the caller's notifications, as JSON, the newest 50: in the connection's workspace, or in every workspace of a spanning one, with invitations for full access |
//! | `neon://workspace/{id}/tasks` | the rows assigned to the caller in one workspace the connection reaches |
//! | `neon://workspace/{id}/inbox` | the caller's notifications in one workspace the connection reaches |
//!
//! Listing gives `neon://me/tasks`, `neon://me/inbox`, the caller's favorites, the pages
//! changed last and each task, each once and bounded, in the connection's workspace or across
//! those of a spanning one. The templates of one workspace's tasks and inbox are listed to
//! spanning connections alone. Each resource can be subscribed to: see
//! [`watch`](super::watch).

use std::collections::HashSet;

use neon_app::databases::{MAX_PAGE, QueryInput};
use neon_app::notifications::InboxQuery;
use neon_domain::auth::Principal;
use neon_domain::pages::PageKind;
use rmcp::model::{Resource as Listed, ResourceContents, ResourceTemplate};
use serde_json::json;
use uuid::Uuid;

use super::Services;
use super::tools::{MAX_SPAN, ToolError, spans, workspace_of, workspaces_of};
use crate::http::content::page_markdown;
use crate::http::database_rows::{QueryAnswer, Task, TaskList};
use crate::http::databases::Database;
use crate::http::inbox::NotificationList;

const SCHEME: &str = "neon://";
const MARKDOWN: &str = "text/markdown";
const JSON: &str = "application/json";

/// How many of each kind of resource a list holds, at most.
const LISTED_FAVORITES: usize = 50;
const LISTED_RECENT: usize = 20;
const LISTED_TASKS: usize = 50;

/// What a resource URI names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Resource {
    Page(Uuid),
    Database(Uuid),
    View {
        database: Uuid,
        view: Uuid,
    },
    Tasks,
    Inbox,
    /// The caller's tasks in one workspace.
    WorkspaceTasks(Uuid),
    /// The caller's notifications in one workspace.
    WorkspaceInbox(Uuid),
}

impl Resource {
    /// What a URI names; one the server has no resource at is not found. A resource has one
    /// URI, its ids lowercase and hyphenated, which subscriptions are told of changes by: any
    /// other way of writing it is not found either.
    pub(crate) fn parse(uri: &str) -> Result<Self, ToolError> {
        let unknown = || ToolError::invalid("not_found", format!("there is no resource {uri}"));
        let path = uri.strip_prefix(SCHEME).ok_or_else(unknown)?;
        let parts: Vec<&str> = path.split('/').collect();
        let id = |text: &str| Uuid::try_parse(text).map_err(|_| unknown());
        let resource = match parts.as_slice() {
            ["page", page] => Self::Page(id(page)?),
            ["database", database] => Self::Database(id(database)?),
            ["database", database, "view", view] => Self::View {
                database: id(database)?,
                view: id(view)?,
            },
            ["me", "tasks"] => Self::Tasks,
            ["me", "inbox"] => Self::Inbox,
            ["workspace", workspace, "tasks"] => Self::WorkspaceTasks(id(workspace)?),
            ["workspace", workspace, "inbox"] => Self::WorkspaceInbox(id(workspace)?),
            _ => return Err(unknown()),
        };
        if resource.uri() != uri {
            return Err(unknown());
        }
        Ok(resource)
    }

    pub(crate) fn uri(&self) -> String {
        match self {
            Self::Page(id) => format!("{SCHEME}page/{id}"),
            Self::Database(id) => format!("{SCHEME}database/{id}"),
            Self::View { database, view } => format!("{SCHEME}database/{database}/view/{view}"),
            Self::Tasks => format!("{SCHEME}me/tasks"),
            Self::Inbox => format!("{SCHEME}me/inbox"),
            Self::WorkspaceTasks(id) => format!("{SCHEME}workspace/{id}/tasks"),
            Self::WorkspaceInbox(id) => format!("{SCHEME}workspace/{id}/inbox"),
        }
    }

    /// The resource of a page: a database's, or else the page's.
    fn of(id: Uuid, kind: PageKind) -> Self {
        match kind {
            PageKind::Database => Self::Database(id),
            PageKind::Page | PageKind::Row => Self::Page(id),
        }
    }

    fn mime_type(&self) -> &'static str {
        match self {
            Self::Page(_) => MARKDOWN,
            _ => JSON,
        }
    }
}

/// The templates the connection of `principal` is offered: the five of a connection to one
/// workspace, and those of one workspace's tasks and inbox for a spanning one.
pub(crate) fn templates(principal: &Principal) -> Vec<ResourceTemplate> {
    let mut templates = vec![
        ResourceTemplate::new("neon://page/{id}", "page")
            .with_title("A page")
            .with_description(
                "A page's blocks as markdown, each block's id on a line `<!-- block <id> -->` \
                 before it, then the page as JSON, with a row's properties.",
            )
            .with_mime_type(MARKDOWN),
        ResourceTemplate::new("neon://database/{id}", "database")
            .with_title("A database")
            .with_description("A database's page, properties and views, as JSON.")
            .with_mime_type(JSON),
        ResourceTemplate::new("neon://database/{id}/view/{view}", "view")
            .with_title("A view's rows")
            .with_description("The rows a view of a database shows, in its order, at most 1000.")
            .with_mime_type(JSON),
        ResourceTemplate::new("neon://me/tasks", "tasks")
            .with_title("My tasks")
            .with_description(
                "The rows of the workspace's databases whose person properties name you, the \
                 most recently changed first, at most 100.",
            )
            .with_mime_type(JSON),
        ResourceTemplate::new("neon://me/inbox", "inbox")
            .with_title("My inbox")
            .with_description(
                "Your notifications in the workspace, the newest first, at most 50: mentions, \
                 replies, comments on pages you follow and assignments, read or not.",
            )
            .with_mime_type(JSON),
    ];
    if spans(principal) {
        templates.extend([
            ResourceTemplate::new("neon://workspace/{id}/tasks", "workspace tasks")
                .with_title("My tasks in a workspace")
                .with_description(
                    "The rows of one workspace's databases whose person properties name you, \
                     the most recently changed first, at most 100. neon://me/tasks has them in \
                     every workspace of the connection.",
                )
                .with_mime_type(JSON),
            ResourceTemplate::new("neon://workspace/{id}/inbox", "workspace inbox")
                .with_title("My inbox in a workspace")
                .with_description(
                    "Your notifications in one workspace, the newest first, at most 50. \
                     neon://me/inbox has them in every workspace of the connection.",
                )
                .with_mime_type(JSON),
        ]);
    }
    templates
}

/// The workspaces the caller's tasks and inbox cover: the connection's one, or for a
/// spanning connection every one it reaches, at most [`MAX_SPAN`] of them for a list.
pub(crate) async fn covered(s: &Services, principal: &Principal) -> Result<Vec<Uuid>, ToolError> {
    match workspaces_of(s, principal, None).await {
        Err(refusal) if refusal.code == "workspace_required" => Ok(s
            .workspaces
            .list_workspaces(principal)
            .await
            .map_err(refused)?
            .into_iter()
            .take(MAX_SPAN)
            .map(|(workspace, _)| workspace.id)
            .collect()),
        other => other,
    }
}

/// The caller's tasks in the workspaces of `workspace_ids`.
async fn tasks_in(
    s: &Services,
    principal: &Principal,
    workspace_ids: &[Uuid],
) -> Result<Vec<neon_app::databases::Task>, ToolError> {
    match workspace_ids {
        [one] => s.databases.tasks(principal, *one).await,
        several => s.databases.tasks_across(principal, several).await,
    }
    .map_err(refused)
}

fn refused(error: impl Into<crate::http::ApiError>) -> ToolError {
    ToolError::from(error.into())
}

/// The resources to list for the caller: their tasks and inbox, favorites and the pages
/// changed last.
pub(crate) async fn list(s: &Services, principal: &Principal) -> Result<Vec<Listed>, ToolError> {
    let workspaces = covered(s, principal).await?;
    let mut seen = HashSet::new();
    let mut listed = Vec::new();
    let mut add = |resource: Resource, name: &str, description: String| {
        if seen.insert(resource) {
            let title = if name.is_empty() { "Untitled" } else { name };
            listed.push(
                Listed::new(resource.uri(), title)
                    .with_title(title)
                    .with_description(description)
                    .with_mime_type(resource.mime_type()),
            );
        }
    };
    add(
        Resource::Tasks,
        "My tasks",
        "The rows assigned to you.".to_owned(),
    );
    add(
        Resource::Inbox,
        "My inbox",
        "Your notifications: mentions, replies, comments and assignments.".to_owned(),
    );
    let favorites = s
        .pages
        .favorites(principal, principal.single_workspace())
        .await
        .map_err(refused)?;
    for view in favorites.into_iter().take(LISTED_FAVORITES) {
        let page = view.page;
        add(
            Resource::of(page.id, page.kind),
            &page.title,
            "One of your favorites.".to_owned(),
        );
    }
    let recent = match workspaces.as_slice() {
        [one] => s.pages.recent_pages(principal, *one, LISTED_RECENT).await,
        several => {
            s.pages
                .recent_pages_across(principal, several, LISTED_RECENT)
                .await
        }
    }
    .map_err(refused)?;
    for view in recent {
        let page = view.page;
        add(
            Resource::of(page.id, page.kind),
            &page.title,
            "Changed lately.".to_owned(),
        );
    }
    let tasks = tasks_in(s, principal, &workspaces).await?;
    for task in tasks.into_iter().take(LISTED_TASKS) {
        let status = task
            .status
            .map(|status| format!(", {}", status.name))
            .unwrap_or_default();
        add(
            Resource::Page(task.row.id),
            &task.row.title,
            format!("Assigned to you: {}{status}.", task.row.unique_id),
        );
    }
    Ok(listed)
}

/// What a resource holds, as the caller sees it.
pub(crate) async fn read(
    s: &Services,
    principal: &Principal,
    resource: &Resource,
) -> Result<Vec<ResourceContents>, ToolError> {
    let uri = resource.uri();
    let json = |value: serde_json::Value| {
        ResourceContents::text(value.to_string(), uri.clone()).with_mime_type(JSON)
    };
    Ok(match *resource {
        Resource::Page(id) => {
            let read = page_markdown(&s.sync, &s.databases, principal, id).await?;
            let about = json!({
                "page": read.page,
                "revision": read.revision,
                "properties": read.properties,
            });
            vec![
                ResourceContents::text(read.markdown, uri.clone()).with_mime_type(MARKDOWN),
                json(about),
            ]
        }
        Resource::Database(id) => {
            let database = s.databases.database(principal, id).await.map_err(refused)?;
            vec![json(json!(Database::from(database)))]
        }
        Resource::View { database, view } => {
            let input = QueryInput {
                view_id: Some(view),
                limit: Some(MAX_PAGE),
                ..QueryInput::default()
            };
            let rows = s
                .databases
                .query(principal, database, input)
                .await
                .map_err(refused)?;
            vec![json(json!(QueryAnswer::from(rows)))]
        }
        Resource::Tasks | Resource::WorkspaceTasks(_) => {
            vec![json(json!(tasks(s, principal, *resource).await?))]
        }
        Resource::Inbox | Resource::WorkspaceInbox(_) => {
            vec![json(json!(inbox(s, principal, *resource).await?))]
        }
    })
}

/// The caller's tasks, as a resource of them reads them: in the workspace it names, or in
/// those the connection covers, which listing and subscribing to it cover too.
pub(crate) async fn tasks(
    s: &Services,
    principal: &Principal,
    resource: Resource,
) -> Result<TaskList, ToolError> {
    let workspaces = match resource {
        Resource::WorkspaceTasks(id) => vec![workspace_of(s, principal, Some(id)).await?],
        _ => covered(s, principal).await?,
    };
    Ok(TaskList {
        tasks: tasks_in(s, principal, &workspaces)
            .await?
            .into_iter()
            .map(Task::from)
            .collect(),
    })
}

/// The caller's newest notifications, as a resource of them reads them: in the workspace it
/// names, the connection's one, or every workspace a spanning connection reaches.
pub(crate) async fn inbox(
    s: &Services,
    principal: &Principal,
    resource: Resource,
) -> Result<NotificationList, ToolError> {
    let workspace_id = match resource {
        Resource::WorkspaceInbox(id) => Some(workspace_of(s, principal, Some(id)).await?),
        _ if spans(principal) => None,
        _ => Some(workspace_of(s, principal, None).await?),
    };
    let query = InboxQuery {
        workspace_id,
        ..InboxQuery::default()
    };
    let page = s.inbox.inbox(principal, query).await.map_err(refused)?;
    Ok(NotificationList::from(page))
}

/// Whether the caller sees the resource now: not found otherwise, as if it were not there.
pub(crate) async fn check(
    s: &Services,
    principal: &Principal,
    resource: &Resource,
) -> Result<(), ToolError> {
    match *resource {
        Resource::Page(id) => {
            let view = s.pages.page(principal, id).await.map_err(refused)?;
            if view.page.kind == PageKind::Database {
                return Err(ToolError::invalid(
                    "invalid_input",
                    format!("this is a database: its resource is neon://database/{id}"),
                ));
            }
        }
        Resource::Database(id) => {
            s.databases.database(principal, id).await.map_err(refused)?;
        }
        Resource::View { database, view } => {
            let found = s
                .databases
                .database(principal, database)
                .await
                .map_err(refused)?;
            if !found.views.iter().any(|shown| shown.id == view) {
                return Err(ToolError::invalid("not_found", "no such view"));
            }
        }
        Resource::Tasks | Resource::Inbox => {
            // A spanning connection's covers what it reaches, which its token working says.
            if let Some(workspace_id) = principal.single_workspace() {
                s.workspaces
                    .admits(principal, workspace_id)
                    .await
                    .map_err(refused)?;
            }
        }
        Resource::WorkspaceTasks(workspace_id) | Resource::WorkspaceInbox(workspace_id) => {
            s.workspaces
                .admits(principal, workspace_id)
                .await
                .map_err(refused)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_name_their_resources_and_back() {
        let page = Uuid::from_u128(1);
        let view = Uuid::from_u128(2);
        for resource in [
            Resource::Page(page),
            Resource::Database(page),
            Resource::View {
                database: page,
                view,
            },
            Resource::Tasks,
            Resource::Inbox,
            Resource::WorkspaceTasks(page),
            Resource::WorkspaceInbox(view),
        ] {
            assert_eq!(Resource::parse(&resource.uri()).ok(), Some(resource));
        }
        assert_eq!(Resource::Inbox.uri(), "neon://me/inbox");
        assert_eq!(
            Resource::WorkspaceTasks(page).uri(),
            "neon://workspace/00000000-0000-0000-0000-000000000001/tasks"
        );
        assert_eq!(
            Resource::Page(page).uri(),
            "neon://page/00000000-0000-0000-0000-000000000001"
        );
        for unknown in [
            "neon://page/",
            "neon://page/nope",
            "neon://pages/00000000-0000-0000-0000-000000000001",
            "neon://database/00000000-0000-0000-0000-000000000001/view",
            "neon://me/notes",
            "neon://workspace/00000000-0000-0000-0000-000000000001",
            "neon://workspace/00000000-0000-0000-0000-000000000001/pages",
            "neon://workspace/nope/tasks",
            "https://example.com/page/00000000-0000-0000-0000-000000000001",
            "",
            // The ids written another way than the resource's own URI has them.
            "neon://page/00000000-0000-0000-0000-00000000000A",
            "neon://page/00000000000000000000000000000001",
            "neon://page/{00000000-0000-0000-0000-000000000001}",
            "neon://page/urn:uuid:00000000-0000-0000-0000-000000000001",
            "neon://database/00000000-0000-0000-0000-000000000001/view/00000000-0000-0000-0000-00000000000B",
        ] {
            let error = Resource::parse(unknown).expect_err(unknown);
            assert_eq!(error.code, "not_found", "{unknown}");
        }
    }
}
