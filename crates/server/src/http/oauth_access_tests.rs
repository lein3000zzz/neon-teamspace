//! OAuth access levels over HTTP: what the consent page is offered and sends, connected apps
//! with how far each reaches and narrowing them, the REST routes an OAuth token reaches at
//! each level, and the routes full access is refused, which stay at a browser.

use axum::Router;
use axum::http::{Method, StatusCode};
use neon_app::settings::Change;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::agents_tests::{Bearer, agent};
use super::auth_tests::{Answer, admin, call};
use super::oauth_tests::{REDIRECT, exchange, register, request, tokens, verifier};
use super::tests::state;
use super::workspaces_tests::{Browser, id, team};
use super::*;

async fn setting(state: &AppState, key: &str, value: Value) {
    state
        .settings
        .update([(key.to_owned(), Change::Set(value))], None)
        .await
        .expect("saved");
}

/// A workspace `by` makes: its id.
async fn workspace(by: &Browser<'_>, name: &str) -> String {
    let made = by.post("/api/v1/workspaces", json!({"name": name})).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    id(&made)
}

/// A client `by` approves with `choice`, the rest of the approval's body, and its access
/// token's bearer.
async fn connect<'a>(
    app: &'a Router,
    by: &Browser<'_>,
    choice: Value,
    scopes: &[&str],
) -> Bearer<'a> {
    let client = register(app, &[REDIRECT]).await;
    let verifier = verifier('v');
    let request = request(&client, &verifier, None);
    let mut body = json!({"request": request, "scopes": scopes});
    for (key, value) in choice.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let approved = by.post("/api/v1/oauth/consent/approve", body).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let back = approved.body["redirect_to"].as_str().expect("an address");
    let url = url::Url::parse(back).expect("an address");
    let code = url
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, code)| code.into_owned())
        .expect("a code");
    let connected = tokens(&client, &exchange(app, &client, &code, &verifier).await);
    Bearer::new(app, format!("Bearer {}", connected.access))
}

/// What approving `choice` for `client` answers, without going further.
async fn approve(by: &Browser<'_>, client: &str, choice: Value, scopes: &[&str]) -> Answer {
    let request = request(client, &verifier('v'), None);
    let mut body = json!({"request": request, "scopes": scopes});
    for (key, value) in choice.as_object().expect("an object") {
        body[key] = value.clone();
    }
    by.post("/api/v1/oauth/consent/approve", body).await
}

async fn send(bearer: &Bearer<'_>, method: Method, uri: &str, body: Option<Value>) -> Answer {
    bearer.send(method, uri, body).await
}

/// Ada's apps, as connected apps lists them.
async fn apps(by: &Browser<'_>) -> Vec<Value> {
    let listed = by.get("/api/v1/account/connected-apps").await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    listed.body["apps"].as_array().expect("a list").clone()
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_consent_page_is_offered_every_workspace_and_full_access(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let client = register(&app, &[REDIRECT]).await;
    let asked = request(&client, &verifier('v'), None);

    let offered = team.ada.post("/api/v1/oauth/consent", asked.clone()).await;
    assert_eq!(offered.status, StatusCode::OK, "{}", offered.body);
    assert_eq!(
        offered.body["person_access"],
        json!({
            "all_workspaces_scopes": ["read", "write", "admin"],
            "full_access_scopes": ["read", "write", "admin"],
            "instance_admin": false,
        })
    );
    setting(&state, "oauth.full_access", json!(false)).await;
    let offered = team.ada.post("/api/v1/oauth/consent", asked.clone()).await;
    assert_eq!(
        offered.body["person_access"]["full_access_scopes"],
        Value::Null
    );
    setting(&state, "mcp.identities", json!(["agent"])).await;
    let offered = team.ada.post("/api/v1/oauth/consent", asked).await;
    assert_eq!(offered.body["person_access"], Value::Null);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_body_naming_workspace_id_alone_makes_the_grant_it_made_before(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let ws = &team.workspace;

    let one = connect(&app, &team.ada, json!({"workspace_id": ws}), &["read"]).await;
    let listed = apps(&team.ada).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["workspace"]["id"], json!(ws));
    assert_eq!(listed[0]["access"]["level"], "workspaces");
    assert_eq!(listed[0]["access"]["all_workspaces"], false);
    assert_eq!(
        listed[0]["access"]["workspaces"],
        json!([{"id": ws, "name": "Design", "slug": "design", "connected_by_in": true}])
    );
    assert_eq!(listed[0]["connected_by_in_workspace"], true);
    // Its token works as before: its workspace, a member at most, the account refused.
    let whoami = one.get("/api/v1/whoami").await;
    assert_eq!(whoami.body["workspace"]["id"], json!(ws));
    assert_eq!(whoami.body["workspace"]["role"], "member");
    assert_eq!(
        whoami.body["access"],
        json!({"level": "workspaces", "all_workspaces": false, "workspace_ids": [ws]})
    );
    let refused = one.get("/api/v1/account/me").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "token_bound");
    assert_eq!(
        refused.body["error"]["message"],
        "this API token is bound to one workspace, and works on its routes alone"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn approving_names_some_workspaces_all_of_them_or_full_access(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let a = team.workspace.clone();
    let b = workspace(&team.ada, "Ops").await;
    let elsewhere = workspace(&team.cy, "Cy's").await;
    let scout = agent(&team.ada, &a, "Scout").await;

    let some = connect(&app, &team.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let whoami = some.get("/api/v1/whoami").await;
    assert_eq!(whoami.body["workspace"], Value::Null);
    assert_eq!(whoami.body["access"]["level"], "workspaces");
    let mut ids: Vec<String> = whoami.body["access"]["workspace_ids"]
        .as_array()
        .expect("ids")
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect();
    ids.sort();
    let mut want = vec![a.clone(), b.clone()];
    want.sort();
    assert_eq!(ids, want);
    let all = connect(&app, &team.ada, json!({"all_workspaces": true}), &["read"]).await;
    assert_eq!(
        all.get("/api/v1/whoami").await.body["access"],
        json!({"level": "workspaces", "all_workspaces": true, "workspace_ids": []})
    );
    let full = connect(&app, &team.ada, json!({"access": "full"}), &["read"]).await;
    assert_eq!(
        full.get("/api/v1/whoami").await.body["access"],
        json!({"level": "full", "all_workspaces": false, "workspace_ids": []})
    );
    let client = register(&app, &[REDIRECT]).await;

    for (choice, status, code) in [
        (
            json!({"workspace_id": a, "workspace_ids": [b]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (json!({}), StatusCode::BAD_REQUEST, "invalid_access"),
        (
            json!({"workspace_ids": []}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"access": "full", "workspace_ids": [a]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"all_workspaces": true, "workspace_ids": [a]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"workspace_ids": [a, b], "agent_id": scout}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"access": "full", "agent_id": scout}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"workspace_ids": [a, elsewhere]}),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (
            json!({"workspace_id": elsewhere}),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
    ] {
        let refused = approve(&team.ada, &client, choice.clone(), &["read"]).await;
        assert_eq!(refused.status, status, "{choice}: {}", refused.body);
        assert_eq!(refused.code(), code, "{choice}");
    }
    // Admin only where a workspace ticked is managed: Cy manages none of Ada's.
    let refused = approve(&team.cy, &client, json!({"workspace_ids": [a]}), &["admin"]).await;
    assert_eq!(refused.code(), "invalid_scope");
    setting(&state, "oauth.full_access", json!(false)).await;
    let refused = approve(&team.ada, &client, json!({"access": "full"}), &["read"]).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.code(), "access_unavailable");
    let stopped = full.get("/api/v1/whoami").await;
    assert_eq!(stopped.status, StatusCode::UNAUTHORIZED, "{}", stopped.body);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn connected_apps_say_how_far_each_reaches_and_narrow_at_once(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let a = team.workspace.clone();
    let b = workspace(&team.ada, "Ops").await;

    let some = connect(
        &app,
        &team.ada,
        json!({"workspace_ids": [a, b]}),
        &["read", "write"],
    )
    .await;
    let listed = apps(&team.ada).await;
    let grant = listed[0]["id"].as_str().expect("an id").to_owned();
    assert_eq!(listed[0]["workspace"], Value::Null);
    assert_eq!(listed[0]["access"]["level"], "workspaces");
    assert_eq!(
        listed[0]["access"]["workspaces"]
            .as_array()
            .expect("named")
            .len(),
        2
    );
    let narrow = |body: Value| {
        let ada = &team.ada;
        let grant = grant.clone();
        async move {
            ada.send(
                Method::PUT,
                &format!("/api/v1/account/connected-apps/{grant}/access"),
                Some(body),
            )
            .await
        }
    };
    assert_eq!(
        some.get(&format!("/api/v1/workspaces/{b}/members"))
            .await
            .status,
        StatusCode::OK
    );

    let narrowed =
        narrow(json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read"]})).await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);
    assert_eq!(narrowed.body["workspace"], Value::Null);
    assert_eq!(narrowed.body["scopes"], json!(["read"]));
    assert_eq!(narrowed.body["access"]["workspaces"][0]["id"], json!(a));
    // The same token loses B at once, and writing.
    let gone = some.get(&format!("/api/v1/workspaces/{b}/members")).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(
        some.get(&format!("/api/v1/workspaces/{a}/members"))
            .await
            .status,
        StatusCode::OK
    );

    for (body, status, code) in [
        (
            json!({"access": "workspaces", "workspace_ids": [a, b], "scopes": ["read"]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"access": "workspaces", "all_workspaces": true, "scopes": ["read"]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"access": "full", "scopes": ["read"]}),
            StatusCode::BAD_REQUEST,
            "invalid_access",
        ),
        (
            json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read", "write"]}),
            StatusCode::BAD_REQUEST,
            "invalid_scope",
        ),
    ] {
        let refused = narrow(body.clone()).await;
        assert_eq!(refused.status, status, "{body}: {}", refused.body);
        assert_eq!(refused.code(), code, "{body}");
    }
    // Another's app is not there; a token may not narrow.
    let anothers = team
        .cy
        .send(
            Method::PUT,
            &format!("/api/v1/account/connected-apps/{grant}/access"),
            Some(json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read"]})),
        )
        .await;
    assert_eq!(anothers.status, StatusCode::NOT_FOUND, "{}", anothers.body);
    let full = connect(
        &app,
        &team.ada,
        json!({"access": "full"}),
        &["read", "write"],
    )
    .await;
    let by_token = send(
        &full,
        Method::PUT,
        &format!("/api/v1/account/connected-apps/{grant}/access"),
        Some(json!({"access": "workspaces", "workspace_ids": [a], "scopes": ["read"]})),
    )
    .await;
    assert_eq!(by_token.status, StatusCode::FORBIDDEN, "{}", by_token.body);
    assert_eq!(by_token.code(), "forbidden");
    // Full access lists the person's apps; narrowing it from full to every workspace holds
    // at once.
    let full_grant = apps(&team.ada)
        .await
        .into_iter()
        .find(|listed| listed["access"]["level"] == "full")
        .expect("listed")["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    assert_eq!(full.get("/api/v1/account/me").await.status, StatusCode::OK);
    let narrowed = team
        .ada
        .send(
            Method::PUT,
            &format!("/api/v1/account/connected-apps/{full_grant}/access"),
            Some(json!({"access": "workspaces", "all_workspaces": true, "scopes": ["read"]})),
        )
        .await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);
    assert_eq!(narrowed.body["access"]["all_workspaces"], true);
    let refused = full.get("/api/v1/account/me").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "token_bound");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn rest_through_oauth_follows_the_reach(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let a = team.workspace.clone();
    let b = workspace(&team.ada, "Ops").await;
    let c = workspace(&team.ada, "Lab").await;

    let some = connect(
        &app,
        &team.ada,
        json!({"workspace_ids": [a, b]}),
        &["read", "write"],
    )
    .await;
    let all = connect(
        &app,
        &team.ada,
        json!({"all_workspaces": true}),
        &["read", "write"],
    )
    .await;
    let full = connect(
        &app,
        &team.ada,
        json!({"access": "full"}),
        &["read", "write"],
    )
    .await;

    for (who, reaches_c, account) in [
        (&some, false, false),
        (&all, true, false),
        (&full, true, true),
    ] {
        let members = |ws: &str| format!("/api/v1/workspaces/{ws}/members");
        assert_eq!(who.get(&members(&a)).await.status, StatusCode::OK);
        assert_eq!(who.get(&members(&b)).await.status, StatusCode::OK);
        let in_c = who.get(&members(&c)).await;
        let want = if reaches_c {
            StatusCode::OK
        } else {
            StatusCode::NOT_FOUND
        };
        assert_eq!(in_c.status, want, "{}", in_c.body);
        let search_c = who
            .get(&format!("/api/v1/workspaces/{c}/search?query=x"))
            .await;
        assert_eq!(search_c.status, want, "{}", search_c.body);

        let listed = who.get("/api/v1/workspaces").await;
        let count = listed.body["workspaces"].as_array().expect("a list").len();
        assert_eq!(count, if reaches_c { 3 } else { 2 });
        assert_eq!(listed.body["can_create"], account);
        let me = who.get("/api/v1/account/me").await;
        let made = who
            .post("/api/v1/workspaces", json!({"name": "By a client"}))
            .await;
        let preferences = who.get("/api/v1/account/preferences").await;
        let invitations = who.get("/api/v1/account/invitations").await;
        let connected = who.get("/api/v1/account/connected-apps").await;
        let admin_route = who.get("/api/v1/admin/users").await;
        if account {
            assert_eq!(me.status, StatusCode::OK);
            assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
            assert_eq!(preferences.status, StatusCode::OK);
            assert_eq!(invitations.status, StatusCode::OK);
            assert_eq!(connected.status, StatusCode::OK);
            assert_eq!(admin_route.status, StatusCode::FORBIDDEN);
            assert_eq!(admin_route.code(), "forbidden", "not an instance admin");
        } else {
            for refused in [
                &me,
                &made,
                &preferences,
                &invitations,
                &connected,
                &admin_route,
            ] {
                assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
                assert_eq!(refused.code(), "token_bound");
            }
            assert!(
                me.body["error"]["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("full access")),
                "{}",
                me.body
            );
        }
        // Across workspaces: search and tasks keep to the reach.
        let searched = who.get("/api/v1/search?query=x").await;
        assert_eq!(searched.status, StatusCode::OK, "{}", searched.body);
        let tasks = who.get("/api/v1/tasks").await;
        assert_eq!(tasks.status, StatusCode::OK, "{}", tasks.body);
        let tasks_c = who.get(&format!("/api/v1/tasks?workspace_id={c}")).await;
        assert_eq!(tasks_c.status, want, "{}", tasks_c.body);
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn search_and_tasks_across_workspaces_find_in_each(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let a = team.workspace.clone();
    let b = workspace(&team.ada, "Ops").await;
    let c = workspace(&team.ada, "Lab").await;
    for (ws, title) in [
        (&a, "Quarterly A"),
        (&b, "Quarterly B"),
        (&c, "Quarterly C"),
    ] {
        let general = super::pages_tests::general(&team.ada, ws).await;
        super::pages_tests::create(&team.ada, ws, json!({"teamspace_id": general}), title).await;
    }
    let titles = |answer: &Answer| -> Vec<String> {
        let mut titles: Vec<String> = answer.body["results"]
            .as_array()
            .expect("results")
            .iter()
            .map(|hit| hit["page"]["title"].as_str().expect("a title").to_owned())
            .collect();
        titles.sort();
        titles
    };

    let session = team.ada.get("/api/v1/search?query=quarterly").await;
    assert_eq!(session.status, StatusCode::OK, "{}", session.body);
    assert_eq!(
        titles(&session),
        ["Quarterly A", "Quarterly B", "Quarterly C"]
    );
    let one = team
        .ada
        .get(&format!("/api/v1/search?query=quarterly&workspace_id={b}"))
        .await;
    assert_eq!(titles(&one), ["Quarterly B"]);
    let some = connect(&app, &team.ada, json!({"workspace_ids": [a, b]}), &["read"]).await;
    let found = some.get("/api/v1/search?query=quarterly").await;
    assert_eq!(titles(&found), ["Quarterly A", "Quarterly B"]);
    let outside = some
        .get(&format!("/api/v1/search?query=quarterly&workspace_id={c}"))
        .await;
    assert_eq!(outside.status, StatusCode::NOT_FOUND, "{}", outside.body);
    let tasks = team.ada.get("/api/v1/tasks").await;
    assert_eq!(tasks.status, StatusCode::OK, "{}", tasks.body);
    assert_eq!(tasks.body["tasks"], json!([]));
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn search_and_tasks_across_more_workspaces_than_they_cover_name_one(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let a = team.workspace.clone();
    // One more workspace than a read across them covers.
    for n in 0..neon_app::workspaces::MAX_SPAN {
        workspace(&team.ada, &format!("Space {n:03}")).await;
    }
    let full = connect(&app, &team.ada, json!({"access": "full"}), &["read"]).await;
    for path in ["/api/v1/search?query=plan", "/api/v1/tasks"] {
        for answer in [team.ada.get(path).await, full.get(path).await] {
            assert_eq!(
                answer.status,
                StatusCode::BAD_REQUEST,
                "{path}: {}",
                answer.body
            );
            let error = &answer.body["error"];
            assert_eq!(error["code"], "workspace_required", "{path}");
            let named = error["workspaces"].as_array().expect("named");
            assert_eq!(named.len(), 20, "{path}");
            assert_eq!(named[0], json!({"id": a, "name": "Design"}), "{path}");
        }
        // Named, it reads.
        let separator = if path.contains('?') { '&' } else { '?' };
        let one = team
            .ada
            .get(&format!("{path}{separator}workspace_id={a}"))
            .await;
        assert_eq!(one.status, StatusCode::OK, "{path}: {}", one.body);
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn full_access_gets_403_on_each_browser_only_route(pool: PgPool) {
    let state = state(pool).await;
    admin(&state).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let root = Browser::sign_in(&app, "admin@example.com").await;
    let ws = team.workspace.clone();
    let scout = agent(&team.ada, &ws, "Scout").await;
    let made = team
        .ada
        .post(
            &format!("/api/v1/workspaces/{ws}/agents/{scout}/tokens"),
            json!({"name": "ci", "scopes": ["read"]}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    let agent_token = made.body["api_token"]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let api = team
        .ada
        .post(
            "/api/v1/account/tokens",
            json!({"name": "laptop", "scopes": ["read"]}),
        )
        .await;
    assert_eq!(api.status, StatusCode::CREATED, "{}", api.body);
    let api_token = api.body["api_token"]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let full = connect(
        &app,
        &team.ada,
        json!({"access": "full"}),
        &["read", "write", "admin"],
    )
    .await;
    let grant = apps(&team.ada).await[0]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let sessions = team.ada.get("/api/v1/account/sessions").await;
    let session = sessions.body["sessions"][0]["id"]
        .as_str()
        .expect("a session")
        .to_owned();
    let client = register(&app, &[REDIRECT]).await;
    let consent = request(&client, &verifier('v'), None);

    let routes: Vec<(Method, String, Option<Value>)> = vec![
        (
            Method::POST,
            "/api/v1/account/password".into(),
            Some(json!({"current_password": "x", "new_password": "a long new passphrase"})),
        ),
        (Method::GET, "/api/v1/account/sessions".into(), None),
        (Method::DELETE, "/api/v1/account/sessions".into(), None),
        (
            Method::DELETE,
            format!("/api/v1/account/sessions/{session}"),
            None,
        ),
        (
            Method::POST,
            "/api/v1/account/tokens".into(),
            Some(json!({"name": "more", "scopes": ["read"]})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/account/tokens/{api_token}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/workspaces/{ws}/agents/{scout}/tokens"),
            Some(json!({"name": "more", "scopes": ["read"]})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/workspaces/{ws}/agents/{scout}/tokens/{agent_token}"),
            None,
        ),
        (
            Method::POST,
            "/api/v1/oauth/consent".into(),
            Some(consent.clone()),
        ),
        (
            Method::POST,
            "/api/v1/oauth/consent/approve".into(),
            Some(json!({"request": consent, "all_workspaces": true, "scopes": ["read"]})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/account/connected-apps/{grant}"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/account/connected-apps/{grant}/access"),
            Some(json!({"access": "full", "scopes": ["read"]})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/workspaces/{ws}"),
            Some(json!({"confirm_name": "Design"})),
        ),
        (
            Method::POST,
            format!("/api/v1/workspaces/{ws}/transfer"),
            Some(json!({"user_id": id(&team.bob.get("/api/v1/account/me").await)})),
        ),
    ];
    for (method, uri, body) in &routes {
        let refused = send(&full, method.clone(), uri, body.clone()).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{method} {uri}: {}",
            refused.body
        );
        assert_eq!(refused.code(), "forbidden", "{method} {uri}");
    }

    // An instance admin's full access with the admin scope does the admin pages' work, but
    // what only a browser does.
    let root_full = connect(
        &app,
        &root,
        json!({"access": "full"}),
        &["read", "write", "admin"],
    )
    .await;
    assert_eq!(
        root_full.get("/api/v1/admin/users").await.status,
        StatusCode::OK
    );
    let cy = id(&team.cy.get("/api/v1/account/me").await);
    let admin_routes: Vec<(Method, String, Option<Value>)> = vec![
        (
            Method::POST,
            "/api/v1/admin/users".into(),
            Some(json!({"email": "new@example.com", "password": "a long passphrase here"})),
        ),
        (
            Method::PATCH,
            format!("/api/v1/admin/users/{cy}"),
            Some(json!({"disabled": true})),
        ),
        (
            Method::PATCH,
            "/api/v1/admin/settings".into(),
            Some(json!({"changes": {"oauth.full_access": false}})),
        ),
        (
            Method::POST,
            "/api/v1/admin/mail/test".into(),
            Some(json!({"to": "someone@example.org"})),
        ),
        (
            Method::POST,
            "/api/v1/admin/updates/apply".into(),
            Some(json!({"version": "9.9.9"})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/admin/workspaces/{ws}"),
            None,
        ),
    ];
    for (method, uri, body) in &admin_routes {
        let refused = send(&root_full, method.clone(), uri, body.clone()).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{method} {uri}: {}",
            refused.body
        );
        assert_eq!(refused.code(), "forbidden", "{method} {uri}");
    }
    // Nothing of it changed: the workspace, the apps, the sessions, the setting.
    assert_eq!(
        team.ada
            .get(&format!("/api/v1/workspaces/{ws}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(apps(&team.ada).await.len(), 1);
    assert_eq!(
        team.ada.get("/api/v1/account/me").await.status,
        StatusCode::OK
    );
    assert_eq!(full.get("/api/v1/whoami").await.status, StatusCode::OK);
    let _ = call(&app, Method::GET, "/api/v1/meta", &[], None).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_bound_api_token_may_create_no_workspace_and_says_so(pool: PgPool) {
    let state = state(pool).await;
    let app = router(state.clone(), false);
    let team = team(&state, &app).await;
    let made = team
        .ada
        .post(
            "/api/v1/account/tokens",
            json!({"name": "bound", "scopes": ["read", "write"], "workspace_id": team.workspace}),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);
    let secret = made.body["token"].as_str().expect("a secret");
    let bound = Bearer::new(&app, format!("Bearer {secret}"));
    let listed = bound.get("/api/v1/workspaces").await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(listed.body["can_create"], false);
    assert_eq!(bound.get("/api/v1/whoami").await.body.get("access"), None);
}
