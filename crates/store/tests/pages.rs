//! What the schema itself holds pages to: a parent in the same workspace and space,
//! positions sorted byte by byte, documents, shares and favorites that go with their page,
//! and everything gone with its teamspace or workspace.

use neon_domain::auth::{Email, Role, User, UserKind};
use neon_domain::pages::{Page, PageKind, PageStyle, Space};
use neon_domain::workspaces::{
    Teamspace, TeamspaceAccess, TeamspaceRole, Workspace, WorkspaceRole,
};
use neon_store::pages::{self, Siblings};
use neon_store::{favorites, teamspaces, users, workspaces};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_795_348_800).expect("a valid time")
}

async fn user(pool: &PgPool, email: &str) -> Uuid {
    let address = Email::parse(email).expect("valid");
    let user = User {
        id: Uuid::now_v7(),
        kind: UserKind::Human,
        email: Some(address.clone()),
        display_name: "Someone".into(),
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

/// A workspace with Ada in it, and two teamspaces of it.
struct Fixture {
    workspace: Uuid,
    ada: Uuid,
    one: Uuid,
    two: Uuid,
}

async fn fixture(pool: &PgPool) -> Fixture {
    let ada = user(pool, "ada@example.com").await;
    let workspace = Workspace {
        id: Uuid::now_v7(),
        name: "Design".into(),
        slug: "design".into(),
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
    workspaces::add_member(pool, workspace.id, ada, WorkspaceRole::Owner, now())
        .await
        .expect("added");
    let mut ids = Vec::new();
    for access in [TeamspaceAccess::Default, TeamspaceAccess::Open] {
        let teamspace = Teamspace {
            id: Uuid::now_v7(),
            workspace_id: workspace.id,
            name: "Team".into(),
            icon: None,
            hue_override: None,
            access,
            created_by: None,
            created_at: now(),
            updated_at: now(),
        };
        teamspaces::insert(pool, &teamspace).await.expect("saved");
        ids.push(teamspace.id);
    }
    Fixture {
        workspace: workspace.id,
        ada,
        one: ids[0],
        two: ids[1],
    }
}

fn page(workspace_id: Uuid, space: Space, parent_id: Option<Uuid>, position: &str) -> Page {
    Page {
        id: Uuid::now_v7(),
        workspace_id,
        kind: PageKind::Page,
        space,
        parent_id,
        position: position.into(),
        title: String::new(),
        icon: None,
        cover: None,
        cover_image: None,
        style: PageStyle::default(),
        created_by: None,
        last_edited_by: None,
        created_at: now(),
        updated_at: now(),
        content_updated_at: now(),
        trashed_at: None,
        trashed_by: None,
        trashed_with: None,
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_parent_is_in_the_same_space(pool: PgPool) {
    let f = fixture(&pool).await;
    let top = page(f.workspace, Space::Teamspace(f.one), None, "a0");
    pages::insert(&pool, &top).await.expect("saved");
    let mine = page(f.workspace, Space::Private { owner: f.ada }, None, "a0");
    pages::insert(&pool, &mine).await.expect("saved");

    for stray in [
        page(f.workspace, Space::Teamspace(f.two), Some(top.id), "a0"),
        page(
            f.workspace,
            Space::Private { owner: f.ada },
            Some(top.id),
            "a1",
        ),
        page(f.workspace, Space::Teamspace(f.one), Some(mine.id), "a1"),
    ] {
        let refused = pages::insert(&pool, &stray).await.expect_err("refused");
        assert!(
            refused
                .as_database_error()
                .is_some_and(|db| db.is_foreign_key_violation()),
            "{refused}"
        );
    }
    let under = page(f.workspace, Space::Teamspace(f.one), Some(top.id), "a0");
    pages::insert(&pool, &under).await.expect("saved");
    assert_eq!(
        pages::get(&pool, under.id).await.expect("read"),
        Some(under)
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn positions_sort_byte_by_byte(pool: PgPool) {
    let f = fixture(&pool).await;
    // In most locales' collations a sorts before Z; byte by byte, Z comes first.
    for position in ["a0V", "Zz", "a0", "b00", "a1"] {
        let page = page(f.workspace, Space::Teamspace(f.one), None, position);
        pages::insert(&pool, &page).await.expect("saved");
    }

    let siblings = Siblings::of(f.workspace, None, Space::Teamspace(f.one));
    let listed: Vec<String> = pages::sibling_positions(&pool, siblings, None)
        .await
        .expect("listed")
        .into_iter()
        .map(|(_, position)| position)
        .collect();
    assert_eq!(listed, ["Zz", "a0", "a0V", "a1", "b00"]);
    let malformed = page(f.workspace, Space::Teamspace(f.one), None, "a 0");
    assert!(pages::insert(&pool, &malformed).await.is_err());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn what_belongs_to_a_page_goes_with_it_and_pages_go_with_their_teamspace(pool: PgPool) {
    let f = fixture(&pool).await;
    let top = page(f.workspace, Space::Teamspace(f.two), None, "a0");
    let child = page(f.workspace, Space::Teamspace(f.two), Some(top.id), "a0");
    for page in [&top, &child] {
        pages::insert(&pool, page).await.expect("saved");
    }
    for _ in 0..2 {
        sqlx::query(
            "INSERT INTO page_updates (page_id, update, author_id, created_at)
             VALUES ($1, '\\x01', $2, $3)",
        )
        .bind(child.id)
        .bind(f.ada)
        .bind(now())
        .execute(&pool)
        .await
        .expect("logged");
    }
    sqlx::query(
        "INSERT INTO page_snapshots (page_id, state, state_vector, last_seq, updated_at)
         VALUES ($1, '\\x00', '\\x00', 2, $2)",
    )
    .bind(child.id)
    .bind(now())
    .execute(&pool)
    .await
    .expect("saved");
    favorites::insert(&pool, f.ada, child.id, f.workspace, "a0", now())
        .await
        .expect("added");
    let seqs: Vec<i64> = sqlx::query_scalar("SELECT seq FROM page_updates ORDER BY seq")
        .fetch_all(&pool)
        .await
        .expect("read");
    assert!(seqs[0] < seqs[1], "{seqs:?}");

    assert!(
        teamspaces::delete(&pool, f.workspace, f.two)
            .await
            .expect("deleted")
    );
    for count in [
        "SELECT count(*) FROM pages",
        "SELECT count(*) FROM page_updates",
        "SELECT count(*) FROM page_snapshots",
        "SELECT count(*) FROM favorites",
    ] {
        let left: i64 = sqlx::query_scalar(count)
            .fetch_one(&pool)
            .await
            .expect("counted");
        assert_eq!(left, 0, "{count}");
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn pages_go_with_their_workspace_and_private_ones_with_their_owner(pool: PgPool) {
    let f = fixture(&pool).await;
    let mine = page(f.workspace, Space::Private { owner: f.ada }, None, "a0");
    pages::insert(&pool, &mine).await.expect("saved");
    assert!(
        workspaces::remove_member(&pool, f.workspace, f.ada)
            .await
            .expect("removed")
    );
    assert!(
        pages::get(&pool, mine.id).await.expect("read").is_some(),
        "private pages stay while their owner is out of the workspace"
    );
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(f.ada)
        .execute(&pool)
        .await
        .expect("deleted");
    assert_eq!(pages::get(&pool, mine.id).await.expect("read"), None);

    let team = page(f.workspace, Space::Teamspace(f.one), None, "a0");
    pages::insert(&pool, &team).await.expect("saved");
    assert!(
        workspaces::delete(&pool, f.workspace)
            .await
            .expect("deleted")
    );
    assert_eq!(pages::get(&pool, team.id).await.expect("read"), None);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn outlines_follow_the_tree_and_the_trash(pool: PgPool) {
    let f = fixture(&pool).await;
    let at = |parent: Option<&Page>, position: &str, title: &str| {
        let mut made = page(
            f.workspace,
            Space::Teamspace(f.one),
            parent.map(|p| p.id),
            position,
        );
        made.title = title.into();
        made
    };
    // Positions that sort one way byte by byte and another in a natural collation.
    let second = at(None, "aZ", "second");
    let first = at(None, "Zz", "first");
    let under = at(Some(&second), "a0", "under");
    let deeper = at(Some(&under), "a0", "deeper");
    let late = at(Some(&second), "a1", "late");
    for made in [&second, &first, &under, &deeper, &late] {
        pages::insert(&pool, made).await.expect("saved");
    }
    let titles = |nodes: Vec<pages::OutlineNode>| {
        nodes
            .into_iter()
            .map(|node| node.title)
            .collect::<Vec<String>>()
    };

    let space = pages::space_outline(&pool, f.workspace, f.one, 100)
        .await
        .expect("listed");
    assert_eq!(space[2].parent_id, Some(second.id));
    assert_eq!(
        titles(space),
        ["first", "second", "under", "deeper", "late"]
    );
    let limited = pages::space_outline(&pool, f.workspace, f.one, 2)
        .await
        .expect("listed");
    assert_eq!(titles(limited), ["first", "second"]);
    assert_eq!(
        titles(pages::outline(&pool, second.id, 100).await.expect("listed")),
        ["second", "under", "deeper", "late"]
    );

    // A page trashed on its own leaves the outline of what is out of the trash; the
    // outline of a page in the trash holds what went there with it.
    pages::trash(&pool, late.id, f.ada, now())
        .await
        .expect("trashed");
    pages::trash(&pool, second.id, f.ada, now())
        .await
        .expect("trashed");
    assert_eq!(
        titles(pages::outline(&pool, second.id, 100).await.expect("listed")),
        ["second", "under", "deeper"]
    );
    assert_eq!(
        titles(pages::outline(&pool, late.id, 100).await.expect("listed")),
        ["late"]
    );
    assert_eq!(
        titles(
            pages::space_outline(&pool, f.workspace, f.one, 100)
                .await
                .expect("listed")
        ),
        ["first"]
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_change_to_a_page_reaches_it_the_pages_under_it_and_those_gone(pool: PgPool) {
    let f = fixture(&pool).await;
    let in_one = |parent: Option<&Page>, position: &str| {
        page(
            f.workspace,
            Space::Teamspace(f.one),
            parent.map(|p| p.id),
            position,
        )
    };
    let top = in_one(None, "a0");
    let under = in_one(Some(&top), "a0");
    let deeper = in_one(Some(&under), "a0");
    let beside = in_one(None, "a1");
    for made in [&top, &under, &deeper, &beside] {
        pages::insert(&pool, made).await.expect("saved");
    }
    let gone = Uuid::from_u128(0x0193_a5b2_0000_7000_8000_0000_0000_00a1);
    let open = [top.id, under.id, deeper.id, beside.id, gone];
    let within = |root| {
        let pool = pool.clone();
        async move {
            let mut found = pages::within(&pool, root, &open).await.expect("read");
            found.sort();
            found
        }
    };
    let sorted = |mut ids: Vec<Uuid>| {
        ids.sort();
        ids
    };

    assert_eq!(
        within(under.id).await,
        sorted(vec![under.id, deeper.id, gone])
    );
    assert_eq!(
        within(top.id).await,
        sorted(vec![top.id, under.id, deeper.id, gone])
    );
    assert_eq!(within(beside.id).await, sorted(vec![beside.id, gone]));
    assert_eq!(
        pages::within(&pool, top.id, &[]).await.expect("read"),
        Vec::<Uuid>::new()
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_listing_from_a_transaction_gives_the_pages_it_or_a_later_one_changed(pool: PgPool) {
    let f = fixture(&pool).await;
    let space = Space::Teamspace(f.one);
    let mut ids = Vec::new();
    for position in ["a0", "a1", "a2"] {
        let made = page(f.workspace, space, None, position);
        pages::insert(&pool, &made).await.expect("saved");
        ids.push(made.id);
    }
    let all = pages::listing(&pool, f.workspace, None, None, false, 10)
        .await
        .expect("listed");
    assert_eq!(all, ids.iter().map(|id| (*id, 0)).collect::<Vec<_>>());
    let part = pages::listing(&pool, f.workspace, Some(ids[0]), None, false, 1)
        .await
        .expect("listed");
    assert_eq!(part, [(ids[1], 0)]);

    let since = pages::oldest_running(&pool).await.expect("read");
    let mut renamed = pages::get(&pool, ids[1])
        .await
        .expect("read")
        .expect("a page");
    renamed.title = "Renamed".into();
    assert!(pages::update(&pool, &renamed).await.expect("saved"));
    let logged = neon_store::documents::append(
        &pool,
        ids[2],
        &[neon_store::documents::NewUpdate {
            update: b"update",
            author_id: f.ada,
            created_at: now(),
        }],
    )
    .await
    .expect("logged")
    .expect("a number");
    let changed = pages::listing(&pool, f.workspace, None, Some(since), false, 10)
        .await
        .expect("listed");
    assert!(changed.contains(&(ids[1], 0)));
    assert!(changed.contains(&(ids[2], logged)));
    // The first page changed before, unless a transaction still ran then, of any database
    // of the server, which a listing from its cursor takes in for all it may have made.
    let (first,): (Option<i64>,) = sqlx::query_as("SELECT changed_xid FROM pages WHERE id = $1")
        .bind(ids[0])
        .fetch_one(&pool)
        .await
        .expect("read");
    if first.is_some_and(|xid| xid < since) {
        assert_eq!(changed.len(), 2, "{changed:?}");
    }
    assert!(pages::oldest_running(&pool).await.expect("read") >= since);

    // What decides access reads the same until it changes.
    let marks = pages::access_marks(&pool, f.workspace, f.ada)
        .await
        .expect("read");
    assert_eq!(
        pages::access_marks(&pool, f.workspace, f.ada)
            .await
            .expect("read"),
        marks
    );
    let two = teamspaces::get(&pool, f.workspace, f.two)
        .await
        .expect("read")
        .expect("a teamspace");
    teamspaces::add_member(&pool, &two, f.ada, TeamspaceRole::Member, now())
        .await
        .expect("added");
    assert_ne!(
        pages::access_marks(&pool, f.workspace, f.ada)
            .await
            .expect("read"),
        marks
    );
}
