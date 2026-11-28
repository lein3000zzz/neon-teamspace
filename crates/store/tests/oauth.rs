//! What the schema holds OAuth grants to: how far each reaches, the grants made before
//! access levels read as the one workspace they had, one wider grant per client, person and
//! identity, and the workspaces a grant names going with their workspace.

use neon_domain::auth::{Email, Role, Scope, User, UserKind, WorkspaceScope};
use neon_domain::oauth::{Access, Audience, Client, Grant, TokenKind};
use neon_domain::workspaces::{Workspace, WorkspaceRole};
use neon_store::oauth::{self as repo, Code, NewGrant, Token};
use neon_store::{users, workspaces};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// The last migration before access levels.
const BEFORE_ACCESS_LEVELS: i64 = 20261129100000;

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_795_348_800).expect("a valid time")
}

async fn person(pool: &PgPool, email: &str) -> Uuid {
    let address = Email::parse(email).expect("valid");
    let user = User {
        id: Uuid::now_v7(),
        kind: UserKind::Human,
        email: Some(address.clone()),
        display_name: "Ada".into(),
        role: Role::User,
        hue_override: None,
        email_verified_at: Some(now()),
        disabled_at: None,
        created_at: now(),
        updated_at: now(),
        workspace_id: None,
        owner_id: None,
    };
    users::insert(pool, &user, &address, "hash")
        .await
        .expect("saved");
    user.id
}

async fn workspace(pool: &PgPool, slug: &str, member: Uuid) -> Uuid {
    let workspace = Workspace {
        id: Uuid::now_v7(),
        name: slug.to_uppercase(),
        slug: slug.into(),
        icon: None,
        hue_override: None,
        members_can_create_teamspaces: true,
        agents_enabled: true,
        agent_creation: neon_domain::agents::AgentCreation::Members,
        created_by: None,
        created_at: now(),
        updated_at: now(),
    };
    assert!(workspaces::insert(pool, &workspace).await.expect("saved"));
    workspaces::add_member(pool, workspace.id, member, WorkspaceRole::Member, now())
        .await
        .expect("joined");
    workspace.id
}

async fn client(pool: &PgPool) -> Uuid {
    let client = Client {
        id: Uuid::now_v7(),
        name: "CLI".into(),
        redirect_uris: vec!["http://127.0.0.1/cb".into()],
        created_at: now(),
        last_used_at: None,
    };
    repo::insert_client(pool, &client, "203.0.113.7")
        .await
        .expect("registered");
    client.id
}

async fn save(
    pool: &PgPool,
    client: Uuid,
    person: Uuid,
    access: Access,
    scopes: &[Scope],
) -> Grant {
    let mut conn = pool.acquire().await.expect("a connection");
    repo::save_grant(
        &mut conn,
        &NewGrant {
            id: Uuid::now_v7(),
            client_id: client,
            person_id: person,
            user_id: person,
            access,
            scopes: scopes.to_vec(),
            audience: Audience::Mcp,
            at: now(),
        },
    )
    .await
    .expect("saved")
}

fn several(ids: &[Uuid]) -> Access {
    Access::Workspaces(WorkspaceScope::Only(ids.iter().copied().collect()))
}

async fn in_reach(pool: &PgPool, grant: Uuid) -> bool {
    repo::found_grant(pool, grant)
        .await
        .expect("read")
        .expect("there")
        .standing
        .person_in_reach
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .expect("counted")
}

#[sqlx::test(migrations = false)]
async fn a_grant_made_before_access_levels_reads_as_workspace_access_to_its_workspace(
    pool: PgPool,
) {
    neon_store::MIGRATOR
        .run_to(BEFORE_ACCESS_LEVELS, &pool)
        .await
        .expect("migrated to v0.2.0");
    let ada = person(&pool, "ada@example.com").await;
    let design = workspace(&pool, "design", ada).await;
    let cli = client(&pool).await;
    let grant_id = Uuid::now_v7();
    // As v0.2.0 writes a grant, its code and its two tokens.
    sqlx::query(
        "INSERT INTO oauth_grants (id, client_id, person_id, user_id, workspace_id, scopes,
                                   audience, created_at, updated_at)
         VALUES ($1, $2, $3, $3, $4, '{read,write}', 'mcp', $5, $5)",
    )
    .bind(grant_id)
    .bind(cli)
    .bind(ada)
    .bind(design)
    .bind(now())
    .execute(&pool)
    .await
    .expect("a v0.2.0 grant");
    sqlx::query(
        "INSERT INTO oauth_codes (hash, grant_id, redirect_uri, challenge, scopes, audience,
                                  created_at, expires_at)
         VALUES ('\\x01', $1, 'http://127.0.0.1/cb', 'x', '{read}', 'mcp', $2, $3)",
    )
    .bind(grant_id)
    .bind(now())
    .bind(now() + Duration::minutes(1))
    .execute(&pool)
    .await
    .expect("a v0.2.0 code");
    for (hash, kind) in [("\\x02", "access"), ("\\x03", "refresh")] {
        sqlx::query(
            "INSERT INTO oauth_tokens (id, hash, grant_id, kind, scopes, created_at, expires_at)
             VALUES ($1, $2::text::bytea, $3, $4, '{read,write}', $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(hash)
        .bind(grant_id)
        .bind(kind)
        .bind(now())
        .bind(now() + Duration::hours(1))
        .execute(&pool)
        .await
        .expect("a v0.2.0 token");
    }

    neon_store::MIGRATOR.run(&pool).await.expect("migrated");

    let one = Access::workspace(design);
    let grant = repo::grant(&pool, grant_id)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(grant.access, one);
    assert_eq!(grant.single_workspace(), Some(design));
    assert_eq!(grant.scopes, [Scope::Read, Scope::Write]);
    for hash in [[2u8], [3u8]] {
        let token = repo::token(&pool, &hash)
            .await
            .expect("read")
            .expect("there");
        assert_eq!(token.access, one, "{:?}", token.kind);
    }
    let mut tx = pool.begin().await.expect("a transaction");
    let code = repo::lock_code(&mut *tx, &[1u8])
        .await
        .expect("read")
        .expect("there");
    assert_eq!(code.access, one);
    drop(tx);
    assert!(in_reach(&pool, grant_id).await);
    let mut conn = pool.acquire().await.expect("a connection");
    let listed = repo::grants_of_person(&mut conn, ada)
        .await
        .expect("listed");
    let [app] = listed.as_slice() else {
        panic!("one app: {listed:?}");
    };
    assert_eq!(app.workspace.as_ref().map(|named| named.id), Some(design));
    assert_eq!(
        app.workspaces
            .iter()
            .map(|named| named.id)
            .collect::<Vec<_>>(),
        [design]
    );
    assert!(app.person_in_reach);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_wider_consent_replaces_the_wider_grant_and_leaves_one_workspace_grants(pool: PgPool) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let b = workspace(&pool, "b", ada).await;
    let c = workspace(&pool, "c", ada).await;
    let cli = client(&pool).await;

    let one = save(&pool, cli, ada, Access::workspace(a), &[Scope::Read]).await;
    let first = save(&pool, cli, ada, several(&[a, b]), &[Scope::Read]).await;
    assert_ne!(first.id, one.id);
    assert_eq!(first.access, several(&[a, b]));

    let again = save(&pool, cli, ada, several(&[b, c]), Scope::ALL).await;
    assert_eq!(again.id, first.id, "the one wider grant, replaced");
    assert_eq!(
        repo::grant(&pool, first.id)
            .await
            .expect("read")
            .expect("there")
            .access,
        several(&[b, c])
    );
    let full = save(&pool, cli, ada, Access::Full, &[Scope::Read]).await;
    assert_eq!(full.id, first.id);
    let read = repo::grant(&pool, first.id)
        .await
        .expect("read")
        .expect("there");
    assert_eq!(read.access, Access::Full);
    assert_eq!(read.scopes, [Scope::Read]);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM oauth_grant_workspaces").await,
        0,
        "full access names no workspace"
    );
    let all = save(
        &pool,
        cli,
        ada,
        Access::Workspaces(WorkspaceScope::All),
        &[Scope::Read],
    )
    .await;
    assert_eq!(all.id, first.id);
    assert_eq!(
        repo::grant(&pool, one.id)
            .await
            .expect("read")
            .expect("there")
            .access,
        Access::workspace(a),
        "the grant to one workspace stays"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM oauth_grants").await, 2);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn consenting_again_to_one_workspace_writes_the_same_row_as_before(pool: PgPool) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let cli = client(&pool).await;

    let first = save(&pool, cli, ada, Access::workspace(a), Scope::ALL).await;
    let again = save(&pool, cli, ada, Access::workspace(a), &[Scope::Read]).await;

    assert_eq!(again.id, first.id);
    assert_eq!(again.scopes, [Scope::Read]);
    let workspace_id: Option<Uuid> =
        sqlx::query_scalar("SELECT workspace_id FROM oauth_grants WHERE id = $1")
            .bind(first.id)
            .fetch_one(&pool)
            .await
            .expect("read");
    assert_eq!(workspace_id, Some(a), "it names its workspace, as before");
    assert_eq!(
        count(&pool, "SELECT count(*) FROM oauth_grant_workspaces").await,
        0
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_standing_says_whether_the_person_is_in_a_workspace_the_grant_names(pool: PgPool) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let b = workspace(&pool, "b", ada).await;
    let cli = client(&pool).await;
    let legacy = save(&pool, cli, ada, Access::workspace(a), &[Scope::Read]).await;
    let other = client(&pool).await;
    let some = save(&pool, other, ada, several(&[a, b]), &[Scope::Read]).await;
    let third = client(&pool).await;
    let all = save(
        &pool,
        third,
        ada,
        Access::Workspaces(WorkspaceScope::All),
        &[Scope::Read],
    )
    .await;
    let fourth = client(&pool).await;
    let full = save(&pool, fourth, ada, Access::Full, &[Scope::Read]).await;

    for grant in [&legacy, &some, &all, &full] {
        assert!(in_reach(&pool, grant.id).await, "{:?}", grant.access);
    }
    workspaces::remove_member(&pool, a, ada)
        .await
        .expect("left");
    assert!(
        !in_reach(&pool, legacy.id).await,
        "out of its one workspace"
    );
    assert!(in_reach(&pool, some.id).await, "still in b");
    workspaces::remove_member(&pool, b, ada)
        .await
        .expect("left");
    assert!(!in_reach(&pool, some.id).await, "in none of them");
    assert!(in_reach(&pool, all.id).await && in_reach(&pool, full.id).await);
    workspaces::add_member(&pool, b, ada, WorkspaceRole::Member, now())
        .await
        .expect("back");
    assert!(in_reach(&pool, some.id).await, "back in b");
    assert!(!in_reach(&pool, legacy.id).await);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn deleting_a_workspace_takes_it_from_every_grant_and_ends_one_workspace_grants(
    pool: PgPool,
) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let b = workspace(&pool, "b", ada).await;
    let cli = client(&pool).await;
    let one = save(&pool, cli, ada, Access::workspace(a), &[Scope::Read]).await;
    let some = save(&pool, cli, ada, several(&[a, b]), &[Scope::Read]).await;

    assert!(workspaces::delete(&pool, a).await.expect("deleted"));

    assert_eq!(repo::grant(&pool, one.id).await.expect("read"), None);
    assert_eq!(
        repo::grant(&pool, some.id)
            .await
            .expect("read")
            .expect("there")
            .access,
        several(&[b])
    );
    let mut conn = pool.acquire().await.expect("a connection");
    let listed = repo::grants_of_person(&mut conn, ada)
        .await
        .expect("listed");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0]
            .workspaces
            .iter()
            .map(|named| named.id)
            .collect::<Vec<_>>(),
        [b],
        "a workspace that is gone is not listed"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_grant_reaching_nothing_is_cleaned_up(pool: PgPool) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let b = workspace(&pool, "b", ada).await;
    let cli = client(&pool).await;
    let some = save(&pool, cli, ada, several(&[a, b]), &[Scope::Read]).await;
    let other = client(&pool).await;
    let all = save(
        &pool,
        other,
        ada,
        Access::Workspaces(WorkspaceScope::All),
        &[Scope::Read],
    )
    .await;

    assert_eq!(
        repo::delete_grants_reaching_nothing(&pool)
            .await
            .expect("ran"),
        0
    );
    workspaces::delete(&pool, a).await.expect("deleted");
    workspaces::delete(&pool, b).await.expect("deleted");
    let left = repo::grant(&pool, some.id)
        .await
        .expect("read")
        .expect("there");
    assert!(left.access.reaches_nothing());
    assert!(!in_reach(&pool, some.id).await);

    assert_eq!(
        repo::delete_grants_reaching_nothing(&pool)
            .await
            .expect("ran"),
        1
    );
    assert_eq!(repo::grant(&pool, some.id).await.expect("read"), None);
    assert!(
        repo::grant(&pool, all.id).await.expect("read").is_some(),
        "every workspace reaches those joined later"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_constraints_refuse_a_full_grant_with_a_workspace_and_an_agent_grant_of_several(
    pool: PgPool,
) {
    let ada = person(&pool, "ada@example.com").await;
    let a = workspace(&pool, "a", ada).await;
    let cli = client(&pool).await;
    let insert = |user: Uuid, workspace: Option<Uuid>, access: &'static str, all: bool| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO oauth_grants (id, client_id, person_id, user_id, workspace_id,
                                           access, all_workspaces, scopes, audience,
                                           created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, '{read}', 'mcp', $8, $8)",
            )
            .bind(Uuid::now_v7())
            .bind(cli)
            .bind(ada)
            .bind(user)
            .bind(workspace)
            .bind(access)
            .bind(all)
            .bind(now())
            .execute(&pool)
            .await
        }
    };
    let agent = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, kind, display_name, role, created_at, updated_at, workspace_id,
                            owner_id)
         VALUES ($1, 'agent', 'Scout', 'user', $2, $2, $3, $4)",
    )
    .bind(agent)
    .bind(now())
    .bind(a)
    .bind(ada)
    .execute(&pool)
    .await
    .expect("an agent");

    for (user, workspace, access, all, why) in [
        (
            ada,
            Some(a),
            "full",
            false,
            "full access naming a workspace",
        ),
        (ada, None, "full", true, "full access as every workspace"),
        (
            ada,
            Some(a),
            "workspaces",
            true,
            "every workspace naming one",
        ),
        (agent, None, "workspaces", false, "an agent of several"),
        (
            agent,
            None,
            "workspaces",
            true,
            "an agent of every workspace",
        ),
        (agent, None, "full", false, "an agent with full access"),
    ] {
        assert!(insert(user, workspace, access, all).await.is_err(), "{why}");
    }
    assert!(insert(agent, Some(a), "workspaces", false).await.is_ok());
    assert!(insert(ada, None, "full", false).await.is_ok());

    let grant_id: Uuid = sqlx::query_scalar("SELECT id FROM oauth_grants WHERE access = 'full'")
        .fetch_one(&pool)
        .await
        .expect("read");
    let token = Token {
        id: Uuid::now_v7(),
        grant_id,
        kind: TokenKind::Access,
        scopes: vec![Scope::Read],
        access: several(&[]),
        created_at: now(),
        expires_at: now() + Duration::hours(1),
        used_at: None,
    };
    assert!(
        repo::insert_token(&pool, &[9], &token).await.is_err(),
        "a token names a workspace, all, or has full access"
    );
    let code = Code {
        grant_id,
        redirect_uri: "http://127.0.0.1/cb".into(),
        challenge: "x".into(),
        scopes: vec![Scope::Read],
        access: Access::Full,
        audience: Audience::Mcp,
        created_at: now(),
        expires_at: now() + Duration::minutes(1),
        used_at: None,
    };
    repo::insert_code(&pool, &[8], &code)
        .await
        .expect("full access is a code's to have");
}
