//! `client_ref` over HTTP: a page, a row or an edit sent again with its key is made once and
//! answered again as the first was; the same key with another request, a malformed key, the
//! keys of other callers, and a caller who could no longer send the request.

use axum::http::header::COOKIE;
use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::agents_tests::Bearer;
use super::auth_tests::{Answer, user};
use super::client_refs::REPLAYED;
use super::databases_tests::{database, database_id};
use super::pages_tests::{general, guest};
use super::tests::state;
use super::transfer_tests::{Raw, send};
use super::workspaces_tests::{Browser, team};
use super::*;

/// Whether an answer was given again for its key.
fn replayed(answer: &Answer) -> bool {
    answer
        .headers
        .get(REPLAYED)
        .is_some_and(|value| value == "true")
}

/// The titles of a teamspace's pages.
async fn titles(by: &Browser<'_>, teamspace: &str) -> Vec<String> {
    let tree = by
        .get(&format!("/api/v1/teamspaces/{teamspace}/pages"))
        .await;
    assert_eq!(tree.status, StatusCode::OK, "{}", tree.body);
    tree.body["pages"]
        .as_array()
        .expect("pages")
        .iter()
        .map(|page| page["title"].as_str().expect("a title").to_owned())
        .collect()
}

/// A JSON body sent as these bytes, as a browser.
async fn post_bytes(by: &Browser<'_>, uri: &str, body: &str) -> Raw {
    send(
        by.app(),
        Method::POST,
        uri,
        &[(COOKIE.as_str(), by.cookie())],
        Some("application/json"),
        body.as_bytes().to_vec(),
    )
    .await
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_page_sent_again_with_its_client_ref_is_made_once(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let body = json!({
        "teamspace_id": general,
        "title": "Roadmap",
        "markdown": "# Goals",
        "client_ref": "note-1",
    });

    let first = t.ada.post(&pages, body.clone()).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    assert!(!replayed(&first));
    let again = t.ada.post(&pages, body.clone()).await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    assert!(replayed(&again));
    assert_eq!(again.body, first.body, "the first answer, as it was");
    assert_eq!(titles(&t.ada, &general).await, ["Roadmap"]);

    // The same request, its fields in another order and spaced otherwise, is the same.
    let reordered = post_bytes(
        &t.ada,
        &pages,
        &format!(
            r##"{{ "client_ref":"note-1",  "markdown":"# Goals", "title":"Roadmap", "teamspace_id":"{general}" }}"##
        ),
    )
    .await;
    assert_eq!(reordered.status, StatusCode::CREATED);
    assert!(reordered.headers.get(REPLAYED).is_some());
    assert_eq!(reordered.json(), first.body);

    // Another request with the key is refused, and changes nothing.
    let mut other = body.clone();
    other["title"] = json!("Roadmap 2");
    let reused = t.ada.post(&pages, other).await;
    assert_eq!(reused.status, StatusCode::CONFLICT, "{}", reused.body);
    assert_eq!(reused.code(), "client_ref_reused");
    assert_eq!(titles(&t.ada, &general).await, ["Roadmap"]);

    // Keys are each caller's own.
    let theirs = t.cy.post(&pages, body.clone()).await;
    assert_eq!(theirs.status, StatusCode::CREATED, "{}", theirs.body);
    assert!(!replayed(&theirs));
    assert_ne!(theirs.body["id"], first.body["id"]);
    assert_eq!(titles(&t.ada, &general).await, ["Roadmap", "Roadmap"]);

    // A request that failed leaves its key free for the next.
    let mut failing = body.clone();
    failing["client_ref"] = json!("note-2");
    failing["teamspace_id"] = json!("0193a5b2-0000-7000-8000-0000000000aa");
    let failed = t.ada.post(&pages, failing).await;
    assert_eq!(failed.status, StatusCode::NOT_FOUND, "{}", failed.body);
    let mut fixed = body.clone();
    fixed["client_ref"] = json!("note-2");
    fixed["title"] = json!("Notes");
    let made = t.ada.post(&pages, fixed).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    assert!(!replayed(&made));

    // Without a key, each request makes a page.
    let mut plain = body.clone();
    plain
        .as_object_mut()
        .expect("an object")
        .remove("client_ref");
    for _ in 0..2 {
        let made = t.ada.post(&pages, plain.clone()).await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    }
    assert_eq!(titles(&t.ada, &general).await.len(), 5);

    for bad in [
        json!(""),
        json!("x".repeat(65)),
        json!("tab\there"),
        json!("ü"),
    ] {
        let mut malformed = body.clone();
        malformed["client_ref"] = bad;
        let refused = t.ada.post(&pages, malformed).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
        assert_eq!(refused.code(), "invalid_input");
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn rows_and_edits_sent_again_with_their_client_ref_are_made_once(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;

    let tasks = database_id(&database(&t.ada, ws).await);
    let rows = format!("/api/v1/databases/{tasks}/rows");
    let body = json!({"values": {"Name": "Fix login"}, "client_ref": "row-1"});
    let first = t.ada.post(&rows, body.clone()).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);
    let again = t.ada.post(&rows, body).await;
    assert!(replayed(&again));
    assert_eq!(again.body, first.body);
    let queried = t
        .ada
        .post(&format!("/api/v1/databases/{tasks}/query"), json!({}))
        .await;
    assert_eq!(
        queried.body["rows"].as_array().map(Vec::len),
        Some(1),
        "{}",
        queried.body
    );
    let reused = t
        .ada
        .post(
            &rows,
            json!({"values": {"Name": "Fix logout"}, "client_ref": "row-1"}),
        )
        .await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.code(), "client_ref_reused");

    // An edit sent again is made once, and answers as it first did, but for the page's
    // markdown, which it gives as it is now.
    let general = general(&t.ada, ws).await;
    let page = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Plan", "markdown": "Ship it"}),
        )
        .await;
    let markdown = format!(
        "/api/v1/pages/{}/markdown",
        page.body["id"].as_str().expect("an id")
    );
    let edit = json!({
        "operations": [{"op": "append", "markdown": "Then more"}],
        "client_ref": "edit-1",
    });
    let edited = t
        .ada
        .send(Method::PATCH, &markdown, Some(edit.clone()))
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    assert!(!replayed(&edited));
    // Someone else changes the page meanwhile.
    let other =
        t.cy.send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "By Cy"}]})),
        )
        .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);
    let again = t.ada.send(Method::PATCH, &markdown, Some(edit)).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert!(replayed(&again));
    for field in ["page", "results", "revision"] {
        assert_eq!(again.body[field], edited.body[field], "{field}");
    }
    let read = t.ada.get(&markdown).await;
    let text = read.body["markdown"].as_str().expect("markdown");
    assert_eq!(text.matches("Then more").count(), 1, "{text}");
    assert!(text.contains("By Cy"));
    assert_eq!(again.body["markdown"], read.body["markdown"]);
    assert_eq!(again.body["markdown_revision"], read.body["revision"]);

    // A key names one request across every route: a page's key is not an edit's.
    let reused = t
        .ada
        .send(
            Method::PATCH,
            &markdown,
            Some(json!({
                "operations": [{"op": "append", "markdown": "Again"}],
                "client_ref": "row-1",
            })),
        )
        .await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.code(), "client_ref_reused");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_answer_is_given_again_only_to_a_caller_who_could_still_send_the_request(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let pages = format!("/api/v1/workspaces/{ws}/pages");
    let body = json!({"teamspace_id": general, "title": "Roadmap", "client_ref": "note-1"});
    let first = t.ada.post(&pages, body.clone()).await;
    assert_eq!(first.status, StatusCode::CREATED, "{}", first.body);

    // A token of Ada's bound to another workspace shares her keys, and is refused as the
    // request itself would refuse it, learning nothing of the first answer.
    let elsewhere = t
        .ada
        .post("/api/v1/workspaces", json!({"name": "Elsewhere"}))
        .await;
    assert_eq!(elsewhere.status, StatusCode::CREATED, "{}", elsewhere.body);
    let token = t
        .ada
        .post(
            "/api/v1/account/tokens",
            json!({
                "name": "bound",
                "scopes": ["read", "write"],
                "workspace_id": elsewhere.body["id"],
            }),
        )
        .await;
    assert_eq!(token.status, StatusCode::CREATED, "{}", token.body);
    let bound = Bearer::new(
        &app,
        format!("Bearer {}", token.body["token"].as_str().expect("a token")),
    );
    let refused = bound.post(&pages, body.clone()).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
    assert!(!replayed(&refused));
    assert!(replayed(&t.ada.post(&pages, body).await));

    // A guest's edit and row, once their shares are gone or only view.
    user(&state, "gus@example.com").await;
    let gus = guest(&app, &t.ada, ws, "gus@example.com").await;
    let gus_id = gus.get("/api/v1/account/me").await.body["id"].clone();
    let page = first.body["id"].as_str().expect("an id").to_owned();
    let tasks = database_id(&database(&t.ada, ws).await);
    for shared in [&page, &tasks] {
        let made = t
            .ada
            .post(
                &format!("/api/v1/pages/{shared}/shares"),
                json!({"user_id": gus_id, "access": "can_edit"}),
            )
            .await;
        assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    }
    let markdown = format!("/api/v1/pages/{page}/markdown");
    let edit = json!({
        "operations": [{"op": "append", "markdown": "By Gus"}],
        "client_ref": "gus-1",
    });
    let rows = format!("/api/v1/databases/{tasks}/rows");
    let row = json!({"values": {"Name": "From Gus"}, "client_ref": "gus-2"});
    let edited = gus.send(Method::PATCH, &markdown, Some(edit.clone())).await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    let added = gus.post(&rows, row.clone()).await;
    assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
    let resend = || async {
        [
            gus.send(Method::PATCH, &markdown, Some(edit.clone())).await,
            gus.post(&rows, row.clone()).await,
        ]
    };
    for again in resend().await {
        assert!(replayed(&again), "{}", again.body);
    }

    for shared in [&page, &tasks] {
        let changed = t
            .ada
            .send(
                Method::PATCH,
                &format!(
                    "/api/v1/pages/{shared}/shares/{}",
                    gus_id.as_str().expect("an id")
                ),
                Some(json!({"access": "can_view"})),
            )
            .await;
        assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    }
    for refused in resend().await {
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
        assert!(!replayed(&refused));
    }
    for shared in [&page, &tasks] {
        let removed = t
            .ada
            .send(
                Method::DELETE,
                &format!(
                    "/api/v1/pages/{shared}/shares/{}",
                    gus_id.as_str().expect("an id")
                ),
                None,
            )
            .await;
        assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.body);
    }
    for refused in resend().await {
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
        assert!(!replayed(&refused));
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_key_keeps_little_of_an_edit_of_a_large_page(pool: PgPool) {
    let db = pool.clone();
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let ws = &t.workspace;
    let general = general(&t.ada, ws).await;
    let paragraph = "word ".repeat(20);
    let large: Vec<String> = (0..3000).map(|n| format!("{n} {paragraph}")).collect();
    let page = t
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/pages"),
            json!({"teamspace_id": general, "title": "Large", "markdown": large.join("\n\n")}),
        )
        .await;
    assert_eq!(page.status, StatusCode::CREATED, "{}", page.body);
    let markdown = format!(
        "/api/v1/pages/{}/markdown",
        page.body["id"].as_str().expect("an id")
    );
    let edit = json!({
        "operations": [{"op": "append", "markdown": "Then more"}],
        "client_ref": "large-1",
    });
    let edited = t
        .ada
        .send(Method::PATCH, &markdown, Some(edit.clone()))
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{}", edited.body);
    let answered = edited.body["markdown"].as_str().expect("markdown").len();
    assert!(answered > 256 * 1024, "{answered} bytes");

    // The key keeps the edit's results, not the page.
    let (kept,): (i32,) =
        sqlx::query_as("SELECT octet_length(response) FROM client_refs WHERE client_ref = $1")
            .bind("large-1")
            .fetch_one(&db)
            .await
            .expect("kept");
    assert!(kept < 4096, "{kept} bytes kept");

    // Sent again, it answers the page as it is now, with its revision.
    let other =
        t.cy.send(
            Method::PATCH,
            &markdown,
            Some(json!({"operations": [{"op": "append", "markdown": "By Cy"}]})),
        )
        .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);
    let again = t.ada.send(Method::PATCH, &markdown, Some(edit)).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert!(replayed(&again));
    for field in ["page", "results", "revision"] {
        assert_eq!(again.body[field], edited.body[field], "{field}");
    }
    let read = t.ada.get(&markdown).await;
    assert_eq!(again.body["markdown"], read.body["markdown"]);
    assert_eq!(again.body["markdown_revision"], read.body["revision"]);
    let text = again.body["markdown"].as_str().expect("markdown");
    assert_eq!(text.matches("Then more").count(), 1);
    assert!(text.contains("By Cy"));
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_request_with_a_client_ref_gives_its_key_up_before_the_key_may_be_taken_again(
    pool: PgPool,
) {
    use std::time::{Duration, Instant};

    use axum::http::HeaderMap;
    use neon_app::pages::{ClientRefClaim, ClientRefTarget, client_ref_request};

    use super::client_refs::{Kept, claim, run_claimed};
    use super::error::ApiError;

    let state = state(pool).await;
    let app = router(state.clone(), false);
    let t = team(&state, &app).await;
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, t.ada.cookie().parse().expect("a header"));
    let token = state.web.session_token(&headers).expect("a session");
    let ada = state
        .auth
        .authenticate_session(token)
        .await
        .expect("signed in");
    let ws = t.workspace.parse().expect("a workspace id");
    let request = client_ref_request("create_page", &[ws], br#"{"title": "Slow"}"#);
    let target = ClientRefTarget::Workspace(ws);
    let running_for = Duration::from_secs(2);
    let take = || claim(&state, &ada, "slow-1", request, target, running_for);

    // A request that never answers stops short of the time its key was taken for, and
    // gives the key up, so the next try runs and no earlier run answers for it.
    let Ok(ClientRefClaim::Run(ticket)) = take().await else {
        panic!("the first request runs");
    };
    let started = Instant::now();
    let stuck = std::future::pending::<Result<(StatusCode, ()), ApiError>>();
    let error = run_claimed(&state, ticket, stuck, Kept::Whole)
        .await
        .expect_err("it stops");
    assert!(started.elapsed() < running_for, "{:?}", started.elapsed());
    assert_eq!(
        (error.status(), error.code()),
        (StatusCode::SERVICE_UNAVAILABLE, "timeout")
    );
    assert!(matches!(take().await, Ok(ClientRefClaim::Run(_))));
}
