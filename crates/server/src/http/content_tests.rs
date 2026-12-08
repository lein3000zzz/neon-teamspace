//! Pages' markdown with block ids and its edits, markdown nested too deep, claims of rows,
//! the tasks assigned to someone, the pages changed last, and whom a request acts as, over
//! HTTP.

use axum::http::{Method, StatusCode};
use neon_blocks::markdown::MAX_DEPTH;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::agents_tests::{Bearer, agent, agent_token};
use super::auth_tests::{Answer, user};
use super::databases_tests::{database, database_id, option, property};
use super::pages_tests::{general, guest};
use super::tests::state;
use super::workspaces_tests::{id, team};
use super::*;

/// The ids the lines naming blocks give, in order.
fn block_ids(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("<!-- block ")
                .and_then(|rest| rest.strip_suffix(" -->"))
                .map(str::to_owned)
        })
        .collect()
}

/// The markdown without the lines naming blocks.
fn text(markdown: &str) -> String {
    markdown
        .lines()
        .filter(|line| !line.trim().starts_with("<!-- block "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn markdown_of(answer: &Answer) -> &str {
    answer.body["markdown"]
        .as_str()
        .unwrap_or_else(|| panic!("no markdown: {}", answer.body))
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_copy_merges_into_the_page_as_it_is_now(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({
                "teamspace_id": general,
                "title": "Plan",
                "markdown": "# Goals\n\nShip it\n\nTest it\n\n---\n\n- one\n- two",
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let page = id(&created);
    let markdown = format!("/api/v1/pages/{page}/markdown");
    let read = t.ada.get(&markdown).await;
    let base = markdown_of(&read).to_owned();
    let ids = block_ids(&base);

    // Meanwhile Dee edits the page.
    for (find, replace) in [("Ship it", "Ship it today"), ("Test it", "Test it well")] {
        let typed = t
            .dee
            .send(
                Method::PATCH,
                &markdown,
                Some(json!({"operations": [{"op": "find_replace", "find": find, "replace": replace}]})),
            )
            .await;
        assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);
    }

    // Ada's copy, kept without ids: the heading edited, a paragraph Dee changed edited
    // another way, an item added.
    let copy = text(&base)
        .replace("# Goals", "# Our goals")
        .replace("Test it", "Test it twice")
        .replace("- two", "- two\n- three");
    let merge =
        |copy: String| json!({"operations": [{"op": "merge", "base": base, "markdown": copy}]});
    let merged = t
        .ada
        .send(Method::PATCH, &markdown, Some(merge(copy.clone())))
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    let result = &merged.body["results"][0];
    assert_eq!(result["changed"], json!([ids[0]]));
    assert_eq!(result["added"].as_array().map(Vec::len), Some(2));
    let conflict = &result["conflicts"][0];
    assert_eq!(conflict["kind"], "changed");
    assert_eq!(conflict["block_id"], ids[2]);
    assert!(conflict["copy_id"].is_string(), "{conflict}");
    let thread = conflict["thread_id"].as_str().expect("a thread").to_owned();

    // The answer is the page as the merge left it, the base of the next merge.
    let read = t.ada.get(&markdown).await;
    assert_eq!(merged.body["markdown"], read.body["markdown"]);
    assert_eq!(merged.body["revision"], read.body["revision"]);
    assert_eq!(
        text(markdown_of(&read)),
        "# Our goals\n\nShip it today\n\nTest it well\n\nTest it twice\n\n---\n\n- one\n- two\n- three"
    );
    assert_eq!(block_ids(markdown_of(&read))[0], ids[0], "edited in place");

    // The conflict is flagged on the page's block, by Ada.
    let threads = t.dee.get(&format!("/api/v1/pages/{page}/comments")).await;
    let flagged = &threads.body["threads"][0];
    assert_eq!(flagged["id"], thread.as_str());
    assert_eq!(flagged["anchor"]["block_id"], ids[2]);
    assert_eq!(
        flagged["comments"][0]["markdown"],
        "This block was changed here and in a synced copy at the same time. The synced \
         version is right below; keep one."
    );
    assert_eq!(flagged["comments"][0]["author"]["display_name"], "ada");

    // Sent again, as when its answer was lost, it changes nothing and flags nothing.
    let again = t
        .ada
        .send(Method::PATCH, &markdown, Some(merge(copy.clone())))
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert_eq!(again.body["revision"], read.body["revision"]);
    assert_eq!(again.body["results"][0]["conflicts"], json!([]));

    // A base from another page is refused, and nothing changes.
    let other = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Other", "markdown": "Nothing alike"}),
        )
        .await;
    let other_base = markdown_of(
        &t.ada
            .get(&format!("/api/v1/pages/{}/markdown", id(&other)))
            .await,
    )
    .to_owned();
    let before = t.ada.get(&markdown).await;
    let unrelated = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": other_base, "markdown": "Nothing alike, edited"}]})),
        )
        .await;
    assert_eq!(
        (unrelated.status, unrelated.code()),
        (StatusCode::CONFLICT, "base_unrelated"),
        "{}",
        unrelated.body
    );
    assert_eq!(
        t.ada.get(&markdown).await.body["revision"],
        before.body["revision"]
    );

    // A merge is an edit's only operation.
    let mixed = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [
                {"op": "merge", "base": base, "markdown": copy},
                {"op": "append", "markdown": "More"},
            ]})),
        )
        .await;
    assert_eq!(
        (mixed.status, mixed.code()),
        (StatusCode::BAD_REQUEST, "invalid_input"),
        "{}",
        mixed.body
    );
    // Its base and markdown hold at most so many blocks.
    let many = "- x\n".repeat(neon_blocks::edit::MAX_MERGE_BLOCKS + 1);
    let huge = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base, "markdown": many}]})),
        )
        .await;
    assert_eq!(
        (huge.status, huge.code()),
        (StatusCode::BAD_REQUEST, "invalid_input"),
        "{}",
        huge.body
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_base_whose_blocks_are_only_in_the_page_s_history_merges(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Plan", "markdown": "First\n\nSecond"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let page = id(&created);
    let markdown = format!("/api/v1/pages/{page}/markdown");
    let read = t.ada.get(&markdown).await;
    let base = markdown_of(&read).to_owned();
    // Every block replaced: none of the base's is in the page, nor its text, but the
    // version made as the page was created holds them.
    let rewritten = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": read.body["revision"], "operations": [{"op": "replace_body", "markdown": "Brand new"}]})),
        )
        .await;
    assert_eq!(rewritten.status, StatusCode::OK, "{}", rewritten.body);
    let merged = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base, "markdown": "First\n\nSecond, edited"}]})),
        )
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    let conflict = &merged.body["results"][0]["conflicts"][0];
    assert_eq!(conflict["kind"], "deleted_in_page");
    assert_eq!(
        text(markdown_of(&t.ada.get(&markdown).await)),
        "Brand new\n\nSecond, edited"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_copy_deleting_a_block_the_page_changed_flags_it_once_however_often_it_is_sent(
    pool: PgPool,
) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Plan", "markdown": "Keep\n\nShip it"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let page = id(&created);
    let markdown = format!("/api/v1/pages/{page}/markdown");
    let base = markdown_of(&t.ada.get(&markdown).await).to_owned();
    let ids = block_ids(&base);
    let typed = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "find_replace", "find": "Ship it", "replace": "Ship it today"}]})),
        )
        .await;
    assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);

    let merge = json!({"operations": [{"op": "merge", "base": base, "markdown": "Keep"}]});
    let mut flagged = Vec::new();
    for _ in 0..2 {
        let merged = t
            .ada
            .send(Method::PATCH, &markdown, Some(merge.clone()))
            .await;
        assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
        let conflict = &merged.body["results"][0]["conflicts"][0];
        assert_eq!(conflict["kind"], "deleted_in_copy");
        assert_eq!(conflict["block_id"], ids[1]);
        flagged.push(conflict["thread_id"].as_str().expect("a thread").to_owned());
    }
    assert_eq!(
        flagged[0], flagged[1],
        "the thread flagging it is its again"
    );
    let threads = t.dee.get(&format!("/api/v1/pages/{page}/comments")).await;
    assert_eq!(threads.body["threads"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        text(markdown_of(&t.ada.get(&markdown).await)),
        "Keep\n\nShip it today"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn markdown_names_each_block_and_edits_name_them_back(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;

    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({
                "teamspace_id": general,
                "title": "Plan",
                "markdown": "# Goals\n\nShip it\n\n- one\n- two",
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let page = id(&created);
    let markdown = format!("/api/v1/pages/{page}/markdown");

    let read = t.dee.get(&markdown).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(read.body["page"]["title"], "Plan");
    assert_eq!(read.body.get("properties"), None);
    let ids = block_ids(markdown_of(&read));
    assert_eq!(ids.len(), 4, "{}", markdown_of(&read));
    assert_eq!(
        text(markdown_of(&read)),
        "# Goals\n\nShip it\n\n- one\n- two"
    );

    let edited = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": read.body["revision"], "operations": [
                {"op": "insert_after", "block_id": ids[1], "markdown": "Then *more*"},
                {"op": "find_replace", "find": "Ship it", "replace": "Ship it soon"},
                {"op": "replace_range", "from": ids[2], "to": ids[3], "markdown": "- uno\n- dos"},
                {"op": "append", "markdown": "The end"},
            ]})),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    let results = edited.body["results"].as_array().expect("results");
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["added"].as_array().map(Vec::len), Some(1));
    assert_eq!(results[1]["replaced"], 1);
    assert_eq!(results[2]["removed"], 2);
    assert_eq!(results[2]["removed_ids"], json!([ids[2], ids[3]]));
    assert!(edited.body["revision"].is_string(), "{}", edited.body);
    let read = t.ada.get(&markdown).await;
    assert_eq!(
        text(markdown_of(&read)),
        "# Goals\n\nShip it soon\n\nThen *more*\n\n- uno\n- dos\n\nThe end"
    );
    // The answer holds the markdown and revision reading gives, the new blocks' ids in it.
    assert_eq!(edited.body["markdown"], read.body["markdown"]);
    assert_eq!(edited.body["markdown_revision"], read.body["revision"]);
    assert_eq!(edited.body["revision"], read.body["revision"]);
    let added = results[0]["added"][0].as_str().expect("an id");
    assert!(block_ids(markdown_of(&edited)).contains(&added.to_owned()));
    // Made off a base, the answer's markdown still shows what the page holds, and its
    // revision the base of the next edit.
    let appended = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "P.S."}]})),
        )
        .await;
    assert_eq!(appended.status, StatusCode::OK, "{}", appended.body);
    assert_eq!(appended.body["revision"], Value::Null);
    let now = t.ada.get(&markdown).await;
    assert_eq!(appended.body["markdown"], now.body["markdown"]);
    assert_eq!(appended.body["markdown_revision"], now.body["revision"]);
    let undone = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(
                json!({"base": appended.body["markdown_revision"], "operations": [
                    {"op": "replace_body", "markdown": markdown_of(&read)},
                ]}),
            ),
        )
        .await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    assert_eq!(undone.body["markdown_revision"], read.body["revision"]);

    // The whole body, sent back as read, changes nothing; with a block left out, that
    // block alone goes.
    let ids = block_ids(markdown_of(&read));
    let same = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": read.body["revision"], "operations": [
                {"op": "replace_body", "markdown": markdown_of(&read)},
            ]})),
        )
        .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.body);
    assert_eq!(same.body["results"][0]["removed"], 0);
    assert_eq!(same.body["results"][0]["added"], json!([]));
    assert_eq!(same.body["revision"], read.body["revision"]);
    // The answer's revision is the base of the next edit.
    let shorter = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": same.body["revision"], "operations": [
                {"op": "replace_body", "markdown": "# Goals\n\nShip it soon\n\nThe end"},
            ]})),
        )
        .await;
    assert_eq!(shorter.status, StatusCode::OK, "{}", shorter.body);
    assert_eq!(shorter.body["results"][0]["removed"], 3);
    let read = t.ada.get(&markdown).await;
    let kept = block_ids(markdown_of(&read));
    assert_eq!(kept, [ids[0].clone(), ids[1].clone(), ids[5].clone()]);

    // Replacing needs a base, and is refused once someone changed the page since it.
    let stale = read.body["revision"].clone();
    let unbased = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "replace_body", "markdown": "Gone"}]})),
        )
        .await;
    assert_eq!(
        (unbased.status, unbased.code()),
        (StatusCode::BAD_REQUEST, "base_required"),
        "{}",
        unbased.body
    );
    let added = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "Dee's line"}]})),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(added.body["revision"], Value::Null);
    let conflict = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": stale, "operations": [
                {"op": "replace_range", "from": ids[5], "markdown": "The very end"},
            ]})),
        )
        .await;
    assert_eq!(
        (conflict.status, conflict.code()),
        (StatusCode::CONFLICT, "edit_conflict"),
        "{}",
        conflict.body
    );
    let read = t.ada.get(&markdown).await;
    assert!(
        markdown_of(&read).contains("Dee's line"),
        "{}",
        markdown_of(&read)
    );

    // A refused operation names itself, and nothing changes.
    let refused = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [
                {"op": "append", "markdown": "Lost"},
                {"op": "insert_after", "block_id": "nope", "markdown": "x"},
            ]})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    assert_eq!(refused.code(), "edit_refused");
    assert_eq!(
        refused.body["error"]["message"],
        "edit 1: the page has no block nope; nothing was changed"
    );
    assert_eq!(
        t.ada
            .send(Method::PATCH, &markdown, Some(json!({"operations": []})))
            .await
            .code(),
        "invalid_input"
    );
    assert_eq!(
        t.ada
            .send(
                Method::PATCH,
                &markdown,
                Some(json!({"operations": [{"op": "shout"}]}))
            )
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert!(!markdown_of(&t.ada.get(&markdown).await).contains("Lost"));

    // A guest it is shared with to view reads it, and edits nothing; a token with the
    // read scope alone neither.
    user(&state, "gus@example.com").await;
    let gus = guest(&app, &t.ada, ws, "gus@example.com").await;
    let hidden = gus.get(&markdown).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let shared = t
        .ada
        .post(
            &format!("/api/v1/pages/{page}/shares"),
            json!({"user_id": gus.get("/api/v1/account/me").await.body["id"], "access": "can_view"}),
        )
        .await;
    assert_eq!(shared.status, StatusCode::CREATED, "{}", shared.body);
    assert_eq!(gus.get(&markdown).await.status, StatusCode::OK);
    let refused = gus
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "x"}]})),
        )
        .await;
    assert_eq!(refused.code(), "forbidden");
    let reader = Bearer::new(&app, t.dee.token(&["read"]).await);
    assert_eq!(reader.get(&markdown).await.status, StatusCode::OK);
    let refused = reader
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "x"}]})),
        )
        .await;
    assert_eq!(refused.code(), "insufficient_scope");

    // A database has no body of its own.
    let db = database_id(&database(&t.ada, ws).await);
    assert_eq!(
        t.ada
            .get(&format!("/api/v1/pages/{db}/markdown"))
            .await
            .code(),
        "invalid_input"
    );
    state.sync.shutdown().await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn rows_are_read_with_their_properties_claimed_and_changed_by_unique_id(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let mut db = database(&t.ada, ws).await;
    let db_id = database_id(&db);
    for property in [
        json!({"name": "Assignee", "type": "person"}),
        json!({"name": "Key", "type": "unique_id", "prefix": "NW"}),
    ] {
        let added = t
            .ada
            .post(&format!("/api/v1/databases/{db_id}/properties"), property)
            .await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
    }
    db = t.ada.get(&format!("/api/v1/databases/{db_id}")).await.body;
    let row = t
        .ada
        .post(
            &format!("/api/v1/databases/{db_id}/rows"),
            json!({"values": {"Name": "Fix login"}}),
        )
        .await;
    assert_eq!(row.status, StatusCode::CREATED, "{}", row.body);
    let row_id = id(&row);
    assert_eq!(row.body["unique_id"], "NW-1");

    let read = t.dee.get(&format!("/api/v1/pages/{row_id}/markdown")).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let properties = read.body["properties"].as_array().expect("properties");
    let named = |name: &str| {
        properties
            .iter()
            .find(|property| property["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {properties:?}"))
            .clone()
    };
    assert_eq!(named("Name")["text"], "Fix login");
    assert_eq!(named("Key")["text"], "NW-1");
    assert_eq!(named("Status")["value"], Value::Null);

    // Dee claims it by its unique id; Cy finds it held, by her.
    let claimed = t
        .dee
        .post(
            &format!("/api/v1/databases/{db_id}/rows/nw-1/claim"),
            json!({}),
        )
        .await;
    assert_eq!(claimed.status, StatusCode::OK, "{}", claimed.body);
    let dee_id = t.dee.get("/api/v1/account/me").await.body["id"].clone();
    assert_eq!(
        claimed.body["values"][property(&db, "Assignee")],
        json!([dee_id])
    );
    assert_eq!(
        claimed.body["values"][property(&db, "Status")],
        json!(option(&db, "Status", "In progress"))
    );
    let held =
        t.cy.post(&format!("/api/v1/rows/{row_id}/claim"), json!({}))
            .await;
    assert_eq!(held.status, StatusCode::CONFLICT, "{}", held.body);
    assert_eq!(held.code(), "already_claimed");
    assert_eq!(
        held.body["error"]["holders"],
        json!([{"id": dee_id, "name": "dee"}]),
        "{}",
        held.body
    );
    let message = held.body["error"]["message"].as_str().expect("a message");
    assert!(
        message.contains(dee_id.as_str().expect("an id")),
        "{message}"
    );
    let read = t.cy.get(&format!("/api/v1/pages/{row_id}/markdown")).await;
    let assignee = read.body["properties"]
        .as_array()
        .expect("properties")
        .iter()
        .find(|property| property["name"] == "Assignee")
        .cloned()
        .expect("an assignee");
    assert_eq!(assignee["text"], "dee");
    let named =
        t.cy.post(
            &format!("/api/v1/rows/{row_id}/claim?person_property=Status"),
            json!({}),
        )
        .await;
    assert_eq!(named.code(), "invalid_input");

    // By unique id, its values change too.
    let changed =
        t.cy.send(
            Method::PATCH,
            &format!("/api/v1/databases/{db_id}/rows/NW-1"),
            Some(json!({"values": {"Status": "Done"}})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    assert_eq!(
        changed.body["values"][property(&db, "Status")],
        json!(option(&db, "Status", "Done"))
    );
    assert_eq!(
        t.cy.send(
            Method::PATCH,
            &format!("/api/v1/databases/{db_id}/rows/NW-9"),
            Some(json!({"values": {"Status": "Done"}})),
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // Dee's tasks hold it, with its status.
    let tasks = t.dee.get(&format!("/api/v1/workspaces/{ws}/tasks")).await;
    assert_eq!(tasks.status, StatusCode::OK, "{}", tasks.body);
    assert_eq!(tasks.body["tasks"][0]["row"]["id"], row_id.as_str());
    assert_eq!(tasks.body["tasks"][0]["database_title"], "Tasks");
    assert_eq!(tasks.body["tasks"][0]["status"]["name"], "Done");
    assert_eq!(tasks.body["tasks"][0]["status"]["group"], "done");
    let none = t.cy.get(&format!("/api/v1/workspaces/{ws}/tasks")).await;
    assert_eq!(none.body["tasks"], json!([]));
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn recent_pages_and_whom_a_request_acts_as(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    for title in ["First", "Second"] {
        let made = t
            .ada
            .post(
                &format!("/api/v1/workspaces/{ws}/pages"),
                json!({"teamspace_id": general, "title": title}),
            )
            .await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    }
    let recent = t
        .dee
        .get(&format!("/api/v1/workspaces/{ws}/recent-pages?limit=1"))
        .await;
    assert_eq!(recent.status, StatusCode::OK, "{}", recent.body);
    assert_eq!(recent.body["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        t.dee
            .get(&format!("/api/v1/workspaces/{ws}/recent-pages?limit=0"))
            .await
            .code(),
        "invalid_input"
    );

    // A session acts as its person, everywhere.
    let me = t.dee.get("/api/v1/whoami").await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["identity"]["kind"], "human");
    assert_eq!(me.body["identity"]["display_name"], "dee");
    assert_eq!(me.body["credential"], "session");
    assert_eq!(me.body["workspace"], Value::Null);
    // Whatever the credential, the version of the markdown pages are read and written in.
    assert_eq!(me.body["markdown_dialect"], 2);
    assert_eq!(
        me.body["markdown_dialect"],
        neon_blocks::markdown::MARKDOWN_DIALECT
    );

    // A token bound to the workspace, as a member; an agent's, as the agent of its owner.
    let made = t
        .ada
        .post(
            "/api/v1/account/tokens",
            json!({"name": "bound", "scopes": ["read"], "workspace_id": ws}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    let bound = Bearer::new(
        &app,
        format!("Bearer {}", made.body["token"].as_str().expect("a token")),
    );
    let me = bound.get("/api/v1/whoami").await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["credential"], "token");
    assert_eq!(me.body["scopes"], json!(["read"]));
    assert_eq!(me.body["workspace"]["id"], ws.as_str());
    assert_eq!(me.body["workspace"]["name"], "Design");
    assert_eq!(me.body["workspace"]["role"], "member");

    let scout = agent(&t.cy, ws, "Scout").await;
    let token = agent_token(&t.cy, ws, &scout, &["read", "write"]).await;
    let me = Bearer::new(&app, token).get("/api/v1/whoami").await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["identity"]["kind"], "agent");
    assert_eq!(me.body["identity"]["display_name"], "Scout");
    assert_eq!(me.body["identity"]["owner"]["display_name"], "cy");
    assert_eq!(me.body["workspace"]["role"], "member");
    assert_eq!(me.body["scopes"], json!(["read", "write"]));
    assert_eq!(me.body["markdown_dialect"], 2);
}

/// A limiter that refuses every edit of pages' content.
struct RefusingEdits;

#[async_trait::async_trait]
impl neon_app::ratelimit::RateLimiter for RefusingEdits {
    async fn check(
        &self,
        bucket: neon_app::ratelimit::Bucket,
        _key: &str,
    ) -> Result<(), neon_app::ratelimit::Limited> {
        match bucket {
            neon_app::ratelimit::Bucket::PageEdit => Err(neon_app::ratelimit::Limited {
                retry_after: std::time::Duration::from_secs(5),
            }),
            _ => Ok(()),
        }
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn edits_past_their_rate_answer_429_with_retry_after(pool: PgPool) {
    let state = super::tests::state_with_mcp(
        pool,
        WebConfig::new(None, Vec::new()),
        neon_app::sync::Limits::default(),
        std::sync::Arc::new(RefusingEdits),
    )
    .await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let general = general(&t.ada, &t.workspace).await;
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{}/pages", t.workspace),
            json!({"teamspace_id": general, "title": "Plan", "markdown": "Ship"}),
        )
        .await;
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));

    let edited = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "More"}]})),
        )
        .await;
    assert_eq!(
        edited.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        edited.body
    );
    assert_eq!(edited.code(), "rate_limited");
    assert_eq!(edited.headers["retry-after"], "5");
    // Reading is not counted.
    let read = t.ada.get(&markdown).await;
    assert_eq!(text(markdown_of(&read)), "Ship");
    state.sync.shutdown().await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn markdown_nesting_deeper_than_blocks_may_is_refused_and_changes_nothing(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let deepest = format!("{}x", "> ".repeat(MAX_DEPTH));
    let deeper = format!("{}x", "> ".repeat(MAX_DEPTH + 1));

    // A new page takes markdown nested as deep as blocks may, and no deeper.
    let refused = t
        .ada
        .post(
            &pages,
            json!({"teamspace_id": general, "title": "Deep", "markdown": deeper}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    assert_eq!(refused.code(), "invalid_input");
    let made = t
        .ada
        .post(
            &pages,
            json!({"teamspace_id": general, "title": "Deep", "markdown": deepest}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&made));
    let before = markdown_of(&t.ada.get(&markdown).await).to_owned();

    // So does an edit: one part too deep refuses the whole edit, before anything changes.
    let refused = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [
                {"op": "append", "markdown": "Kept out"},
                {"op": "append", "markdown": deeper},
            ]})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
    assert_eq!(refused.code(), "invalid_input");
    assert_eq!(markdown_of(&t.ada.get(&markdown).await), before);
    state.sync.shutdown().await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_person_has_a_few_large_answers_on_their_way_at_once(pool: PgPool) {
    use tower::ServiceExt as _;

    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    // A page whose markdown is past what counts as large.
    let long = "word ".repeat(usize::try_from(answers::LARGE).expect("small") / 5 + 1);
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Long", "markdown": long}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));
    let ask = |cookie: &str| {
        let request = axum::http::Request::get(&markdown)
            .header(axum::http::header::COOKIE, cookie)
            .body(axum::body::Body::empty())
            .expect("a request");
        app.clone().oneshot(request)
    };

    // Ada's answers, none of them read: the next one is refused, Dee's is not.
    let mut unread = Vec::new();
    for _ in 0..answers::PER_CLIENT {
        let answer = ask(t.ada.cookie()).await.expect("answered");
        assert_eq!(answer.status(), StatusCode::OK);
        unread.push(answer);
    }
    let refused = ask(t.ada.cookie()).await.expect("answered");
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    let dees = ask(t.dee.cookie()).await.expect("answered");
    assert_eq!(dees.status(), StatusCode::OK);
    // Once one is gone, Ada may have another.
    unread.pop();
    let again = ask(t.ada.cookie()).await.expect("answered");
    assert_eq!(again.status(), StatusCode::OK);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_edit_refused_for_large_answers_on_their_way_was_not_made(pool: PgPool) {
    use axum::body::Body;
    use axum::http::Request;
    use axum::http::header::COOKIE;
    use tower::ServiceExt as _;

    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let paragraph = "word ".repeat(20);
    let large: Vec<String> = (0..3000).map(|n| format!("{n} {paragraph}")).collect();
    let created = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Large", "markdown": large.join("\n\n")}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));

    // Ada reads the large page eight times, and reads none of the answers yet.
    let mut unread = Vec::new();
    for _ in 0..crate::http::answers::PER_CLIENT {
        let answer = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&markdown)
                    .header(COOKIE, t.ada.cookie())
                    .body(Body::empty())
                    .expect("a request"),
            )
            .await
            .expect("answered");
        assert_eq!(answer.status(), StatusCode::OK);
        unread.push(answer);
    }

    // An edit, whose answer holds the large page, is refused before it is made.
    let edit = json!({"operations": [{"op": "append", "markdown": "Then more"}]});
    let refused = t
        .ada
        .send(Method::PATCH, &markdown, Some(edit.clone()))
        .await;
    assert_eq!(
        refused.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        refused.body
    );
    assert_eq!(refused.body["error"]["code"], "busy");
    assert!(refused.headers.contains_key("retry-after"));

    // Once one is read, it is made, once.
    drop(unread.pop());
    let edited = t.ada.send(Method::PATCH, &markdown, Some(edit)).await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    drop(unread);
    let read = t.ada.get(&markdown).await;
    assert_eq!(markdown_of(&read).matches("Then more").count(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_body_sent_back_unchanged_embeds_a_page_its_title_has_come_to_name(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let create = |title: &str, markdown: &str| json!({"teamspace_id": general, "title": title, "markdown": markdown});
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let created = t
        .ada
        .post(&pages, create("Notes", "Intro\n\n![[Roadmap]]"))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));
    let read = t.ada.get(&markdown).await;
    // No page has the title yet: it is the text it reads as, written as Obsidian has it.
    assert_eq!(text(markdown_of(&read)), "Intro\n\n![[Roadmap]]");
    let ids = block_ids(markdown_of(&read));

    let roadmap = id(&t.ada.post(&pages, create("Roadmap", "")).await);
    let sent = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": read.body["revision"], "operations": [
                {"op": "replace_body", "markdown": markdown_of(&read)},
            ]})),
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.body);
    // Sent back unchanged, every block stays but that paragraph, which embeds the page now.
    assert_eq!(sent.body["results"][0]["removed_ids"], json!([ids[1]]));
    let embed = format!("![[Roadmap]]{{page:{roadmap}}}");
    let read = t.ada.get(&markdown).await;
    assert_eq!(text(markdown_of(&read)), format!("Intro\n\n{embed}"));
    assert_eq!(block_ids(markdown_of(&read))[0], ids[0]);

    // Escaped, it stays text whatever the page; as Obsidian writes it, it embeds the page.
    let appended = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [
                {"op": "append", "markdown": "!\\[\\[Roadmap\\]\\]"},
                {"op": "append", "markdown": "![[roadmap|the plan]]"},
            ]})),
        )
        .await;
    assert_eq!(appended.status, StatusCode::OK, "{}", appended.body);
    let read = t.ada.get(&markdown).await;
    assert_eq!(
        text(markdown_of(&read)),
        format!("Intro\n\n{embed}\n\n![[Roadmap]]\n\n{embed}")
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_merged_copy_writing_embeds_by_title_keeps_the_page_s_and_adds_its_own(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let create = |title: &str, markdown: &str| json!({"teamspace_id": general, "title": title, "markdown": markdown});
    let roadmap = id(&t.ada.post(&pages, create("Roadmap", "")).await);
    let notes = id(&t.ada.post(&pages, create("Notes", "")).await);
    let created = t
        .ada
        .post(&pages, create("Plan", "Intro\n\n![[Roadmap]]"))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));
    let read = t.ada.get(&markdown).await;
    let base = markdown_of(&read).to_owned();
    assert_eq!(
        text(&base),
        format!("Intro\n\n![[Roadmap]]{{page:{roadmap}}}")
    );

    // The copy writes the page's embed as Obsidian does, and adds one so: the page keeps its
    // embed, and the new one embeds the page its title names.
    let merged = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base,
                "markdown": "Intro\n\n![[Roadmap]]\n\n![[notes]]"}]})),
        )
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    let result = &merged.body["results"][0];
    assert_eq!(result["changed"], json!([]), "{result}");
    assert_eq!(result["removed_ids"], json!([]), "{result}");
    assert_eq!(
        result["added"].as_array().map(Vec::len),
        Some(1),
        "{result}"
    );
    assert_eq!(
        text(markdown_of(&t.ada.get(&markdown).await)),
        format!("Intro\n\n![[Roadmap]]{{page:{roadmap}}}\n\n![[Notes]]{{page:{notes}}}")
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_merge_leaves_text_the_copy_kept_as_it_was_though_a_page_now_has_its_title(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let create = |title: &str, markdown: &str| json!({"teamspace_id": general, "title": title, "markdown": markdown});
    // Written before any page had the title, the paragraphs are text.
    let created = t
        .ada
        .post(&pages, create("Plan", "Intro\n\n![[Notes]]\n\n![[Ideas]]"))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));
    let base = markdown_of(&t.ada.get(&markdown).await).to_owned();
    assert_eq!(text(&base), "Intro\n\n![[Notes]]\n\n![[Ideas]]");
    for title in ["Notes", "Ideas"] {
        let made = t.ada.post(&pages, create(title, "")).await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    }

    // The copy left them as they were, with the lines naming blocks and without: nothing
    // changes, though each title now names a page.
    for copy in [base.clone(), text(&base)] {
        let merged = t
            .ada
            .send(
                Method::PATCH,
                &markdown,
                Some(json!({"operations": [{"op": "merge", "base": base, "markdown": copy}]})),
            )
            .await;
        assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
        let result = &merged.body["results"][0];
        for field in ["added", "removed_ids", "changed", "moved", "conflicts"] {
            assert_eq!(result[field], json!([]), "{field}: {result}");
        }
        assert_eq!(markdown_of(&t.ada.get(&markdown).await), base);
    }

    // A paragraph the copy wrote anew embeds the page its title names, beside one it kept,
    // with the lines naming blocks and without.
    for copy in [base.clone(), text(&base)] {
        let merged = t
            .ada
            .send(
                Method::PATCH,
                &markdown,
                Some(json!({"operations": [{"op": "merge", "base": base,
                    "markdown": format!("{copy}\n\n![[Ideas]]")}]})),
            )
            .await;
        assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
        let after = text(markdown_of(&merged));
        assert!(
            after.starts_with("Intro\n\n![[Notes]]\n\n![[Ideas]]\n\n![[Ideas]]{page:"),
            "{after}"
        );
        let undone = t
            .ada
            .send(
                Method::PATCH,
                &markdown,
                Some(
                    json!({"operations": [{"op": "merge", "base": markdown_of(&merged),
                    "markdown": base}]}),
                ),
            )
            .await;
        assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
        assert_eq!(text(markdown_of(&undone)), text(&base));
    }
}
