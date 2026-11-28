//! OAuth access levels: workspace access to some workspaces or to every one, and full access.
//! What each reaches, through every use case a connection calls, never past the person's live
//! memberships and roles; what stays at a browser; narrowing; and refresh tokens that never
//! widen.

use crate::support;

use std::sync::Arc;

use neon_app::auth::AuthError;
use neon_app::crypto::pkce_challenge;
use neon_app::databases::{NewDatabase, NewProperty, NewRow, PropertySpec};
use neon_app::notifications::{InboxError, InboxQuery, InboxService};
use neon_app::oauth::{Approval, IssuedTokens, Narrowing, OAuthError, OAuthService, TokenRequest};
use neon_app::pages::{Location, NewPage, PageError};
use neon_app::search::{SearchInput, SearchService};
use neon_app::workspaces::{NewWorkspace, WorkspaceError, WorkspaceUpdate};
use neon_domain::auth::{Principal, Scope, WorkspaceScope};
use neon_domain::databases::PropertyKind;
use neon_domain::notifications::NotificationKind;
use neon_domain::oauth::{
    AccessChoice, AuthorizationRequest, ClientMetadata, Endpoints, Identity, InvalidAccess, Level,
};
use neon_domain::pages::Placement;
use neon_domain::workspaces::WorkspaceRole;
use serde_json::json;
use sqlx::PgPool;
use support::{Harness, IP, envelope};
use url::Url;
use uuid::Uuid;

const REDIRECT: &str = "http://127.0.0.1:43110/callback";

fn endpoints() -> Endpoints {
    Endpoints::new("https://neon.example.com")
}

fn verifier() -> String {
    "q".repeat(50)
}

/// Ada owns A, B and C, with Bea a member of each; Dan owns D, which neither is in. Each of
/// A, B and C holds a page titled "Quarterly <name>", and a database whose one row Bea
/// assigns to Ada, which tells Ada's inbox; Dan has invited Ada to D.
struct World {
    h: Harness,
    oauth: OAuthService,
    search: SearchService,
    inbox: InboxService,
    ada: Principal,
    bea: Principal,
    dan: Principal,
    a: Uuid,
    b: Uuid,
    c: Uuid,
    d: Uuid,
    /// The page of each of A, B and C, in that order.
    pages: [Uuid; 3],
    request: AuthorizationRequest,
    client: Uuid,
}

async fn world(pool: PgPool) -> World {
    let h = Harness::new(pool).await;
    let oauth = OAuthService::builder(h.pool.clone(), Arc::clone(&h.settings))
        .clock(h.time.clock())
        .limiter(h.limiter.clone())
        .access_changes(h.changes.clone())
        .build();
    let search = SearchService::builder(h.pool.clone())
        .clock(h.time.clock())
        .build();
    let inbox = InboxService::new(h.pages.clone(), h.mail.clone(), envelope());
    let ada = h.person("ada@example.com").await;
    let bea = h.person("bea@example.com").await;
    let dan = h.person("dan@example.com").await;
    let mut ids = Vec::new();
    let mut pages = Vec::new();
    for name in ["A", "B", "C"] {
        let id = h.workspace(&ada, name).await.workspace.id;
        h.bring_in(&ada, id, &bea, WorkspaceRole::Member).await;
        pages.push(page(&h, &ada, id, &format!("Quarterly {name}")).await);
        assign(&h, &bea, id, &ada, &format!("Task {name}")).await;
        ids.push(id);
    }
    let d = h.workspace(&dan, "D").await.workspace.id;
    h.workspaces
        .invite(&dan, d, ada.user.address(), WorkspaceRole::Member)
        .await
        .expect("invited");
    let client = oauth
        .register(
            &ClientMetadata {
                client_name: Some("Example CLI".into()),
                redirect_uris: Some(vec![REDIRECT.into()]),
                ..ClientMetadata::default()
            },
            IP,
        )
        .await
        .expect("registers")
        .id;
    World {
        oauth,
        search,
        inbox,
        ada,
        bea,
        dan,
        a: ids[0],
        b: ids[1],
        c: ids[2],
        d,
        pages: [pages[0], pages[1], pages[2]],
        request: AuthorizationRequest {
            response_type: Some("code".into()),
            client_id: Some(client.to_string()),
            redirect_uri: Some(REDIRECT.into()),
            code_challenge: Some(pkce_challenge(&verifier())),
            code_challenge_method: Some("S256".into()),
            scope: None,
            state: None,
            resource: None,
        },
        client,
        h,
    }
}

async fn general(h: &Harness, who: &Principal, workspace_id: Uuid) -> Uuid {
    h.workspaces
        .list_teamspaces(who, workspace_id)
        .await
        .expect("listed")
        .teamspaces[0]
        .teamspace
        .id
}

async fn page(h: &Harness, by: &Principal, workspace_id: Uuid, title: &str) -> Uuid {
    let general = general(h, by, workspace_id).await;
    h.pages
        .create_page(
            by,
            workspace_id,
            Location::Teamspace(general),
            Placement::Last,
            NewPage {
                title: title.to_owned(),
                ..NewPage::default()
            },
        )
        .await
        .expect("made")
        .page
        .id
}

/// A database in the workspace's general teamspace whose one row `by` assigns to `to`.
async fn assign(h: &Harness, by: &Principal, workspace_id: Uuid, to: &Principal, title: &str) {
    let general = general(h, by, workspace_id).await;
    let database = h
        .databases
        .create_database(
            by,
            workspace_id,
            Location::Teamspace(general),
            Placement::Last,
            NewDatabase {
                title: "Tasks".to_owned(),
                icon: None,
                inline: false,
            },
        )
        .await
        .expect("made")
        .page
        .page
        .id;
    let owner = h
        .databases
        .add_property(
            by,
            database,
            NewProperty {
                name: "Owner".to_owned(),
                spec: PropertySpec {
                    kind: PropertyKind::Person,
                    number_format: None,
                    currency: None,
                    prefix: None,
                },
                options: None,
                placement: Placement::Last,
            },
        )
        .await
        .expect("added");
    let values = json!({"Name": title, owner.id.to_string(): [to.user.id]});
    h.databases
        .create_row(
            by,
            database,
            NewRow {
                values: values.as_object().cloned().expect("an object"),
                ..NewRow::default()
            },
        )
        .await
        .expect("a row");
}

fn some(ids: &[Uuid]) -> AccessChoice {
    AccessChoice {
        level: Level::Workspaces,
        all_workspaces: false,
        workspace_ids: ids.to_vec(),
    }
}

fn every() -> AccessChoice {
    AccessChoice {
        level: Level::Workspaces,
        all_workspaces: true,
        workspace_ids: Vec::new(),
    }
}

fn full() -> AccessChoice {
    AccessChoice {
        level: Level::Full,
        all_workspaces: false,
        workspace_ids: Vec::new(),
    }
}

fn texts(scopes: &[&str]) -> Vec<String> {
    scopes.iter().map(|scope| (*scope).to_owned()).collect()
}

impl World {
    /// Approves `choice` for `person` as `identity`, with `scopes`, and gives the code.
    async fn approve(
        &self,
        person: &Principal,
        identity: Identity,
        choice: AccessChoice,
        scopes: &[&str],
    ) -> Result<String, OAuthError> {
        self.approve_for(self.client, person, identity, choice, scopes)
            .await
    }

    /// Approves `choice` for `client`.
    async fn approve_for(
        &self,
        client: Uuid,
        person: &Principal,
        identity: Identity,
        choice: AccessChoice,
        scopes: &[&str],
    ) -> Result<String, OAuthError> {
        let request = AuthorizationRequest {
            client_id: Some(client.to_string()),
            ..self.request.clone()
        };
        let back = self
            .oauth
            .approve(
                person,
                &request,
                &Approval {
                    identity,
                    access: choice,
                    scopes: texts(scopes),
                },
                &endpoints(),
            )
            .await?;
        let url = Url::parse(&back).expect("an address");
        Ok(url
            .query_pairs()
            .find(|(key, _)| key == "code")
            .map(|(_, code)| code.into_owned())
            .expect("a code"))
    }

    /// Connects the client for `person` with `choice`, and gives its tokens and the
    /// principal of its access token.
    async fn connect(
        &self,
        person: &Principal,
        choice: AccessChoice,
        scopes: &[&str],
    ) -> (IssuedTokens, Principal) {
        self.connect_for(self.client, person, choice, scopes).await
    }

    /// Connects `client` for `person` with `choice`, as [`connect`](Self::connect) does its
    /// own.
    async fn connect_for(
        &self,
        client: Uuid,
        person: &Principal,
        choice: AccessChoice,
        scopes: &[&str],
    ) -> (IssuedTokens, Principal) {
        let code = self
            .approve_for(client, person, Identity::Person, choice, scopes)
            .await
            .expect("approved");
        let tokens = self
            .oauth
            .token(
                &TokenRequest {
                    grant_type: Some("authorization_code".into()),
                    client_id: Some(client.to_string()),
                    code: Some(code),
                    redirect_uri: Some(REDIRECT.into()),
                    code_verifier: Some(verifier()),
                    ..TokenRequest::default()
                },
                &endpoints(),
            )
            .await
            .expect("issued");
        let principal = self.principal(&tokens).await.expect("works");
        (tokens, principal)
    }

    /// Another client, registered from elsewhere.
    async fn another_client(&self, name: &str) -> Uuid {
        self.oauth
            .register(
                &ClientMetadata {
                    client_name: Some(name.into()),
                    redirect_uris: Some(vec![REDIRECT.into()]),
                    ..ClientMetadata::default()
                },
                "198.51.100.9",
            )
            .await
            .expect("registers")
            .id
    }

    async fn principal(&self, tokens: &IssuedTokens) -> Result<Principal, AuthError> {
        self.h
            .auth
            .authenticate_token(tokens.access_token.expose())
            .await
    }

    async fn refresh(&self, tokens: &IssuedTokens) -> Result<IssuedTokens, OAuthError> {
        self.oauth
            .token(
                &TokenRequest {
                    grant_type: Some("refresh_token".into()),
                    client_id: Some(self.client.to_string()),
                    refresh_token: Some(tokens.refresh_token.expose().to_owned()),
                    ..TokenRequest::default()
                },
                &endpoints(),
            )
            .await
    }

    /// Whether `who` reads the page of each of A, B and C.
    async fn reads(&self, who: &Principal) -> [bool; 3] {
        let mut seen = [false; 3];
        for (index, page) in self.pages.iter().enumerate() {
            seen[index] = match self.h.pages.page(who, *page).await {
                Ok(_) => true,
                Err(PageError::NotFound(_)) => false,
                Err(other) => panic!("{other:?}"),
            };
        }
        seen
    }

    /// The workspaces `who` lists, by id.
    async fn listed(&self, who: &Principal) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = self
            .h
            .workspaces
            .list_workspaces(who)
            .await
            .expect("listed")
            .into_iter()
            .map(|(workspace, _)| workspace.id)
            .collect();
        ids.sort();
        ids
    }

    async fn grant_of(&self, person: &Principal, wide: bool) -> Uuid {
        self.oauth
            .connected_apps(person)
            .await
            .expect("listed")
            .into_iter()
            .find(|app| app.workspace.is_none() == wide)
            .expect("a grant")
            .grant
            .id
    }
}

fn sorted(mut ids: Vec<Uuid>) -> Vec<Uuid> {
    ids.sort();
    ids
}

fn hidden<T: std::fmt::Debug, E: std::fmt::Debug>(result: Result<T, E>) {
    let text = format!("{result:?}");
    assert!(text.contains("NotFound"), "expected not found, got {text}");
}

fn token_bound<T: std::fmt::Debug, E: std::fmt::Debug>(result: Result<T, E>) {
    let text = format!("{result:?}");
    assert!(
        text.contains("TokenBound"),
        "expected token_bound, got {text}"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_existing_grant_keeps_its_one_workspace_and_its_behaviour(pool: PgPool) {
    let w = world(pool).await;
    let (_, one) = w
        .connect(&w.ada, AccessChoice::one(w.a), &["read", "write"])
        .await;

    assert_eq!(one.single_workspace(), Some(w.a));
    assert!(!one.account_wide());
    assert_eq!(w.reads(&one).await, [true, false, false]);
    assert_eq!(w.listed(&one).await, [w.a]);
    // An owner's token without the admin scope manages nothing.
    let (_, role) =
        w.h.workspaces
            .list_workspaces(&one)
            .await
            .expect("listed")
            .remove(0);
    assert_eq!(role, WorkspaceRole::Member);
    token_bound(
        w.h.workspaces
            .create_workspace(&one, NewWorkspace::default())
            .await,
    );
    assert!(!w.h.workspaces.may_create_workspace(&one));
    let apps = w.oauth.connected_apps(&w.ada).await.expect("listed");
    assert_eq!(
        apps[0].workspace.as_ref().map(|named| named.id),
        Some(w.a),
        "it names its workspace, as before"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn workspace_access_to_two_workspaces_reaches_those_alone(pool: PgPool) {
    let w = world(pool).await;
    let (_, two) = w
        .connect(&w.ada, some(&[w.a, w.b]), &["read", "write"])
        .await;

    assert_eq!(two.single_workspace(), None);
    assert!(!two.account_wide());
    assert_eq!(w.reads(&two).await, [true, true, false]);
    assert_eq!(w.listed(&two).await, sorted(vec![w.a, w.b]));
    // C answers as a workspace that is not there, everywhere.
    hidden(w.h.workspaces.workspace(&two, w.c).await);
    hidden(w.h.workspaces.admits(&two, w.c).await);
    hidden(w.h.workspaces.list_members(&two, w.c).await);
    hidden(w.h.workspaces.list_teamspaces(&two, w.c).await);
    hidden(w.h.pages.recent_pages(&two, w.c, 10).await);
    hidden(w.h.databases.tasks(&two, w.c).await);
    hidden(w.h.pages.workspace_of_page(&two, w.pages[2]).await);
    let general_c = general(&w.h, &w.ada, w.c).await;
    hidden(w.h.workspaces.workspace_of_teamspace(&two, general_c).await);
    assert_eq!(
        w.h.pages
            .workspace_of_page(&two, w.pages[1])
            .await
            .expect("found"),
        w.b
    );
    hidden(
        w.h.pages
            .create_page(
                &two,
                w.c,
                Location::Teamspace(general_c),
                Placement::Last,
                NewPage::default(),
            )
            .await,
    );
    // An unknown workspace answers the same.
    hidden(w.h.workspaces.workspace(&two, Uuid::now_v7()).await);
    // The account's own use cases refuse it.
    token_bound(w.h.workspaces.my_invitations(&two).await);
    token_bound(w.h.auth.preferences(&two).await);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn every_workspace_reaches_one_joined_later(pool: PgPool) {
    let w = world(pool).await;
    let (_, all) = w.connect(&w.ada, every(), &["read"]).await;
    assert_eq!(all.workspace_scope(), Some(&WorkspaceScope::All));
    assert_eq!(w.reads(&all).await, [true, true, true]);
    let dans = page(&w.h, &w.dan, w.d, "Dan's notes").await;
    hidden(w.h.pages.page(&all, dans).await);

    let invitation =
        w.h.workspaces
            .my_invitations(&w.ada)
            .await
            .expect("listed")
            .remove(0);
    w.h.workspaces
        .accept_invitation(&w.ada, invitation.invitation.id)
        .await
        .expect("joined");

    let all = w.h.auth.refresh(&all).await.expect("holds");
    w.h.pages.page(&all, dans).await.expect("reached at once");
    assert_eq!(w.listed(&all).await.len(), 4);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn full_access_makes_a_workspace_and_reads_the_inbox_with_invitations(pool: PgPool) {
    let w = world(pool).await;
    let (_, full) = w.connect(&w.ada, full(), &["read", "write"]).await;
    assert!(full.account_wide() && full.via_grant().is_some());
    assert!(w.h.workspaces.may_create_workspace(&full));

    let made =
        w.h.workspaces
            .create_workspace(
                &full,
                NewWorkspace {
                    name: "Made by a client".to_owned(),
                    ..NewWorkspace::default()
                },
            )
            .await
            .expect("made");
    assert_eq!(made.role, WorkspaceRole::Owner);
    assert!(w.listed(&full).await.contains(&made.workspace.id));

    let kinds: Vec<NotificationKind> = w
        .inbox
        .inbox(&full, InboxQuery::default())
        .await
        .expect("read")
        .notifications
        .into_iter()
        .map(|shown| shown.notification.kind)
        .collect();
    assert!(kinds.contains(&NotificationKind::Invitation), "{kinds:?}");
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == NotificationKind::Assigned)
            .count(),
        3
    );
    assert_eq!(
        w.h.workspaces
            .my_invitations(&full)
            .await
            .expect("listed")
            .len(),
        1
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn full_access_is_refused_each_browser_only_action(pool: PgPool) {
    let w = world(pool).await;
    let (_, full) = w.connect(&w.ada, full(), &["read", "write", "admin"]).await;
    let (session, _) = w.h.sign_in("ada@example.com").await;
    let (_, token) =
        w.h.auth
            .create_api_token(&w.ada, "laptop", None, &[Scope::Read], None)
            .await
            .expect("made");
    let scout = w.h.agent(&w.ada, w.a, "Scout").await;
    let (_, agent_token) = w.h.agent_token(&w.ada, &scout, &[Scope::Read]).await;
    let hash_before: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(w.ada.user.id)
        .fetch_one(&w.h.pool)
        .await
        .expect("read");
    let forbidden = |result: String| {
        assert!(result.contains("Forbidden"), "expected forbidden: {result}");
    };

    forbidden(format!(
        "{:?}",
        w.h.auth
            .change_password(
                &full,
                &support::secret(support::PASSWORD),
                &support::secret("another long passphrase")
            )
            .await
    ));
    forbidden(format!("{:?}", w.h.auth.list_sessions(&full).await));
    let session_id = session.session_id().expect("a session");
    forbidden(format!(
        "{:?}",
        w.h.auth.revoke_session(&full, session_id).await
    ));
    forbidden(format!("{:?}", w.h.auth.revoke_other_sessions(&full).await));
    forbidden(format!(
        "{:?}",
        w.h.auth
            .create_api_token(&full, "more", None, &[Scope::Read], None)
            .await
    ));
    forbidden(format!(
        "{:?}",
        w.h.auth.revoke_api_token(&full, token.id).await
    ));
    forbidden(format!(
        "{:?}",
        w.approve(&full, Identity::Person, every(), &["read"]).await
    ));
    let grant = w.grant_of(&w.ada, true).await;
    forbidden(format!("{:?}", w.oauth.disconnect_app(&full, grant).await));
    forbidden(format!(
        "{:?}",
        w.oauth
            .narrow_app(
                &full,
                grant,
                &Narrowing {
                    access: some(&[w.a]),
                    scopes: texts(&["read"]),
                },
            )
            .await
    ));
    forbidden(format!(
        "{:?}",
        w.h.workspaces.delete_workspace(&full, w.c, "C").await
    ));
    forbidden(format!(
        "{:?}",
        w.h.workspaces
            .transfer_ownership(&full, w.c, w.bea.user.id)
            .await
    ));
    forbidden(format!(
        "{:?}",
        w.h.agents
            .create_agent_token(&full, w.a, scout.id, "more", None, &[Scope::Read])
            .await
    ));
    forbidden(format!(
        "{:?}",
        w.h.agents
            .revoke_agent_token(&full, w.a, scout.id, agent_token_id(&w, scout.id).await)
            .await
    ));

    // Nothing changed.
    let hash_after: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(w.ada.user.id)
        .fetch_one(&w.h.pool)
        .await
        .expect("read");
    assert_eq!(hash_before, hash_after);
    w.h.auth.refresh(&session).await.expect("the session holds");
    assert!(w.h.auth.refresh(&agent_token).await.is_ok());
    assert_eq!(
        w.h.auth
            .list_api_tokens(&w.ada)
            .await
            .expect("listed")
            .len(),
        1
    );
    assert_eq!(
        w.oauth.connected_apps(&w.ada).await.expect("listed").len(),
        1
    );
    w.h.workspaces
        .workspace(&w.ada, w.c)
        .await
        .expect("still there");
    w.h.auth.refresh(&full).await.expect("the token holds");
}

async fn agent_token_id(w: &World, agent: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM api_tokens WHERE user_id = $1")
        .bind(agent)
        .fetch_one(&w.h.pool)
        .await
        .expect("a token")
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_instance_admins_full_access_does_admin_work_only_with_the_admin_scope(pool: PgPool) {
    let w = world(pool).await;
    let admin = w.h.admin().await;
    let (_, with) = w.connect(&admin, full(), &["read", "admin"]).await;
    assert!(with.is_admin());
    let other = OAuthService::builder(w.h.pool.clone(), Arc::clone(&w.h.settings)).build();
    let client = other
        .register(
            &ClientMetadata {
                client_name: Some("Second".into()),
                redirect_uris: Some(vec![REDIRECT.into()]),
                ..ClientMetadata::default()
            },
            "198.51.100.9",
        )
        .await
        .expect("registers");
    let w2 = World {
        request: AuthorizationRequest {
            client_id: Some(client.id.to_string()),
            ..w.request.clone()
        },
        client: client.id,
        ..w
    };
    let (_, without) = w2.connect(&admin, full(), &["read", "write"]).await;
    assert!(!without.is_admin());
    let (_, all) = w2.connect(&admin, every(), &["read", "admin"]).await;
    assert!(!all.is_admin(), "every workspace is not the instance");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_oauth_token_manages_a_workspace_only_with_admin_at_every_level(pool: PgPool) {
    let w = world(pool).await;
    let rename = |name: &str| WorkspaceUpdate {
        name: Some(name.to_owned()),
        ..WorkspaceUpdate::default()
    };
    for (index, choice) in [some(&[w.a, w.b]), every(), full()].into_iter().enumerate() {
        let (_, writer) = w.connect(&w.ada, choice.clone(), &["read", "write"]).await;
        let refused =
            w.h.workspaces
                .update_workspace(&writer, w.a, rename("Renamed"))
                .await;
        assert!(
            matches!(refused, Err(WorkspaceError::Forbidden(_))),
            "{choice:?}: {refused:?}"
        );
        let (_, admin) = w
            .connect(&w.ada, choice.clone(), &["read", "write", "admin"])
            .await;
        w.h.workspaces
            .update_workspace(&admin, w.a, rename(&format!("Renamed {index}")))
            .await
            .unwrap_or_else(|error| panic!("{choice:?}: {error}"));
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn removing_the_person_from_a_workspace_takes_it_from_every_connection_at_once(pool: PgPool) {
    let w = world(pool).await;
    let (_, two) = w.connect(&w.bea, some(&[w.a, w.b]), &["read"]).await;
    let other = w.another_client("Other").await;
    let (_, all) = w.connect_for(other, &w.bea, every(), &["read"]).await;
    for who in [&two, &all] {
        assert_eq!(w.reads(who).await, [true, true, w.reads(who).await[2]]);
    }

    w.h.changes.take();
    w.h.workspaces
        .remove_member(&w.ada, w.b, w.bea.user.id)
        .await
        .expect("removed");

    for who in [&two, &all] {
        let fresh = w.h.auth.refresh(who).await.expect("still works in A");
        let seen = w.reads(&fresh).await;
        assert!(seen[0] && !seen[1], "{seen:?}");
    }
    // Removed from A too, the grant of A and B reaches nothing it is in, and stops.
    w.h.workspaces
        .remove_member(&w.ada, w.a, w.bea.user.id)
        .await
        .expect("removed");
    assert!(matches!(
        w.h.auth.refresh(&two).await,
        Err(AuthError::Unauthenticated)
    ));
    w.h.auth
        .refresh(&all)
        .await
        .expect("every workspace stays, in C");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn narrowing_applies_to_every_token_at_once_and_a_refresh_keeps_it(pool: PgPool) {
    let w = world(pool).await;
    let (tokens, two) = w
        .connect(&w.ada, some(&[w.a, w.b]), &["read", "write"])
        .await;
    let grant = w.grant_of(&w.ada, true).await;

    w.h.changes.take();
    let narrowed = w
        .oauth
        .narrow_app(
            &w.ada,
            grant,
            &Narrowing {
                access: some(&[w.a]),
                scopes: texts(&["read"]),
            },
        )
        .await
        .expect("narrowed");
    assert_eq!(narrowed.workspace, None, "it keeps no workspace of its own");
    assert_eq!(
        narrowed
            .workspaces
            .iter()
            .map(|named| named.id)
            .collect::<Vec<_>>(),
        [w.a]
    );
    assert_eq!(
        w.h.changes.take(),
        [neon_app::pages::AccessChange::Account {
            user_id: w.ada.user.id
        }]
    );

    let now = w.principal(&tokens).await.expect("still works");
    assert_eq!(w.reads(&now).await, [true, false, false]);
    assert_eq!(now.scopes(), [Scope::Read]);
    assert_eq!(now.single_workspace(), Some(w.a));
    drop(two);
    let refreshed = w.refresh(&tokens).await.expect("refreshed");
    let after = w.principal(&refreshed).await.expect("works");
    assert_eq!(after.single_workspace(), Some(w.a));
    assert_eq!(refreshed.scopes, [Scope::Read]);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_refresh_never_widens_after_a_wider_consent(pool: PgPool) {
    let w = world(pool).await;
    let (first, _) = w.connect(&w.ada, some(&[w.a, w.b]), &["read"]).await;
    let (second, all) = w.connect(&w.ada, every(), &["read", "write"]).await;
    assert_eq!(all.workspace_scope(), Some(&WorkspaceScope::All));

    // The same wider grant, which the first tokens came from: they keep what they had.
    let refreshed = w.refresh(&first).await.expect("refreshed");
    let kept = w.principal(&refreshed).await.expect("works");
    assert_eq!(
        kept.workspace_scope(),
        Some(&WorkspaceScope::Only([w.a, w.b].into()))
    );
    assert_eq!(refreshed.scopes, [Scope::Read]);
    assert_eq!(w.reads(&kept).await, [true, true, false]);
    w.principal(&second).await.expect("the wider tokens work");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn narrowing_never_widens_and_needs_a_browser_session(pool: PgPool) {
    let w = world(pool).await;
    let (_, one) = w.connect(&w.ada, some(&[w.a, w.b]), &["read"]).await;
    let grant = w.grant_of(&w.ada, true).await;
    w.oauth
        .narrow_app(
            &w.ada,
            grant,
            &Narrowing {
                access: some(&[w.a]),
                scopes: texts(&["read"]),
            },
        )
        .await
        .expect("narrowed");

    for (access, scopes) in [
        (some(&[w.a, w.b]), &["read"][..]),
        (every(), &["read"][..]),
        (full(), &["read"][..]),
    ] {
        let wider = w
            .oauth
            .narrow_app(
                &w.ada,
                grant,
                &Narrowing {
                    access: access.clone(),
                    scopes: texts(scopes),
                },
            )
            .await;
        assert!(
            matches!(wider, Err(OAuthError::Access(InvalidAccess::Wider))),
            "{access:?}: {wider:?}"
        );
    }
    let scope = w
        .oauth
        .narrow_app(
            &w.ada,
            grant,
            &Narrowing {
                access: some(&[w.a]),
                scopes: texts(&["read", "write"]),
            },
        )
        .await;
    assert!(matches!(scope, Err(OAuthError::Scopes(_))), "{scope:?}");
    let unknown = w
        .oauth
        .narrow_app(
            &w.ada,
            grant,
            &Narrowing {
                access: some(&[Uuid::now_v7()]),
                scopes: texts(&["read"]),
            },
        )
        .await;
    assert!(
        matches!(unknown, Err(OAuthError::NotFound(_))),
        "{unknown:?}"
    );
    let by_token = w
        .oauth
        .narrow_app(
            &one,
            grant,
            &Narrowing {
                access: some(&[w.a]),
                scopes: texts(&["read"]),
            },
        )
        .await;
    assert!(
        matches!(by_token, Err(OAuthError::Forbidden(_))),
        "{by_token:?}"
    );
    let anothers = w
        .oauth
        .narrow_app(
            &w.bea,
            grant,
            &Narrowing {
                access: some(&[w.a]),
                scopes: texts(&["read"]),
            },
        )
        .await;
    assert!(
        matches!(anothers, Err(OAuthError::NotFound(_))),
        "{anothers:?}"
    );
    let app = w
        .oauth
        .connected_apps(&w.ada)
        .await
        .expect("listed")
        .remove(0);
    assert_eq!(app.workspaces.len(), 1, "unchanged by the refusals");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_consent_naming_a_workspace_not_theirs_is_not_found(pool: PgPool) {
    let w = world(pool).await;
    for choice in [
        AccessChoice::one(w.d),
        some(&[w.a, w.d]),
        some(&[Uuid::now_v7()]),
    ] {
        let refused = w.approve(&w.ada, Identity::Person, choice, &["read"]).await;
        assert!(
            matches!(refused, Err(OAuthError::NotFound("no such workspace"))),
            "{refused:?}"
        );
    }
    for choice in [
        some(&[]),
        AccessChoice {
            workspace_ids: vec![w.a],
            ..every()
        },
        AccessChoice {
            workspace_ids: vec![w.a],
            ..full()
        },
    ] {
        let refused = w.approve(&w.ada, Identity::Person, choice, &["read"]).await;
        assert!(
            matches!(&refused, Err(error) if error.code() == "invalid_access"),
            "{refused:?}"
        );
    }
    // Admin only where a workspace ticked is managed: Bea manages none.
    let refused = w
        .approve(&w.bea, Identity::Person, some(&[w.a]), &["read", "admin"])
        .await;
    assert!(matches!(refused, Err(OAuthError::Scopes(_))), "{refused:?}");
    w.approve(&w.bea, Identity::Person, every(), &["read", "admin"])
        .await
        .expect("every workspace may hold one Bea manages later");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn full_access_is_refused_while_turned_off_and_its_grants_stop_until_it_is_on(pool: PgPool) {
    let w = world(pool).await;
    let (tokens, _) = w.connect(&w.ada, full(), &["read"]).await;
    let (other, _) = w.connect(&w.ada, AccessChoice::one(w.a), &["read"]).await;

    w.h.set("oauth.full_access", json!(false)).await;
    let refused = w.approve(&w.ada, Identity::Person, full(), &["read"]).await;
    assert!(
        matches!(refused, Err(OAuthError::Access(InvalidAccess::FullOff))),
        "{refused:?}"
    );
    assert!(matches!(
        w.principal(&tokens).await,
        Err(AuthError::Unauthenticated)
    ));
    assert!(w.refresh(&tokens).await.is_err(), "nor does it refresh");
    w.principal(&other)
        .await
        .expect("workspace access works on");
    let consent = w
        .oauth
        .consent(&w.ada, &w.request, &endpoints())
        .await
        .expect("offered");
    let offer = consent.person_access.expect("acting as the person");
    assert_eq!(offer.full_access_scopes, None);

    w.h.set("oauth.full_access", json!(true)).await;
    w.principal(&tokens).await.expect("works again");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_agent_cannot_be_given_several_workspaces_all_or_full_access(pool: PgPool) {
    let w = world(pool).await;
    let scout = w.h.agent(&w.ada, w.a, "Scout").await;
    for choice in [some(&[w.a, w.b]), every(), full(), some(&[])] {
        let refused = w
            .approve(&w.ada, Identity::Agent(scout.id), choice.clone(), &["read"])
            .await;
        assert!(
            matches!(refused, Err(OAuthError::Access(InvalidAccess::AgentReach))),
            "{choice:?}: {refused:?}"
        );
    }
    w.approve(
        &w.ada,
        Identity::Agent(scout.id),
        AccessChoice::one(w.a),
        &["read"],
    )
    .await
    .expect("its own workspace");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn search_across_finds_in_each_reachable_workspace_and_nothing_beyond(pool: PgPool) {
    let w = world(pool).await;
    // C holds the best match.
    page(&w.h, &w.ada, w.c, "Quarterly quarterly quarterly").await;
    let (_, two) = w.connect(&w.ada, some(&[w.a, w.b]), &["read"]).await;
    let titles = |results: neon_app::search::SearchResults| -> Vec<String> {
        results
            .hits
            .into_iter()
            .map(|hit| hit.page.page.title)
            .collect()
    };
    let query = || SearchInput {
        query: "quarterly".to_owned(),
        ..SearchInput::default()
    };

    let found = titles(
        w.search
            .search_across(&two, &[w.a, w.b, w.c], query())
            .await
            .expect("searched"),
    );
    let mut sorted_found = found.clone();
    sorted_found.sort();
    assert_eq!(sorted_found, ["Quarterly A", "Quarterly B"], "{found:?}");
    hidden(w.search.search(&two, w.c, query()).await);
    // A session finds in all three, ranked together.
    let everywhere = titles(
        w.search
            .search_across(&w.ada, &[w.a, w.b, w.c], query())
            .await
            .expect("searched"),
    );
    assert_eq!(everywhere.len(), 4);
    // Filtering by member leaves out where the searcher is a guest, rather than refusing.
    let guest = w.h.person("gus@example.com").await;
    w.h.bring_in(&w.ada, w.b, &guest, WorkspaceRole::Guest)
        .await;
    w.h.bring_in(&w.ada, w.a, &guest, WorkspaceRole::Member)
        .await;
    let by_ada = SearchInput {
        created_by: Some(w.ada.user.id),
        ..query()
    };
    let found = titles(
        w.search
            .search_across(&guest, &[w.a, w.b], by_ada)
            .await
            .expect("searched"),
    );
    assert_eq!(found, ["Quarterly A"]);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn tasks_across_keep_to_the_reach(pool: PgPool) {
    let w = world(pool).await;
    let (_, two) = w.connect(&w.ada, some(&[w.a, w.b]), &["read"]).await;

    let tasks =
        w.h.databases
            .tasks_across(&two, &[w.a, w.b, w.c])
            .await
            .expect("listed");
    let mut seen: Vec<(String, Uuid)> = tasks
        .into_iter()
        .map(|task| (task.row.title, task.workspace_id))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [("Task A".to_owned(), w.a), ("Task B".to_owned(), w.b)]
    );
    let all =
        w.h.databases
            .tasks_across(&w.ada, &[w.a, w.b, w.c])
            .await
            .expect("listed");
    assert_eq!(all.len(), 3);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_inbox_of_a_token_of_several_workspaces_keeps_to_them_and_shows_invitations_with_full_access_alone(
    pool: PgPool,
) {
    let w = world(pool).await;
    let (_, two) = w
        .connect(&w.ada, some(&[w.a, w.b]), &["read", "write"])
        .await;
    let shown = |who: Principal, query: InboxQuery| {
        let inbox = w.inbox.clone();
        async move {
            inbox
                .inbox(&who, query)
                .await
                .expect("read")
                .notifications
                .into_iter()
                .map(|shown| (shown.notification.kind, shown.notification.workspace_id))
                .collect::<Vec<_>>()
        }
    };

    let mut seen = shown(two.clone(), InboxQuery::default()).await;
    seen.sort();
    assert_eq!(
        seen,
        sorted_pairs(vec![
            (NotificationKind::Assigned, w.a),
            (NotificationKind::Assigned, w.b)
        ])
    );
    assert_eq!(
        shown(
            two.clone(),
            InboxQuery {
                workspace_id: Some(w.b),
                ..InboxQuery::default()
            }
        )
        .await,
        [(NotificationKind::Assigned, w.b)]
    );
    let outside = w
        .inbox
        .inbox(
            &two,
            InboxQuery {
                workspace_id: Some(w.c),
                ..InboxQuery::default()
            },
        )
        .await;
    assert!(
        matches!(outside, Err(InboxError::NotFound(_))),
        "{outside:?}"
    );
    assert_eq!(w.inbox.unread_count(&two, None).await.expect("counted"), 2);
    // A notification in C, by id, is not there for it: marking it with one of A's marks
    // nothing.
    let ids: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT id, workspace_id FROM notifications WHERE user_id = $1")
            .bind(w.ada.user.id)
            .fetch_all(&w.h.pool)
            .await
            .expect("read");
    let in_a = ids.iter().find(|(_, ws)| *ws == w.a).expect("one in A").0;
    let in_c = ids.iter().find(|(_, ws)| *ws == w.c).expect("one in C").0;
    let marked = w.inbox.mark_many(&two, &[in_a, in_c], true).await;
    assert!(matches!(marked, Err(InboxError::NotFound(_))), "{marked:?}");
    assert_eq!(w.inbox.mark_all_read(&two, None).await.expect("marked"), 2);
    let unread_in_c: Option<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT read_at FROM notifications WHERE id = $1")
            .bind(in_c)
            .fetch_one(&w.h.pool)
            .await
            .expect("read");
    assert_eq!(unread_in_c, None, "C's stays unread");
    // Every workspace: no invitations. Full access: with them.
    let (_, all) = w.connect(&w.ada, every(), &["read"]).await;
    let kinds = shown(all, InboxQuery::default()).await;
    assert!(
        !kinds
            .iter()
            .any(|(kind, _)| *kind == NotificationKind::Invitation)
    );
    let (_, full) = w.connect(&w.ada, full(), &["read"]).await;
    let kinds = shown(full, InboxQuery::default()).await;
    assert!(
        kinds
            .iter()
            .any(|(kind, _)| *kind == NotificationKind::Invitation)
    );
    // The mail of the inbox is the account's.
    token_bound(w.inbox.mail_settings(&two).await);
}

fn sorted_pairs(mut pairs: Vec<(NotificationKind, Uuid)>) -> Vec<(NotificationKind, Uuid)> {
    pairs.sort();
    pairs
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn favorites_keep_to_the_reach(pool: PgPool) {
    let w = world(pool).await;
    for page in w.pages {
        w.h.pages
            .add_favorite(&w.ada, page, Placement::Last)
            .await
            .expect("added");
    }
    let (_, two) = w
        .connect(&w.ada, some(&[w.a, w.b]), &["read", "write"])
        .await;
    let (_, full) = w.connect(&w.ada, full(), &["read"]).await;
    let ids = |list: Vec<neon_app::pages::PageView>| -> Vec<Uuid> {
        list.into_iter().map(|view| view.page.id).collect()
    };

    assert_eq!(
        ids(w.h.pages.favorites(&two, None).await.expect("listed")),
        w.pages[..2]
    );
    assert!(
        w.h.pages
            .favorites(&two, Some(w.c))
            .await
            .expect("listed")
            .is_empty()
    );
    assert_eq!(
        ids(w.h.pages.favorites(&full, None).await.expect("listed")),
        w.pages
    );
    hidden(w.h.pages.remove_favorite(&two, w.pages[2]).await);
    w.h.pages
        .remove_favorite(&two, w.pages[1])
        .await
        .expect("removed");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn account_use_cases_refuse_a_token_inside_workspaces(pool: PgPool) {
    let w = world(pool).await;
    for choice in [some(&[w.a, w.b]), every()] {
        let (_, inside) = w.connect(&w.ada, choice, &["read", "write"]).await;
        token_bound(
            w.h.workspaces
                .create_workspace(
                    &inside,
                    NewWorkspace {
                        name: "Not here".to_owned(),
                        ..NewWorkspace::default()
                    },
                )
                .await,
        );
        token_bound(w.h.workspaces.my_invitations(&inside).await);
        let invitation =
            w.h.workspaces
                .my_invitations(&w.ada)
                .await
                .expect("listed")
                .remove(0)
                .invitation
                .id;
        token_bound(w.h.workspaces.accept_invitation(&inside, invitation).await);
        token_bound(w.h.workspaces.decline_invitation(&inside, invitation).await);
        let link = neon_domain::settings::Secret::new("not-a-link");
        token_bound(w.h.workspaces.preview_link(&inside, &link).await);
        token_bound(w.h.workspaces.join_with_link(&inside, &link).await);
        token_bound(w.h.auth.preferences(&inside).await);
        token_bound(
            w.h.auth
                .set_preferences(&inside, neon_domain::auth::Preferences::default())
                .await,
        );
        token_bound(w.inbox.mail_settings(&inside).await);
        assert!(!w.h.workspaces.may_create_workspace(&inside));
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_password_reset_ends_every_grant_at_every_level(pool: PgPool) {
    let w = world(pool).await;
    let mut tokens = Vec::new();
    for choice in [AccessChoice::one(w.a), some(&[w.a, w.b]), every(), full()] {
        tokens.push(w.connect(&w.ada, choice, &["read"]).await.0);
    }
    w.h.auth
        .request_password_reset("ada@example.com", IP)
        .await
        .expect("answers");
    let link = w.h.token_of("password_reset").await;
    w.h.auth
        .reset_password(&link, &support::secret("a brand new passphrase"), IP)
        .await
        .expect("reset");
    for issued in &tokens {
        assert!(matches!(
            w.principal(issued).await,
            Err(AuthError::Unauthenticated)
        ));
    }
    assert!(
        w.oauth
            .connected_apps(&w.ada)
            .await
            .expect("listed")
            .is_empty()
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn listing_sessions_refuses_oauth_tokens_and_keeps_api_tokens(pool: PgPool) {
    let w = world(pool).await;
    let (_, full) = w.connect(&w.ada, full(), &["read"]).await;
    assert!(matches!(
        w.h.auth.list_sessions(&full).await,
        Err(AuthError::Forbidden(_))
    ));
    let (secret, _) =
        w.h.auth
            .create_api_token(&w.ada, "laptop", None, &[Scope::Read], None)
            .await
            .expect("made");
    let api =
        w.h.auth
            .authenticate_token(secret.expose())
            .await
            .expect("works");
    w.h.auth
        .list_sessions(&api)
        .await
        .expect("listed, as before");
    w.h.auth.list_sessions(&w.ada).await.expect("listed");
    let _ = &w.dan;
}
