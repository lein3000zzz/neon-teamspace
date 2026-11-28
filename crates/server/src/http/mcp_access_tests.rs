//! MCP connections that span workspaces, and those that do not: a connection to one
//! workspace offered exactly what it was before, a spanning one its workspaces and with full
//! access making one, tools naming their workspace or finding it from the object they are
//! given, every object outside the grant answering as one that is not there, sessions bound
//! to their grant, narrowing dropping what a session no longer sees, and an inbox
//! subscription hearing only of what it shows, as far as the connection reaches now.

use std::sync::Arc;

use axum::Router;
use axum::http::{Method, StatusCode};
use neon_app::ratelimit::MemoryLimiter;
use rmcp::model::{CallToolRequestParams, ReadResourceRequestParams};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::time::sleep;

use super::agents_tests::agent;
use super::mcp_tests::{Client, code_of, eventually, finish, initialize, raw, text};
use super::oauth_tests::{REDIRECT, exchange, register, request, tokens, verifier};
use super::pages_tests::{create, general};
use super::sync_tests::Server;
use super::tests::{state, state_with_mcp};
use super::workspaces_tests::{Browser, id, team};
use super::*;

/// A workspace `by` makes: its id.
async fn workspace(by: &Browser<'_>, name: &str) -> String {
    let made = by.post("/api/v1/workspaces", json!({"name": name})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    id(&made)
}

/// Brings the account `who` is signed in as into `workspace`, as `by` invites them.
async fn bring_in(by: &Browser<'_>, workspace: &str, who: &Browser<'_>) {
    let email = who.get("/api/v1/account/me").await.body["email"]
        .as_str()
        .expect("an address")
        .to_owned();
    let sent = by
        .post(
            &format!("/api/v1/workspaces/{workspace}/invitations"),
            json!({"email": email, "role": "member"}),
        )
        .await;
    assert_eq!(sent.status, StatusCode::CREATED, "{}", sent.body);
    let accepted = who
        .post(
            &format!("/api/v1/account/invitations/{}/accept", id(&sent)),
            json!({}),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.body);
}

/// An MCP client `by` connects over OAuth acting as themselves, with `choice` as the consent
/// page sends it: its access token.
async fn connect_as_person(
    app: &Router,
    by: &Browser<'_>,
    choice: Value,
    scopes: &[&str],
) -> String {
    let client = register(app, &[REDIRECT]).await;
    let verifier = verifier('m');
    let asked = request(&client, &verifier, Some(&scopes.join(" ")));
    let mut body = json!({"request": asked, "scopes": scopes});
    for (key, value) in choice.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let approved = by.post("/api/v1/oauth/consent/approve", body).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let back = approved.body["redirect_to"].as_str().expect("an address");
    let code = url::Url::parse(back)
        .expect("an address")
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, code)| code.into_owned())
        .expect("a code");
    tokens(&client, &exchange(app, &client, &code, &verifier).await).access
}

/// The id of the account `by` is signed in as.
async fn account_of(by: &Browser<'_>) -> String {
    by.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

/// `by` invites the address `email` into `workspace`.
async fn invite(by: &Browser<'_>, workspace: &str, email: &str) {
    let sent = by
        .post(
            &format!("/api/v1/workspaces/{workspace}/invitations"),
            json!({"email": email, "role": "member"}),
        )
        .await;
    assert_eq!(sent.status, StatusCode::CREATED, "{}", sent.body);
}

/// `by` comments `markdown` on `page`.
async fn comment(by: &Browser<'_>, page: &str, markdown: &str) {
    let posted = by
        .post(
            &format!("/api/v1/pages/{page}/comments"),
            json!({"markdown": markdown}),
        )
        .await;
    assert_eq!(posted.status, StatusCode::CREATED, "{}", posted.body);
}

/// `by` adds a line to `page`.
async fn edit(by: &Browser<'_>, page: &str) {
    let edited = by
        .send(
            Method::PATCH,
            &format!("/api/v1/pages/{page}/markdown"),
            Some(json!({"operations": [{"op": "append", "markdown": "More"}]})),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
}

/// `by` narrows the one app they connected to `access`, as Connected apps sends it.
async fn narrow(by: &Browser<'_>, access: Value) {
    let grant = by.get("/api/v1/account/connected-apps").await.body["apps"][0]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let narrowed = by
        .send(
            Method::PUT,
            &format!("/api/v1/account/connected-apps/{grant}/access"),
            Some(access),
        )
        .await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);
}

/// A page titled `title` in the general teamspace of `workspace`, which `by` makes.
async fn page_in(by: &Browser<'_>, workspace: &str, title: &str) -> String {
    let general = general(by, workspace).await;
    create(by, workspace, json!({"teamspace_id": general}), title).await
}

/// The names of the tools the client is offered, in order.
async fn tool_names(client: &Client) -> Vec<String> {
    client
        .service
        .list_all_tools()
        .await
        .expect("listed")
        .into_iter()
        .map(|tool| tool.name.into_owned())
        .collect()
}

async fn template_uris(client: &Client) -> Vec<String> {
    client
        .service
        .list_all_resource_templates()
        .await
        .expect("listed")
        .into_iter()
        .map(|template| template.uri_template)
        .collect()
}

fn instructions(client: &Client) -> String {
    client
        .service
        .peer_info()
        .and_then(|info| info.instructions.clone())
        .expect("instructions")
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_one_workspace_connection_is_offered_what_it_was(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let ws = t.workspace.clone();
    workspace(&t.ada, "Ops").await;

    let token = connect_as_person(&app, &t.ada, json!({"workspace_id": ws}), &["read"]).await;
    let client = Client::connect(&server, &token).await.expect("connects");
    assert_eq!(
        tool_names(&client).await,
        crate::mcp::tests_support::ONE_WORKSPACE_TOOLS
    );
    assert_eq!(
        instructions(&client),
        crate::mcp::tests_support::INSTRUCTIONS
    );
    assert_eq!(
        template_uris(&client).await,
        [
            "neon://page/{id}",
            "neon://database/{id}",
            "neon://database/{id}/view/{view}",
            "neon://me/tasks",
            "neon://me/inbox",
        ]
    );
    // Its tools need no workspace named.
    let members = client.ok("list_members", json!({})).await;
    assert!(!members["members"].as_array().expect("a list").is_empty());
    let me = client.ok("whoami", json!({})).await;
    assert_eq!(me["workspace"]["id"], json!(ws));
    // A tool it is not offered answers as one that is not there.
    let unknown = client
        .service
        .call_tool(CallToolRequestParams::new("list_workspaces"))
        .await;
    assert!(unknown.is_err(), "{unknown:?}");
    let nothing = client
        .service
        .call_tool(CallToolRequestParams::new("no_such_tool"))
        .await;
    assert_eq!(
        format!("{unknown:?}").contains("there is no tool"),
        format!("{nothing:?}").contains("there is no tool")
    );
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_spanning_connection_lists_its_workspaces_and_full_access_makes_one(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    workspace(&t.ada, "Lab").await;

    let some = connect_as_person(&app, &t.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let client = Client::connect(&server, &some).await.expect("connects");
    let tools = tool_names(&client).await;
    assert_eq!(tools[..2], ["whoami", "list_workspaces"]);
    assert!(!tools.contains(&"create_workspace".to_owned()));
    assert!(
        instructions(&client)
            .starts_with("Neon Teamspace: the pages and databases of several workspaces"),
        "{}",
        instructions(&client)
    );
    assert!(!instructions(&client).contains("full access"));
    // A resource takes no workspace_id: the instructions name those that keep to one.
    assert!(
        instructions(&client).contains(
            "neon://me/tasks and neon://me/inbox cover every workspace, and \
             neon://workspace/{id}/tasks and neon://workspace/{id}/inbox keep to one."
        ),
        "{}",
        instructions(&client)
    );
    assert_eq!(template_uris(&client).await.len(), 7);
    let listed = client.ok("list_workspaces", json!({})).await;
    let mut names: Vec<&str> = listed["workspaces"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|workspace| workspace["name"].as_str().expect("a name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Design", "Ops"]);
    assert_eq!(listed["can_create"], false);
    // Owner of both, but a member as this connection, which has no admin scope.
    assert!(
        listed["workspaces"]
            .as_array()
            .expect("a list")
            .iter()
            .all(|workspace| workspace["role"] == "member")
    );
    let me = client.ok("whoami", json!({})).await;
    assert_eq!(me["workspace"], Value::Null);
    assert_eq!(me["access"]["level"], "workspaces");
    client.close().await;

    let full = connect_as_person(&app, &t.ada, json!({"access": "full"}), &["read", "write"]).await;
    let client = Client::connect(&server, &full).await.expect("connects");
    assert_eq!(
        tool_names(&client).await[..3],
        ["whoami", "list_workspaces", "create_workspace"]
    );
    assert!(instructions(&client).contains("This connection has full access"));
    let made = client
        .ok("create_workspace", json!({"name": "Made over MCP"}))
        .await;
    assert_eq!(made["role"], "owner");
    let listed = client.ok("list_workspaces", json!({})).await;
    assert!(
        listed["workspaces"]
            .as_array()
            .expect("a list")
            .iter()
            .any(|workspace| workspace["id"] == made["id"])
    );
    assert_eq!(listed["can_create"], true);
    // A page in the new workspace, which it names.
    let created = client
        .ok(
            "create_page",
            json!({"private": true, "title": "Hello", "workspace_id": made["id"]}),
        )
        .await;
    assert_eq!(created["page"]["workspace_id"], made["id"]);
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn workspace_required_names_the_workspaces_to_choose_from(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    let note = page_in(&t.ada, &b, "Runbook").await;

    let token = connect_as_person(
        &app,
        &t.ada,
        json!({"all_workspaces": true}),
        &["read", "write"],
    )
    .await;
    let client = Client::connect(&server, &token).await.expect("connects");
    for (tool, arguments) in [
        ("list_members", json!({})),
        ("list_teamspaces", json!({})),
        ("get_page_tree", json!({})),
        ("create_page", json!({"private": true, "title": "Where?"})),
    ] {
        let result = client.call(tool, arguments).await;
        assert_eq!(result.is_error, Some(true), "{tool}");
        let error = &result.structured_content.expect("content")["error"];
        assert_eq!(error["code"], "workspace_required", "{tool}");
        let mut named: Vec<&str> = error["workspaces"]
            .as_array()
            .expect("named")
            .iter()
            .map(|workspace| workspace["name"].as_str().expect("a name"))
            .collect();
        named.sort_unstable();
        assert_eq!(named, ["Design", "Ops"], "{tool}");
    }
    // Named, they work; given an object, they find its workspace.
    client.ok("list_members", json!({"workspace_id": b})).await;
    let tree = client.ok("get_page_tree", json!({"workspace_id": a})).await;
    assert_eq!(tree["private"], true);
    let under = client
        .ok("create_page", json!({"parent_id": note, "title": "Steps"}))
        .await;
    assert_eq!(under["page"]["workspace_id"], json!(b));
    let read = client.ok("read_page", json!({"page_id": note})).await;
    assert_eq!(read["page"]["id"], json!(note));
    // Reads across: search, the inbox, the tasks.
    let found = client.ok("search", json!({"query": "runbook"})).await;
    assert_eq!(found["results"].as_array().expect("results").len(), 1);
    client.ok("get_inbox", json!({})).await;
    let tasks = client.read("neon://me/tasks").await;
    let tasks: Value = serde_json::from_str(text(&tasks[0])).expect("JSON");
    assert!(tasks["tasks"].as_array().is_some());
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn every_object_outside_the_grant_answers_as_one_that_is_not_there(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    // Cy's, so that Cy can take Ada out of it.
    let b = workspace(&t.cy, "Ops").await;
    bring_in(&t.cy, &b, &t.ada).await;
    let c = workspace(&t.ada, "Lab").await;
    bring_in(&t.ada, &c, &t.cy).await;
    let page_a = page_in(&t.ada, &a, "In A").await;
    let page_b = page_in(&t.ada, &b, "In B").await;
    let page_c = page_in(&t.ada, &c, "Quarterly in C").await;
    let general_c = general(&t.ada, &c).await;
    let database_c = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{c}/databases"),
            json!({"teamspace_id": general_c, "title": "Tasks"}),
        )
        .await;
    assert_eq!(
        database_c.status,
        StatusCode::CREATED,
        "{}",
        database_c.body
    );
    let database_c = database_c.body["page"]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let row_c = t
        .ada
        .post(
            &format!("/api/v1/databases/{database_c}/rows"),
            json!({"values": {"Name": "Row in C"}}),
        )
        .await;
    assert_eq!(row_c.status, StatusCode::CREATED, "{}", row_c.body);
    let row_c = id(&row_c);
    let thread_c = t
        .ada
        .post(
            &format!("/api/v1/pages/{page_c}/comments"),
            json!({"markdown": "A thought"}),
        )
        .await;
    assert_eq!(thread_c.status, StatusCode::CREATED, "{}", thread_c.body);
    let thread_c = thread_c.body["thread"]["id"]
        .as_str()
        .or_else(|| thread_c.body["id"].as_str())
        .expect("a thread")
        .to_owned();
    // A notification of Ada's in A and one in C.
    let mention = format!("@[Ada](user:{}) look", account_of(&t.ada).await);
    comment(&t.cy, &page_a, &mention).await;
    comment(&t.cy, &page_c, &mention).await;
    let inbox = t.ada.get("/api/v1/inbox").await;
    let note_on = |page: &str| {
        inbox.body["notifications"]
            .as_array()
            .expect("notifications")
            .iter()
            .find(|note| note["page"]["id"] == page)
            .and_then(|note| note["id"].as_str())
            .unwrap_or_else(|| panic!("no notification on {page}: {}", inbox.body))
            .to_owned()
    };
    let (note_a, note_c) = (note_on(&page_a), note_on(&page_c));

    let token = connect_as_person(
        &app,
        &t.ada,
        json!({"workspace_ids": [a, b]}),
        &["read", "write"],
    )
    .await;
    let client = Client::connect(&server, &token).await.expect("connects");
    let missing = uuid::Uuid::now_v7().to_string();
    // Each call on C's object, and the same on an id nobody has: the same answer.
    let same = |of_c: Value, of_none: Value| (of_c, of_none);
    let cases: Vec<(&str, (Value, Value))> = vec![
        (
            "read_page",
            same(json!({"page_id": page_c}), json!({"page_id": missing})),
        ),
        (
            "list_versions",
            same(json!({"page_id": page_c}), json!({"page_id": missing})),
        ),
        (
            "edit_page",
            same(
                json!({"page_id": page_c, "operations": [{"op": "append", "markdown": "x"}]}),
                json!({"page_id": missing, "operations": [{"op": "append", "markdown": "x"}]}),
            ),
        ),
        (
            "trash_page",
            same(json!({"page_id": page_c}), json!({"page_id": missing})),
        ),
        (
            "restore_page",
            same(json!({"page_id": page_c}), json!({"page_id": missing})),
        ),
        (
            "get_database",
            same(
                json!({"database_id": database_c}),
                json!({"database_id": missing}),
            ),
        ),
        (
            "query_database",
            same(
                json!({"database_id": database_c}),
                json!({"database_id": missing}),
            ),
        ),
        (
            "add_property",
            same(
                json!({"database_id": database_c, "name": "X", "type": "text"}),
                json!({"database_id": missing, "name": "X", "type": "text"}),
            ),
        ),
        (
            "create_row",
            same(
                json!({"database_id": database_c}),
                json!({"database_id": missing}),
            ),
        ),
        (
            "update_row",
            same(
                json!({"row_id": row_c, "values": {"Name": "x"}}),
                json!({"row_id": missing, "values": {"Name": "x"}}),
            ),
        ),
        (
            "claim_task",
            same(json!({"row_id": row_c}), json!({"row_id": missing})),
        ),
        (
            "update_row",
            same(
                json!({"database_id": database_c, "unique_id": "1", "values": {"Name": "x"}}),
                json!({"database_id": missing, "unique_id": "1", "values": {"Name": "x"}}),
            ),
        ),
        (
            "claim_task",
            same(
                json!({"database_id": database_c, "unique_id": "1"}),
                json!({"database_id": missing, "unique_id": "1"}),
            ),
        ),
        (
            "mark_read",
            same(
                json!({"notification_ids": [note_a, note_c]}),
                json!({"notification_ids": [note_a, missing]}),
            ),
        ),
        (
            "list_comments",
            same(
                json!({"page_id": page_a, "thread_id": thread_c}),
                json!({"page_id": page_a, "thread_id": missing}),
            ),
        ),
        (
            "add_comment",
            same(
                json!({"page_id": page_c, "markdown": "x"}),
                json!({"page_id": missing, "markdown": "x"}),
            ),
        ),
        (
            "create_page",
            same(
                json!({"parent_id": page_c, "title": "x"}),
                json!({"parent_id": missing, "title": "x"}),
            ),
        ),
        (
            "create_page",
            same(
                json!({"teamspace_id": general_c, "title": "x"}),
                json!({"teamspace_id": missing, "title": "x"}),
            ),
        ),
        (
            "move_page",
            same(
                json!({"page_id": page_a, "teamspace_id": general_c}),
                json!({"page_id": page_a, "teamspace_id": missing}),
            ),
        ),
        (
            "move_page",
            same(
                json!({"page_id": page_a, "parent_id": page_c}),
                json!({"page_id": page_a, "parent_id": missing}),
            ),
        ),
        (
            "get_page_tree",
            same(
                json!({"teamspace_id": general_c}),
                json!({"teamspace_id": missing}),
            ),
        ),
    ];
    for (tool, (of_c, of_none)) in cases {
        let outside = client.refused(tool, of_c).await;
        let nowhere = client.refused(tool, of_none).await;
        assert_eq!(outside, nowhere, "{tool}");
        assert_eq!(outside.0, "not_found", "{tool}: {outside:?}");
    }
    // Under a page of B, which the grant reaches, a page of A is refused as a browser
    // session is: a page moves within its own workspace.
    let (code, message) = client
        .refused("move_page", json!({"page_id": page_a, "parent_id": page_b}))
        .await;
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("invalid_input", "a page moves within its workspace")
    );
    // A workspace named that is outside the grant, or that does not exist, answers the
    // same to every tool that takes one.
    for tool in [
        "list_members",
        "list_teamspaces",
        "get_page_tree",
        "search",
        "get_inbox",
    ] {
        let outside = client.refused(tool, json!({"workspace_id": c})).await;
        let nowhere = client.refused(tool, json!({"workspace_id": missing})).await;
        assert_eq!(outside, nowhere, "{tool}");
        assert_eq!(outside.0, "not_found", "{tool}");
    }
    for tool in ["create_page", "create_database"] {
        let arguments = |ws: &str| json!({"private": true, "title": "x", "workspace_id": ws});
        let outside = client.refused(tool, arguments(&c)).await;
        let nowhere = client.refused(tool, arguments(&missing)).await;
        assert_eq!(outside, nowhere, "{tool}");
        assert_eq!(outside.0, "not_found", "{tool}");
    }
    let marked = client
        .refused("mark_read", json!({"all": true, "workspace_id": c}))
        .await;
    assert_eq!(marked.0, "not_found");
    // Search across leaves C out, though it holds the best match.
    let found = client.ok("search", json!({"query": "quarterly"})).await;
    assert_eq!(found["results"], json!([]));
    // Resources of C are not there either.
    for uri in [
        format!("neon://page/{page_c}"),
        format!("neon://database/{database_c}"),
        format!("neon://workspace/{c}/tasks"),
        format!("neon://workspace/{c}/inbox"),
    ] {
        let read = client
            .service
            .read_resource(ReadResourceRequestParams::new(uri.clone()))
            .await;
        assert!(
            format!("{read:?}").contains("not found") || format!("{read:?}").contains("no such"),
            "{uri}: {read:?}"
        );
        assert!(client.try_subscribe(&uri).await.is_err(), "{uri}");
    }
    // REST answers the same for the same token.
    let rest = super::agents_tests::Bearer::new(&app, format!("Bearer {token}"));
    for uri in [
        format!("/api/v1/pages/{page_c}"),
        format!("/api/v1/workspaces/{c}/search?query=x"),
        format!("/api/v1/databases/{database_c}"),
    ] {
        assert_eq!(rest.get(&uri).await.status, StatusCode::NOT_FOUND, "{uri}");
    }
    // Nothing was written in C, nor A's page moved, nor its notification marked.
    let unchanged = t.ada.get(&format!("/api/v1/pages/{page_c}")).await;
    assert_eq!(unchanged.body["trashed_at"], Value::Null);
    let unmoved = t.ada.get(&format!("/api/v1/pages/{page_a}")).await;
    assert_eq!(unmoved.body["parent_id"], Value::Null, "{}", unmoved.body);
    assert_eq!(unmoved.body["workspace_id"], json!(a), "{}", unmoved.body);
    let inbox = t.ada.get("/api/v1/inbox").await;
    let unread = inbox.body["notifications"]
        .as_array()
        .expect("notifications")
        .iter()
        .find(|note| note["id"] == note_a)
        .expect("A's notification");
    assert_eq!(unread["read_at"], Value::Null, "{unread}");

    // Taken out of B, Ada's connection loses it at its next call, and keeps A.
    client.ok("read_page", json!({"page_id": page_b})).await;
    let removed =
        t.cy.send(
            Method::DELETE,
            &format!(
                "/api/v1/workspaces/{b}/members/{}",
                account_of(&t.ada).await
            ),
            None,
        )
        .await;
    assert!(removed.status.is_success(), "{}", removed.body);
    let left = client
        .refused("read_page", json!({"page_id": page_b}))
        .await;
    let nowhere = client
        .refused("read_page", json!({"page_id": missing}))
        .await;
    assert_eq!(left, nowhere);
    assert_eq!(left.0, "not_found");
    client.ok("read_page", json!({"page_id": page_a})).await;
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_agent_s_connection_keeps_to_its_workspace(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    let page_b = page_in(&t.ada, &b, "In B").await;
    let scout = agent(&t.ada, &a, "Scout").await;
    let client_id = register(&app, &[REDIRECT]).await;
    let verifier = verifier('m');
    let asked = request(&client_id, &verifier, Some("read write"));
    let code = super::oauth_tests::code(&t.ada, &asked, &a, Some(&scout), &["read"]).await;
    let token = tokens(
        &client_id,
        &exchange(&app, &client_id, &code, &verifier).await,
    )
    .access;

    let client = Client::connect(&server, &token).await.expect("connects");
    assert_eq!(
        tool_names(&client).await,
        crate::mcp::tests_support::ONE_WORKSPACE_TOOLS
    );
    assert!(
        client
            .service
            .call_tool(CallToolRequestParams::new("list_workspaces"))
            .await
            .is_err()
    );
    let (code, _) = client
        .refused("read_page", json!({"page_id": page_b}))
        .await;
    assert_eq!(code, "not_found");
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_session_belongs_to_its_grant(pool: PgPool) {
    let web = WebConfig::new(
        Some(&url::Url::parse("https://neon.example.com").expect("a URL")),
        Vec::new(),
    );
    let state = state_with_mcp(
        pool,
        web,
        neon_app::sync::Limits::default(),
        Arc::new(MemoryLimiter::new()),
    )
    .await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    let first = connect_as_person(&app, &t.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let second = connect_as_person(&app, &t.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;

    let bearer = format!("Bearer {first}");
    let (status, headers, body) = raw(
        &app,
        Method::POST,
        &[("authorization", &bearer)],
        Some(initialize()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let session = headers["mcp-session-id"]
        .to_str()
        .expect("a session id")
        .to_owned();
    let other = format!("Bearer {second}");
    let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
    let (status, _, body) = raw(
        &app,
        Method::POST,
        &[("authorization", &other), ("mcp-session-id", &session)],
        Some(ping.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code_of(&body), "not_found");
    let (status, _, body) = raw(
        &app,
        Method::POST,
        &[("authorization", &bearer), ("mcp-session-id", &session)],
        Some(ping),
    )
    .await;
    assert_ne!(status, StatusCode::NOT_FOUND, "{body}");
    state.mcp.shutdown().await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn narrowing_drops_subscriptions_outside_and_keeps_the_session(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    let page_a = page_in(&t.ada, &a, "In A").await;
    let page_b = page_in(&t.ada, &b, "In B").await;
    let token = connect_as_person(&app, &t.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let client = Client::connect(&server, &token).await.expect("connects");
    client.subscribe(&format!("neon://page/{page_a}")).await;
    client.subscribe(&format!("neon://page/{page_b}")).await;
    assert_eq!(state.mcp.subscription_count(), 2);

    let grant = t.ada.get("/api/v1/account/connected-apps").await.body["apps"][0]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let narrowed = t
        .ada
        .send(
            Method::PUT,
            &format!("/api/v1/account/connected-apps/{grant}/access"),
            Some(json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read"]})),
        )
        .await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);

    eventually("the subscription outside to drop", || async {
        state.mcp.subscription_count() == 1
    })
    .await;
    assert_eq!(state.mcp.session_count(), 1, "the session stays");
    client.ok("read_page", json!({"page_id": page_a})).await;
    let (code, _) = client
        .refused("read_page", json!({"page_id": page_b}))
        .await;
    assert_eq!(code, "not_found");
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_inbox_subscription_hears_only_of_changes_it_shows(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    bring_in(&t.ada, &b, &t.cy).await;
    let ada = t.ada.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let page_a = page_in(&t.ada, &a, "Plan").await;
    let token = connect_as_person(&app, &t.ada, json!({"workspace_id": a}), &["read"]).await;
    let mut client = Client::connect(&server, &token).await.expect("connects");
    client.subscribe("neon://me/inbox").await;
    client.subscribe(&format!("neon://page/{page_a}")).await;

    // Cy mentions Ada in B: her inbox changes, in a workspace this connection does not see.
    let page_b = page_in(&t.ada, &b, "Elsewhere").await;
    let mention = format!("@[Ada](user:{ada}) look");
    let posted =
        t.cy.post(
            &format!("/api/v1/pages/{page_b}/comments"),
            json!({"markdown": mention}),
        )
        .await;
    assert_eq!(posted.status, StatusCode::CREATED, "{}", posted.body);
    sleep(std::time::Duration::from_millis(200)).await;
    // The next it hears of is the page it sees changing.
    let edited = t
        .ada
        .send(
            Method::PATCH,
            &format!("/api/v1/pages/{page_a}/markdown"),
            Some(json!({"operations": [{"op": "append", "markdown": "More"}]})),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    assert_eq!(client.updated().await, format!("neon://page/{page_a}"));

    // In A, it hears.
    let posted =
        t.cy.post(
            &format!("/api/v1/pages/{page_a}/comments"),
            json!({"markdown": mention}),
        )
        .await;
    assert_eq!(posted.status, StatusCode::CREATED, "{}", posted.body);
    let mut heard = client.updated().await;
    if heard != "neon://me/inbox" {
        heard = client.updated().await;
    }
    assert_eq!(heard, "neon://me/inbox");
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_narrowed_inbox_subscription_hears_no_more_of_the_workspaces_it_lost(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let b = workspace(&t.ada, "Ops").await;
    bring_in(&t.ada, &b, &t.cy).await;
    let mention = format!("@[Ada](user:{}) look", account_of(&t.ada).await);
    let page_a = page_in(&t.ada, &a, "Plan").await;
    let page_b = page_in(&t.ada, &b, "Elsewhere").await;
    let token = connect_as_person(&app, &t.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let mut client = Client::connect(&server, &token).await.expect("connects");
    client.subscribe("neon://me/inbox").await;
    client.subscribe(&format!("neon://page/{page_a}")).await;
    client.subscribe(&format!("neon://page/{page_b}")).await;

    narrow(
        &t.ada,
        json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read"]}),
    )
    .await;
    // The session looked again: what it subscribes to in B dropped, and what stays reads
    // as the connection reaches now.
    eventually("the subscription in B to drop", || async {
        state.mcp.subscription_count() == 2
    })
    .await;

    // Cy mentions Ada in B, which the connection no longer reaches: its inbox does not
    // change, and the next it hears of is the page in A.
    comment(&t.cy, &page_b, &mention).await;
    sleep(std::time::Duration::from_millis(200)).await;
    edit(&t.ada, &page_a).await;
    assert_eq!(client.updated().await, format!("neon://page/{page_a}"));

    // In A, it hears.
    comment(&t.cy, &page_a, &mention).await;
    let mut heard = client.updated().await;
    if heard != "neon://me/inbox" {
        heard = client.updated().await;
    }
    assert_eq!(heard, "neon://me/inbox");
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_inbox_subscription_narrowed_from_full_access_shows_no_more_invitations(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let a = t.workspace.clone();
    let email = t.ada.get("/api/v1/account/me").await.body["email"]
        .as_str()
        .expect("an address")
        .to_owned();
    let first = workspace(&t.cy, "Cy's").await;
    let second = workspace(&t.cy, "Cy's other").await;
    invite(&t.cy, &first, &email).await;
    let page_a = page_in(&t.ada, &a, "Plan").await;
    let token = connect_as_person(&app, &t.ada, json!({"access": "full"}), &["read"]).await;
    let mut client = Client::connect(&server, &token).await.expect("connects");
    let inbox = client.ok("get_inbox", json!({})).await;
    assert_eq!(
        inbox["notifications"][0]["kind"], "invitation",
        "full access shows invitations: {inbox}"
    );
    client.subscribe("neon://me/inbox").await;
    client.subscribe(&format!("neon://page/{page_a}")).await;

    // Narrowed to every workspace, the connection sees no invitation any more: what its
    // inbox shows changed, and it is told.
    narrow(
        &t.ada,
        json!({"access": "workspaces", "all_workspaces": true, "scopes": ["read"]}),
    )
    .await;
    assert_eq!(client.updated().await, "neon://me/inbox");

    // A new invitation changes nothing it sees: the next it hears of is the page in A.
    invite(&t.cy, &second, &email).await;
    sleep(std::time::Duration::from_millis(200)).await;
    edit(&t.ada, &page_a).await;
    assert_eq!(client.updated().await, format!("neon://page/{page_a}"));
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn past_the_span_my_tasks_reads_the_workspaces_it_lists(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let ada = account_of(&t.ada).await;
    let (database, _) = super::webhooks_tests::tasks(&t.ada, &t.workspace).await;
    let task = t
        .ada
        .post(
            &format!("/api/v1/databases/{database}/rows"),
            json!({"values": {"Name": "Fix login", "Assignee": [ada]}}),
        )
        .await;
    assert_eq!(task.status, StatusCode::CREATED, "{}", task.body);
    let task = id(&task);
    // One more workspace than a read across them covers.
    for n in 0..crate::mcp::tests_support::MAX_SPAN {
        workspace(&t.ada, &format!("Space {n:03}")).await;
    }
    let token = connect_as_person(&app, &t.ada, json!({"all_workspaces": true}), &["read"]).await;
    let mut client = Client::connect(&server, &token).await.expect("connects");

    // A tool reading across them asks for one.
    let (code, _) = client.refused("search", json!({"query": "login"})).await;
    assert_eq!(code, "workspace_required");
    // The tasks resource is listed with its tasks, and reads as it is listed: in the first
    // workspaces it covers, Design among them.
    let listed: Vec<String> = client
        .service
        .list_all_resources()
        .await
        .expect("listed")
        .into_iter()
        .map(|resource| resource.uri.clone())
        .collect();
    assert_eq!(listed[0], "neon://me/tasks");
    assert!(
        listed.contains(&format!("neon://page/{task}")),
        "{listed:?}"
    );
    let read = client.read("neon://me/tasks").await;
    let tasks: Value = serde_json::from_str(text(&read[0])).expect("JSON");
    assert_eq!(tasks["tasks"][0]["row"]["id"], task.as_str(), "{tasks}");
    // Subscribed, it is told of a new task there, which it reads.
    client.subscribe("neon://me/tasks").await;
    let next = t
        .ada
        .post(
            &format!("/api/v1/databases/{database}/rows"),
            json!({"values": {"Name": "Fix logout", "Assignee": [ada]}}),
        )
        .await;
    assert_eq!(next.status, StatusCode::CREATED, "{}", next.body);
    assert_eq!(client.updated().await, "neon://me/tasks");
    client.close().await;
    finish(&state, server).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_wide_session_looks_again_at_changes_in_its_own_workspaces_alone(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let server = Server::start(app.clone()).await;
    let t = team(&state, &app).await;
    let page_a = page_in(&t.ada, &t.workspace, "Plan").await;
    let theirs = workspace(&t.cy, "Cy's").await;
    let page_theirs = page_in(&t.cy, &theirs, "Not Ada's").await;
    let token = connect_as_person(&app, &t.ada, json!({"access": "full"}), &["read"]).await;
    let client = Client::connect(&server, &token).await.expect("connects");
    client.ok("whoami", json!({})).await;
    let trash = async |by: &Browser<'_>, page: &str| {
        let trashed = by
            .post(&format!("/api/v1/pages/{page}/trash"), json!({}))
            .await;
        assert!(trashed.status.is_success(), "{}", trashed.body);
    };
    let before = state.mcp.session_looks();

    // A page trashed in a workspace Ada is not in, which full access reaches, concerns her
    // session not.
    trash(&t.cy, &page_theirs).await;
    sleep(std::time::Duration::from_millis(300)).await;
    // One trashed in hers does.
    trash(&t.ada, &page_a).await;
    eventually("the session to look again", || async {
        state.mcp.session_looks() > before
    })
    .await;
    sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(state.mcp.session_looks(), before + 1);
    client.close().await;
    finish(&state, server).await;
}
