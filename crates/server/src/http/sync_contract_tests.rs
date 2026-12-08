//! What a client that keeps a copy of a workspace, such as a vault of notes, does over HTTP
//! with a token of its own, from start to end: it lists the workspace's pages and what
//! changed since, reads a page and keeps it as the base of its copy, merges its copy back
//! after both sides changed it, sends requests again with their `client_ref` and sees
//! nothing happen twice, reads and writes a row with its etags, and takes a page with a
//! callout, a highlight and an embed through its markdown and back unchanged.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::agents_tests::Bearer;
use super::auth_tests::Answer;
use super::client_refs::REPLAYED;
use super::databases_tests::{database, database_id, option, property};
use super::pages_tests::general;
use super::tests::state;
use super::workspaces_tests::{Browser, id, team};
use super::*;

/// The text of a conflict's thread when both sides changed a block.
const CHANGED_NOTE: &str = "This block was changed here and in a synced copy at the same \
                            time. The synced version is right below; keep one.";

/// A token of `by`'s that reads and writes, as a sync client signs in with.
async fn sync_token<'a>(app: &'a Router, by: &Browser<'_>) -> Bearer<'a> {
    let made = by
        .post(
            "/api/v1/account/tokens",
            json!({"name": "vault", "scopes": ["read", "write"]}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    Bearer::new(
        app,
        format!("Bearer {}", made.body["token"].as_str().expect("a token")),
    )
}

fn replayed(answer: &Answer) -> bool {
    answer
        .headers
        .get(REPLAYED)
        .is_some_and(|value| value == "true")
}

/// The markdown without the lines naming blocks.
fn text(markdown: &str) -> String {
    markdown
        .lines()
        .filter(|line| !line.trim().starts_with("<!-- block "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn markdown_of(answer: &Answer) -> String {
    answer.body["markdown"]
        .as_str()
        .unwrap_or_else(|| panic!("no markdown: {}", answer.body))
        .to_owned()
}

/// Every part of the workspace's listing of pages, from `changed_since` when given: its
/// pages, its cursor, and whether it is complete.
async fn listing(
    client: &Bearer<'_>,
    workspace: &str,
    changed_since: Option<&str>,
    rows: bool,
) -> (Vec<Value>, String, bool) {
    let mut pages = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut uri = format!("/api/v1/workspaces/{workspace}/pages?limit=2&rows={rows}");
        if let Some(cursor) = changed_since {
            uri.push_str(&format!("&changed_since={cursor}"));
        }
        if let Some(after) = &after {
            uri.push_str(&format!("&after={after}"));
        }
        let part = client.get(&uri).await;
        assert_eq!(part.status, StatusCode::OK, "{}", part.body);
        pages.extend(
            part.body["pages"]
                .as_array()
                .expect("pages")
                .iter()
                .cloned(),
        );
        match part.body["next"].as_str() {
            Some(next) => after = Some(next.to_owned()),
            None => {
                let cursor = part.body["cursor"].as_str().expect("a cursor").to_owned();
                let complete = part.body["complete"].as_bool().expect("complete");
                return (pages, cursor, complete);
            }
        }
    }
}

fn entry<'a>(pages: &'a [Value], page: &str) -> Option<&'a Value> {
    pages.iter().find(|listed| listed["id"] == page)
}

fn content_seq(pages: &[Value], page: &str) -> i64 {
    entry(pages, page)
        .and_then(|listed| listed["content_seq"].as_i64())
        .unwrap_or_else(|| panic!("{page} is not listed: {pages:?}"))
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_copy_kept_elsewhere_lists_reads_merges_and_retries_without_doing_anything_twice(
    pool: PgPool,
) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = t.workspace.clone();
    let general = general(&t.ada, &ws).await;
    let vault = sync_token(&app, &t.ada).await;

    // The client knows the server's markdown.
    let me = vault.get("/api/v1/whoami").await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(
        me.body["markdown_dialect"],
        neon_blocks::markdown::MARKDOWN_DIALECT
    );

    // A page made with a key is made once, however often it is sent.
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let new_page = json!({
        "teamspace_id": general,
        "title": "Plan",
        "markdown": "# Plan\n\nShip it on Friday\n\nTell the team",
        "client_ref": "0193a5b2-0000-7000-8000-00000000a001",
    });
    let created = vault.post(&pages, new_page.clone()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert!(!replayed(&created));
    let again = vault.post(&pages, new_page).await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    assert!(replayed(&again));
    assert_eq!(again.body, created.body);
    let plan = id(&created);

    // The first sync lists every page, in parts.
    let (listed, cursor, complete) = listing(&vault, &ws, None, false).await;
    assert!(complete);
    let plans = listed
        .iter()
        .filter(|listed| listed["title"] == "Plan")
        .count();
    assert_eq!(plans, 1, "{listed:?}");
    let first_seq = content_seq(&listed, &plan);

    // It reads the page and keeps its markdown, block ids and all, as the copy's base.
    let markdown = format!("/api/v1/pages/{plan}/markdown");
    let read = vault.get(&markdown).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let base = markdown_of(&read);

    // Nothing changed since: a listing from the cursor gives no page that changed.
    let (unchanged, _, complete) = listing(&vault, &ws, Some(&cursor), false).await;
    assert!(!complete);
    if let Some(listed) = entry(&unchanged, &plan) {
        assert_eq!(listed["content_seq"].as_i64(), Some(first_seq));
    }

    // Dee changes a block in Neon; the copy changes the same block another way, another
    // block, and adds one.
    let typed = t
        .dee
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [
                {"op": "find_replace", "find": "on Friday", "replace": "on Monday"},
            ]})),
        )
        .await;
    assert_eq!(typed.status, StatusCode::OK, "{}", typed.body);
    let copy = text(&base)
        .replace("on Friday", "on Thursday")
        .replace("Tell the team", "Tell everyone\n\nBring snacks");

    // The next sync finds the page changed, by its content_seq.
    let (changed, cursor, complete) = listing(&vault, &ws, Some(&cursor), false).await;
    assert!(!complete);
    assert!(content_seq(&changed, &plan) > first_seq);

    // The copy merges, with a key of its own.
    let merge = json!({
        "operations": [{"op": "merge", "base": base, "markdown": copy}],
        "client_ref": "0193a5b2-0000-7000-8000-00000000a002",
    });
    let merged = vault
        .send(Method::PATCH, &markdown, Some(merge.clone()))
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    assert!(!replayed(&merged));
    let result = &merged.body["results"][0];
    assert_eq!(
        result["added"].as_array().map(Vec::len),
        Some(2),
        "{result}"
    );
    assert_eq!(
        result["changed"].as_array().map(Vec::len),
        Some(1),
        "{result}"
    );
    let conflicts = result["conflicts"].as_array().expect("conflicts");
    assert_eq!(conflicts.len(), 1, "{result}");
    assert_eq!(conflicts[0]["kind"], "changed");
    let thread = conflicts[0]["thread_id"]
        .as_str()
        .expect("a thread")
        .to_owned();

    // Neon's version stays, the copy's right after it, and the answer is the page as the
    // merge left it, with its revision: what the copy holds now, the base of its next merge.
    let after = markdown_of(&merged);
    assert_eq!(
        text(&after),
        "# Plan\n\nShip it on Monday\n\nShip it on Thursday\n\nTell everyone\n\nBring snacks"
    );
    assert_eq!(merged.body["revision"], merged.body["markdown_revision"]);
    let reread = vault.get(&markdown).await;
    assert_eq!(markdown_of(&reread), after);
    assert_eq!(reread.body["revision"], merged.body["markdown_revision"]);

    // The block both changed is flagged with a thread of comments, on Neon's version.
    let comments = format!("/api/v1/pages/{plan}/comments");
    let threads = t.dee.get(&comments).await;
    assert_eq!(threads.status, StatusCode::OK, "{}", threads.body);
    let flagged = threads.body["threads"].as_array().expect("threads");
    assert_eq!(flagged.len(), 1, "{}", threads.body);
    assert_eq!(flagged[0]["id"], thread.as_str());
    assert_eq!(flagged[0]["anchor"]["block_id"], conflicts[0]["block_id"]);
    assert_eq!(flagged[0]["comments"][0]["markdown"], CHANGED_NOTE);

    // Its answer lost, the client sends the merge again with its key: nothing happens
    // twice, and the answer is the first's, with the page's markdown as it is now.
    let retried = vault
        .send(Method::PATCH, &markdown, Some(merge.clone()))
        .await;
    assert_eq!(retried.status, StatusCode::OK, "{}", retried.body);
    assert!(replayed(&retried));
    assert_eq!(retried.body["results"], merged.body["results"]);
    assert_eq!(markdown_of(&retried), after);
    assert_eq!(
        retried.body["markdown_revision"],
        merged.body["markdown_revision"]
    );
    let threads = t.dee.get(&comments).await;
    assert_eq!(threads.body["threads"].as_array().map(Vec::len), Some(1));
    assert_eq!(markdown_of(&vault.get(&markdown).await), after);

    // The same key with another request is refused.
    let reused = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({
                "operations": [{"op": "append", "markdown": "Something else"}],
                "client_ref": "0193a5b2-0000-7000-8000-00000000a002",
            })),
        )
        .await;
    assert_eq!(
        (reused.status, reused.code()),
        (StatusCode::CONFLICT, "client_ref_reused"),
        "{}",
        reused.body
    );

    // Merging the copy as it now is, on the base the merge answered, changes nothing.
    let settled = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": after, "markdown": text(&after)}]})),
        )
        .await;
    assert_eq!(settled.status, StatusCode::OK, "{}", settled.body);
    let result = &settled.body["results"][0];
    for field in ["added", "removed_ids", "changed", "moved", "conflicts"] {
        assert_eq!(result[field], json!([]), "{field}: {result}");
    }
    assert_eq!(markdown_of(&settled), after);

    // The next sync sees the page's content changed once more, by the merge.
    let (changed_again, _, _) = listing(&vault, &ws, Some(&cursor), false).await;
    assert!(content_seq(&changed_again, &plan) > content_seq(&changed, &plan));
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_row_kept_elsewhere_is_read_and_written_with_its_etags(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = t.workspace.clone();
    let structure = database(&t.ada, &ws).await;
    let db = database_id(&structure);
    let (name, status) = (property(&structure, "Name"), property(&structure, "Status"));
    let vault = sync_token(&app, &t.ada).await;

    // A row made with a key is made once.
    let rows = format!("/api/v1/databases/{db}/rows");
    let new_row = json!({
        "values": {"Name": "Fix login"},
        "client_ref": "0193a5b2-0000-7000-8000-00000000b001",
    });
    let created = vault.post(&rows, new_row.clone()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.body["content_seq"], 0, "a body never changed");
    let again = vault.post(&rows, new_row).await;
    assert!(replayed(&again));
    assert_eq!(again.body["id"], created.body["id"]);
    let row = id(&created);
    let query = format!("/api/v1/databases/{db}/query");
    let queried = vault.post(&query, json!({"etags": true})).await;
    assert_eq!(queried.status, StatusCode::OK, "{}", queried.body);
    assert_eq!(queried.body["rows"].as_array().map(Vec::len), Some(1));

    // The row's body is a page's: its content_seq is the listing's and the query's.
    let body = format!("/api/v1/pages/{row}/markdown");
    let written = vault
        .send(
            Method::PATCH,
            &body,
            Some(json!({"operations": [{"op": "append", "markdown": "Steps to reproduce"}]})),
        )
        .await;
    assert_eq!(written.status, StatusCode::OK, "{}", written.body);
    let (listed, _, _) = listing(&vault, &ws, None, true).await;
    let seq = content_seq(&listed, &row);
    assert!(seq > 0);
    let read = vault.get(&format!("/api/v1/rows/{row}")).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(read.body["content_seq"], seq);
    let queried = vault.post(&query, json!({"etags": true})).await;
    assert_eq!(queried.body["rows"][0]["content_seq"], seq);
    assert_eq!(queried.body["rows"][0]["etags"], read.body["etags"]);
    let etags = read.body["etags"].clone();

    // The row's markdown gives each property with the same etag.
    let markdown = vault.get(&body).await;
    let properties = markdown.body["properties"].as_array().expect("properties");
    let status_etag = properties
        .iter()
        .find(|listed| listed["id"] == status.as_str())
        .map(|listed| listed["etag"].clone())
        .expect("the status");
    assert_eq!(status_etag, etags[&status]);

    // Dee sets the status in Neon; the copy sets it too, and renames the row, expecting
    // both as it read them: refused, and nothing changes.
    let dee_set = t
        .dee
        .send(
            Method::PATCH,
            &format!("/api/v1/rows/{row}"),
            Some(json!({"values": {"Status": "In progress"}})),
        )
        .await;
    assert_eq!(dee_set.status, StatusCode::OK, "{}", dee_set.body);
    let change = |partial: bool| {
        json!({
            "values": {"Status": "Done", "Name": "Fix sign-in"},
            "expect": {"Status": etags[&status], "Name": etags[&name]},
            "partial": partial,
        })
    };
    let refused = vault
        .send(
            Method::PATCH,
            &format!("/api/v1/rows/{row}"),
            Some(change(false)),
        )
        .await;
    assert_eq!(
        (refused.status, refused.code()),
        (StatusCode::CONFLICT, "property_conflict"),
        "{}",
        refused.body
    );
    let conflicts = refused.body["error"]["conflicts"].clone();
    assert_eq!(conflicts.as_array().map(Vec::len), Some(1), "{conflicts}");
    assert_eq!(conflicts[0]["id"], status.as_str());
    assert_eq!(conflicts[0]["etag"], dee_set.body["etags"][&status]);
    let unchanged = vault.get(&format!("/api/v1/rows/{row}")).await;
    assert_eq!(unchanged.body["title"], "Fix login");

    // With partial, the name changes and the status stays Dee's.
    let partial = vault
        .send(
            Method::PATCH,
            &format!("/api/v1/rows/{row}"),
            Some(change(true)),
        )
        .await;
    assert_eq!(partial.status, StatusCode::OK, "{}", partial.body);
    assert_eq!(partial.body["conflicts"], conflicts);
    assert_eq!(partial.body["title"], "Fix sign-in");
    assert_eq!(
        partial.body["values"][&status],
        option(&structure, "Status", "In progress")
    );
    // Its body stayed as it was.
    assert_eq!(partial.body["content_seq"], seq);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_callout_a_highlight_and_an_embed_go_out_and_come_back_unchanged(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = t.workspace.clone();
    let general = general(&t.ada, &ws).await;
    let vault = sync_token(&app, &t.ada).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let roadmap = vault
        .post(&pages, json!({"teamspace_id": general, "title": "Roadmap"}))
        .await;
    assert_eq!(roadmap.status, StatusCode::CREATED, "{}", roadmap.body);
    let roadmap = id(&roadmap);

    // A note as Obsidian writes it: the embed by title alone embeds the page of that title.
    let note = "> [!warning] Careful\n> Ship ==only== when green\n\n![[Roadmap]]\n\nDone";
    let created = vault
        .post(
            &pages,
            json!({"teamspace_id": general, "title": "Release", "markdown": note}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let markdown = format!("/api/v1/pages/{}/markdown", id(&created));
    let read = vault.get(&markdown).await;
    let base = markdown_of(&read);
    let shown = format!(
        "> [!warning] Careful\n> Ship ==only== when green\n\n![[Roadmap]]{{page:{roadmap}}}\n\nDone"
    );
    assert_eq!(text(&base), shown);

    // Sent back unchanged, with its block ids or without, it changes nothing.
    let replaced = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"base": read.body["revision"], "operations": [
                {"op": "replace_body", "markdown": base},
            ]})),
        )
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    assert_eq!(replaced.body["results"][0]["removed_ids"], json!([]));
    assert_eq!(replaced.body["revision"], read.body["revision"]);
    let merged = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base, "markdown": shown}]})),
        )
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    let result = &merged.body["results"][0];
    for field in ["added", "removed_ids", "changed", "moved", "conflicts"] {
        assert_eq!(result[field], json!([]), "{field}: {result}");
    }
    assert_eq!(merged.body["revision"], read.body["revision"]);

    // A change inside the callout merges into it in place.
    let edited = shown.replace("when green", "when all is green");
    let merged = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base, "markdown": edited}]})),
        )
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{}", merged.body);
    assert_eq!(
        merged.body["results"][0]["changed"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "{}",
        merged.body
    );
    assert_eq!(text(&markdown_of(&merged)), edited);

    // A copy that writes the embed as Obsidian does, by title alone, keeps the page's embed,
    // and one it adds so embeds its page too.
    let base = markdown_of(&merged);
    let notes = vault
        .post(&pages, json!({"teamspace_id": general, "title": "Notes"}))
        .await;
    assert_eq!(notes.status, StatusCode::CREATED, "{}", notes.body);
    let notes = id(&notes);
    let obsidian = edited.replace(&format!("{{page:{roadmap}}}"), "") + "\n\n![[Notes]]";
    let merged = vault
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "merge", "base": base, "markdown": obsidian}]})),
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
        text(&markdown_of(&merged)),
        format!("{edited}\n\n![[Notes]]{{page:{notes}}}")
    );
}
