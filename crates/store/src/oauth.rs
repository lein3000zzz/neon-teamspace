//! OAuth: the clients that registered themselves, people's grants to them with how far each
//! reaches, and the codes and tokens of each grant, found by the SHA-256 of their secret.

use neon_domain::agents::Standing;
use neon_domain::auth::{Scope, User};
use neon_domain::oauth::{Access, Audience, Client, Grant, GrantStanding, Level, TokenKind};
use neon_domain::workspaces::Person;
use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::api_tokens::parse_scopes;
use crate::users::{PersonColumns, Row as UserRow};
use crate::{decode, decode_error};

fn scope_texts(scopes: &[Scope]) -> Vec<String> {
    scopes
        .iter()
        .map(|scope| scope.as_str().to_owned())
        .collect()
}

fn parse_audience(text: &str) -> sqlx::Result<Audience> {
    decode("audience", text, Audience::parse)
}

/// Keeps a client that registered from `source`, as
/// [`client_source`](neon_domain::network::client_source) names it.
pub async fn insert_client(
    executor: impl PgExecutor<'_>,
    client: &Client,
    source: &str,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO oauth_clients (id, name, redirect_uris, created_at, last_used_at, source)
         VALUES ($1, $2, $3, $4, $5, $6)",
        client.id,
        client.name,
        &client.redirect_uris,
        client.created_at,
        client.last_used_at,
        source,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn client(executor: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<Option<Client>> {
    sqlx::query_as!(
        Client,
        "SELECT id, name, redirect_uris, created_at, last_used_at FROM oauth_clients
         WHERE id = $1",
        id,
    )
    .fetch_optional(executor)
    .await
}

/// Notes that a client was connected, or used a token, at `at`.
pub async fn touch_client(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE oauth_clients SET last_used_at = $2 WHERE id = $1",
        id,
        at
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// How many clients no grant uses: what registering more is bounded by.
pub async fn count_unused_clients(executor: impl PgExecutor<'_>) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM oauth_clients c
           WHERE NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = c.id)"#,
    )
    .fetch_one(executor)
    .await
}

/// How many clients no grant uses registered from `source`: what one source registering
/// more is bounded by.
pub async fn count_unused_clients_from(
    executor: impl PgExecutor<'_>,
    source: &str,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM oauth_clients c
           WHERE c.source = $1
             AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = c.id)"#,
        source,
    )
    .fetch_one(executor)
    .await
}

/// Removes the clients no grant uses that were neither registered nor used since
/// `before`, and says how many.
pub async fn delete_unused_clients(
    executor: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "DELETE FROM oauth_clients c
         WHERE COALESCE(c.last_used_at, c.created_at) < $1
           AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = c.id)",
        before,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// A grant to keep: a new one, or what replaces the access, scopes and audience of the
/// person's grant to the same client and identity that reaches the same: the one
/// workspace, or more.
#[derive(Debug, Clone)]
pub struct NewGrant {
    pub id: Uuid,
    pub client_id: Uuid,
    pub person_id: Uuid,
    pub user_id: Uuid,
    pub access: Access,
    pub scopes: Vec<Scope>,
    pub audience: Audience,
    pub at: OffsetDateTime,
}

/// The access of a row: its level, whether it is every workspace, and its workspaces, the
/// one it names or else those `oauth_grant_workspaces` names.
fn access_of(
    level: &str,
    all: bool,
    workspace_id: Option<Uuid>,
    set_ids: &[Uuid],
) -> sqlx::Result<Access> {
    let level = decode("access level", level, Level::parse)?;
    let ids = match workspace_id {
        Some(id) => vec![id],
        None => set_ids.to_vec(),
    };
    Access::from_parts(level, all, &ids).ok_or_else(|| {
        decode_error(format!(
            "an inconsistent access: {level}, all workspaces {all}, {} workspaces",
            ids.len()
        ))
    })
}

/// The access a code or token was given, from its columns.
fn given_access(level: &str, all: bool, ids: &[Uuid]) -> sqlx::Result<Access> {
    access_of(level, all, None, ids)
}

/// Keeps the grant, and gives it as kept. A grant to one workspace replaces the scopes and
/// audience of the person's grant to the same client, identity and workspace, if there is
/// one; a grant to several, to all or with full access replaces the access, workspaces,
/// scopes and audience of the person's one wider grant to the same client and identity.
pub async fn save_grant(conn: &mut PgConnection, new: &NewGrant) -> sqlx::Result<Grant> {
    let scopes = scope_texts(&new.scopes);
    let row = match new.access.single_workspace() {
        Some(workspace_id) => {
            sqlx::query_as!(
                GrantRow,
                r#"INSERT INTO oauth_grants (id, client_id, person_id, user_id, workspace_id,
                                          access, all_workspaces, scopes, audience,
                                          created_at, updated_at)
                   VALUES ($1, $2, $3, $4, $5, 'workspaces', false, $6, $7, $8, $8)
                   ON CONFLICT ON CONSTRAINT oauth_grants_consent DO UPDATE
                   SET scopes = EXCLUDED.scopes, audience = EXCLUDED.audience,
                       updated_at = EXCLUDED.updated_at
                   RETURNING id, client_id, person_id, user_id, workspace_id, access,
                             all_workspaces, ARRAY[]::uuid[] AS "set_ids!", scopes, audience,
                             created_at, updated_at, last_used_at"#,
                new.id,
                new.client_id,
                new.person_id,
                new.user_id,
                workspace_id,
                &scopes,
                new.audience.as_str(),
                new.at,
            )
            .fetch_one(&mut *conn)
            .await?
        }
        None => {
            let (level, all, ids) = new.access.parts();
            let mut row = sqlx::query_as!(
                GrantRow,
                r#"INSERT INTO oauth_grants (id, client_id, person_id, user_id, workspace_id,
                                          access, all_workspaces, scopes, audience,
                                          created_at, updated_at)
                   VALUES ($1, $2, $3, $4, NULL, $5, $6, $7, $8, $9, $9)
                   ON CONFLICT (client_id, person_id, user_id) WHERE workspace_id IS NULL
                   DO UPDATE
                   SET access = EXCLUDED.access, all_workspaces = EXCLUDED.all_workspaces,
                       scopes = EXCLUDED.scopes, audience = EXCLUDED.audience,
                       updated_at = EXCLUDED.updated_at
                   RETURNING id, client_id, person_id, user_id, workspace_id, access,
                             all_workspaces, ARRAY[]::uuid[] AS "set_ids!", scopes, audience,
                             created_at, updated_at, last_used_at"#,
                new.id,
                new.client_id,
                new.person_id,
                new.user_id,
                level.as_str(),
                all,
                &scopes,
                new.audience.as_str(),
                new.at,
            )
            .fetch_one(&mut *conn)
            .await?;
            set_grant_workspaces(&mut *conn, row.id, &ids).await?;
            row.set_ids = ids;
            row
        }
    };
    Grant::try_from(row)
}

/// Makes `ids` the workspaces `oauth_grant_workspaces` names for a grant.
async fn set_grant_workspaces(
    conn: &mut PgConnection,
    grant_id: Uuid,
    ids: &[Uuid],
) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM oauth_grant_workspaces WHERE grant_id = $1 AND NOT (workspace_id = ANY($2))",
        grant_id,
        ids,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO oauth_grant_workspaces (grant_id, workspace_id)
         SELECT $1, id FROM unnest($2::uuid[]) AS id
         ON CONFLICT DO NOTHING",
        grant_id,
        ids,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Narrows a grant to `access` and `scopes`, which the caller checked are within what it
/// has, leaving when it was last consented to as it was. A grant that names its one
/// workspace keeps it; a wider one names its workspaces in `oauth_grant_workspaces`, one
/// alone included, so that it never takes the key of a grant to one workspace. Says
/// whether there was such a grant.
pub async fn narrow_grant(
    conn: &mut PgConnection,
    id: Uuid,
    access: &Access,
    scopes: &[Scope],
) -> sqlx::Result<bool> {
    let (level, all, ids) = access.parts();
    let named = sqlx::query_scalar!(
        "UPDATE oauth_grants SET access = $2, all_workspaces = $3, scopes = $4
         WHERE id = $1
         RETURNING workspace_id",
        id,
        level.as_str(),
        all,
        &scope_texts(scopes),
    )
    .fetch_optional(&mut *conn)
    .await?;
    match named {
        None => Ok(false),
        Some(Some(_)) => Ok(true),
        Some(None) => {
            set_grant_workspaces(&mut *conn, id, &ids).await?;
            Ok(true)
        }
    }
}

struct GrantRow {
    id: Uuid,
    client_id: Uuid,
    person_id: Uuid,
    user_id: Uuid,
    workspace_id: Option<Uuid>,
    access: String,
    all_workspaces: bool,
    set_ids: Vec<Uuid>,
    scopes: Vec<String>,
    audience: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
}

impl TryFrom<GrantRow> for Grant {
    type Error = sqlx::Error;

    fn try_from(row: GrantRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.id,
            client_id: row.client_id,
            person_id: row.person_id,
            user_id: row.user_id,
            access: access_of(
                &row.access,
                row.all_workspaces,
                row.workspace_id,
                &row.set_ids,
            )?,
            scopes: parse_scopes(&row.scopes)?,
            audience: parse_audience(&row.audience)?,
            created_at: row.created_at,
            updated_at: row.updated_at,
            last_used_at: row.last_used_at,
        })
    }
}

/// Notes that a grant's token was used at `at`.
pub async fn touch_grant(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE oauth_grants SET last_used_at = $2 WHERE id = $1",
        id,
        at
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// A grant deleted: what its callers tell of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revoked {
    pub id: Uuid,
    /// Whom it acted as.
    pub user_id: Uuid,
    /// Who consented to it.
    pub person_id: Uuid,
}

/// Deletes a grant, its codes and tokens with it: `None` when there was none.
pub async fn delete_grant(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> sqlx::Result<Option<Revoked>> {
    sqlx::query_as!(
        Revoked,
        "DELETE FROM oauth_grants WHERE id = $1 RETURNING id, user_id, person_id",
        id,
    )
    .fetch_optional(executor)
    .await
}

/// A grant by its id, unchanged.
pub async fn grant(executor: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<Option<Grant>> {
    sqlx::query_as!(
        GrantRow,
        r#"SELECT g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at
           FROM oauth_grants g WHERE g.id = $1"#,
        id,
    )
    .fetch_optional(executor)
    .await?
    .map(Grant::try_from)
    .transpose()
}

/// A grant by its id, locked until the transaction ends, as narrowing it needs.
pub async fn lock_grant(conn: &mut PgConnection, id: Uuid) -> sqlx::Result<Option<Grant>> {
    sqlx::query_as!(
        GrantRow,
        r#"SELECT g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at
           FROM oauth_grants g WHERE g.id = $1 FOR UPDATE"#,
        id,
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(Grant::try_from)
    .transpose()
}

/// Deletes every grant that acts as `user_id`, an agent handed to another owner or
/// deleted, and gives how many there were.
pub async fn delete_grants_of_user(
    executor: impl PgExecutor<'_>,
    user_id: Uuid,
) -> sqlx::Result<u64> {
    let result = sqlx::query!("DELETE FROM oauth_grants WHERE user_id = $1", user_id)
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}

/// Deletes every grant `person_id` consented to, whether it acts as them or as one of their
/// agents, with its codes and tokens, and gives whom each acted as.
pub async fn delete_grants_of_person(
    executor: impl PgExecutor<'_>,
    person_id: Uuid,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar!(
        "DELETE FROM oauth_grants WHERE person_id = $1 RETURNING user_id",
        person_id
    )
    .fetch_all(executor)
    .await
}

/// Removes the grants nothing can use any more, none of their codes or tokens unexpired at
/// `now`, last consented to before `before`, and says how many.
pub async fn delete_spent_grants(
    executor: impl PgExecutor<'_>,
    now: OffsetDateTime,
    before: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "DELETE FROM oauth_grants g
         WHERE g.updated_at < $2
           AND NOT EXISTS (SELECT 1 FROM oauth_tokens t
                           WHERE t.grant_id = g.id AND t.expires_at > $1)
           AND NOT EXISTS (SELECT 1 FROM oauth_codes c
                           WHERE c.grant_id = g.id AND c.expires_at > $1)",
        now,
        before,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// Removes the grants of workspace access to some whose workspaces are all gone, which
/// reach nothing, and says how many.
pub async fn delete_grants_reaching_nothing(executor: impl PgExecutor<'_>) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "DELETE FROM oauth_grants g
         WHERE g.access = 'workspaces' AND NOT g.all_workspaces AND g.workspace_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM oauth_grant_workspaces gw WHERE gw.grant_id = g.id)",
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// A workspace a listed grant names, and whether the person who consented is in it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedWorkspace {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub person_in: bool,
}

/// A grant as the lists of connected apps show it: its client's name, the workspaces it
/// names, whom it acts as, and who consented.
#[derive(Debug, Clone)]
pub struct Listed {
    pub grant: Grant,
    pub client_name: String,
    /// The one workspace of a grant made for one: every agent's, and every grant made
    /// before access levels. `None` for one of several, all or full access.
    pub workspace: Option<NamedWorkspace>,
    /// Every workspace it names, by name: none for all or full access.
    pub workspaces: Vec<NamedWorkspace>,
    pub identity: Person,
    pub person_name: String,
    /// The person who consented is in a workspace it names, or it reaches every workspace.
    /// While they are not, its tokens are refused; they work again once the person is back.
    pub person_in_reach: bool,
}

/// The grants a person consented to, as themselves or as their agents, last used first.
pub async fn grants_of_person(
    conn: &mut PgConnection,
    person_id: Uuid,
) -> sqlx::Result<Vec<Listed>> {
    let rows = sqlx::query_as!(
        ListedRow,
        r#"SELECT g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at,
                  c.name AS client_name,
                  u.kind, u.display_name, u.email, u.hue,
                  o.id AS "owner_id?", o.display_name AS "owner_name?", o.hue AS owner_hue,
                  p.display_name AS person_name,
                  CASE
                      WHEN g.access = 'full' OR g.all_workspaces THEN true
                      WHEN g.workspace_id IS NOT NULL THEN EXISTS (
                          SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = g.workspace_id AND m.user_id = g.person_id)
                      ELSE EXISTS (
                          SELECT 1 FROM oauth_grant_workspaces gw
                          JOIN workspace_members m
                            ON m.workspace_id = gw.workspace_id AND m.user_id = g.person_id
                          WHERE gw.grant_id = g.id)
                  END AS "person_in_reach!"
           FROM oauth_grants g
           JOIN oauth_clients c ON c.id = g.client_id
           JOIN users u ON u.id = g.user_id
           LEFT JOIN users o ON o.id = u.owner_id
           JOIN users p ON p.id = g.person_id
           WHERE g.person_id = $1
           ORDER BY COALESCE(g.last_used_at, g.updated_at) DESC, g.id"#,
        person_id,
    )
    .fetch_all(&mut *conn)
    .await?;
    listed(conn, rows).await
}

/// Each grant of `rows` as listed, with the workspaces it names.
async fn listed(conn: &mut PgConnection, rows: Vec<ListedRow>) -> sqlx::Result<Vec<Listed>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let named = named_workspaces(&mut *conn, &ids).await?;
    rows.into_iter()
        .map(|row| ListedRow::split(row, &named))
        .collect()
}

/// The workspaces each of the grants of `ids` names, by name, with whether its person is in
/// each now: the one of a grant made for one, else those `oauth_grant_workspaces` names.
async fn named_workspaces(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> sqlx::Result<Vec<(Uuid, NamedWorkspace)>> {
    Ok(sqlx::query!(
        r#"SELECT g.id AS grant_id, w.id, w.name, w.slug,
                  EXISTS (SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = w.id AND m.user_id = g.person_id)
                      AS "person_in!"
           FROM oauth_grants g
           JOIN workspaces w
             ON w.id = g.workspace_id
             OR (g.workspace_id IS NULL AND w.id IN (SELECT gw.workspace_id
                                                     FROM oauth_grant_workspaces gw
                                                     WHERE gw.grant_id = g.id))
           WHERE g.id = ANY($1)
           ORDER BY g.id, lower(w.name), w.id"#,
        ids,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|row| {
        (
            row.grant_id,
            NamedWorkspace {
                id: row.id,
                name: row.name,
                slug: row.slug,
                person_in: row.person_in,
            },
        )
    })
    .collect())
}

/// The grants that act as agents of a workspace, last used first.
pub async fn agent_grants_of_workspace(
    conn: &mut PgConnection,
    workspace_id: Uuid,
) -> sqlx::Result<Vec<Listed>> {
    let rows = sqlx::query_as!(
        ListedRow,
        r#"SELECT g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces, ARRAY[]::uuid[] AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at,
                  c.name AS client_name,
                  u.kind, u.display_name, u.email, u.hue,
                  o.id AS "owner_id?", o.display_name AS "owner_name?", o.hue AS owner_hue,
                  p.display_name AS person_name,
                  EXISTS (SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = g.workspace_id AND m.user_id = g.person_id)
                      AS "person_in_reach!"
           FROM oauth_grants g
           JOIN oauth_clients c ON c.id = g.client_id
           JOIN users u ON u.id = g.user_id
           LEFT JOIN users o ON o.id = u.owner_id
           JOIN users p ON p.id = g.person_id
           WHERE g.workspace_id = $1 AND g.user_id <> g.person_id
           ORDER BY COALESCE(g.last_used_at, g.updated_at) DESC, g.id"#,
        workspace_id,
    )
    .fetch_all(&mut *conn)
    .await?;
    listed(conn, rows).await
}

struct ListedRow {
    id: Uuid,
    client_id: Uuid,
    person_id: Uuid,
    user_id: Uuid,
    workspace_id: Option<Uuid>,
    access: String,
    all_workspaces: bool,
    set_ids: Vec<Uuid>,
    scopes: Vec<String>,
    audience: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
    client_name: String,
    kind: String,
    display_name: String,
    email: Option<String>,
    hue: Option<i16>,
    owner_id: Option<Uuid>,
    owner_name: Option<String>,
    owner_hue: Option<i16>,
    person_name: String,
    person_in_reach: bool,
}

impl ListedRow {
    /// The grant as listed, with the workspaces `named` gives for it.
    fn split(self, named: &[(Uuid, NamedWorkspace)]) -> sqlx::Result<Listed> {
        let identity = Person::try_from(PersonColumns {
            id: self.user_id,
            kind: self.kind,
            display_name: self.display_name,
            email: self.email,
            hue: self.hue,
            owner_id: self.owner_id,
            owner_name: self.owner_name,
            owner_hue: self.owner_hue,
        })?;
        let grant = Grant::try_from(GrantRow {
            id: self.id,
            client_id: self.client_id,
            person_id: self.person_id,
            user_id: self.user_id,
            workspace_id: self.workspace_id,
            access: self.access,
            all_workspaces: self.all_workspaces,
            set_ids: self.set_ids,
            scopes: self.scopes,
            audience: self.audience,
            created_at: self.created_at,
            updated_at: self.updated_at,
            last_used_at: self.last_used_at,
        })?;
        let workspaces: Vec<NamedWorkspace> = named
            .iter()
            .filter(|(grant_id, _)| *grant_id == grant.id)
            .map(|(_, workspace)| workspace.clone())
            .collect();
        let workspace = self
            .workspace_id
            .and_then(|id| workspaces.iter().find(|named| named.id == id).cloned());
        Ok(Listed {
            grant,
            client_name: self.client_name,
            workspace,
            workspaces,
            identity,
            person_name: self.person_name,
            person_in_reach: self.person_in_reach,
        })
    }
}

/// An authorization code, as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub grant_id: Uuid,
    pub redirect_uri: String,
    pub challenge: String,
    pub scopes: Vec<Scope>,
    /// The access consented to: its tokens get what of it the grant still has.
    pub access: Access,
    pub audience: Audience,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    /// Set once it was exchanged.
    pub used_at: Option<OffsetDateTime>,
}

pub async fn insert_code(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
    code: &Code,
) -> sqlx::Result<()> {
    let (level, all, ids) = code.access.parts();
    sqlx::query!(
        "INSERT INTO oauth_codes (hash, grant_id, redirect_uri, challenge, scopes, audience,
                                  created_at, expires_at, used_at, access, all_workspaces,
                                  workspace_ids)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        hash,
        code.grant_id,
        code.redirect_uri,
        code.challenge,
        &scope_texts(&code.scopes),
        code.audience.as_str(),
        code.created_at,
        code.expires_at,
        code.used_at,
        level.as_str(),
        all,
        &ids,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Locks the grant of the code of a hash until the transaction ends, and gives its id:
/// `None` when there is no such code, or its grant is gone.
///
/// Whatever changes a grant together with its codes and tokens locks the grant first:
/// deleting it does, and so do exchanging a code and a refresh token, with this and
/// [`lock_grant_of_refresh`], before they lock the code or token. Each then waits for the
/// other, and none waits for one that waits for it.
pub async fn lock_grant_of_code(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        "SELECT g.id FROM oauth_grants g
         WHERE g.id = (SELECT c.grant_id FROM oauth_codes c WHERE c.hash = $1)
         FOR UPDATE",
        hash,
    )
    .fetch_optional(executor)
    .await
}

/// Locks the grant of the refresh token of a hash until the transaction ends, as
/// [`lock_grant_of_code`] does a code's.
pub async fn lock_grant_of_refresh(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        "SELECT g.id FROM oauth_grants g
         WHERE g.id = (SELECT t.grant_id FROM oauth_tokens t
                       WHERE t.hash = $1 AND t.kind = 'refresh')
         FOR UPDATE",
        hash,
    )
    .fetch_optional(executor)
    .await
}

/// A code by its hash, locked until the transaction ends, so that two exchanges of it
/// take turns and the second finds it used. Lock its grant first, with
/// [`lock_grant_of_code`].
pub async fn lock_code(executor: impl PgExecutor<'_>, hash: &[u8]) -> sqlx::Result<Option<Code>> {
    sqlx::query!(
        "SELECT grant_id, redirect_uri, challenge, scopes, audience, created_at, expires_at,
                used_at, access, all_workspaces, workspace_ids
         FROM oauth_codes WHERE hash = $1 FOR UPDATE",
        hash,
    )
    .fetch_optional(executor)
    .await?
    .map(|row| {
        Ok(Code {
            grant_id: row.grant_id,
            redirect_uri: row.redirect_uri,
            challenge: row.challenge,
            scopes: parse_scopes(&row.scopes)?,
            access: given_access(&row.access, row.all_workspaces, &row.workspace_ids)?,
            audience: parse_audience(&row.audience)?,
            created_at: row.created_at,
            expires_at: row.expires_at,
            used_at: row.used_at,
        })
    })
    .transpose()
}

/// Marks a code exchanged at `at`.
pub async fn use_code(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE oauth_codes SET used_at = $2 WHERE hash = $1",
        hash,
        at
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// An access or refresh token, as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: Uuid,
    pub grant_id: Uuid,
    pub kind: TokenKind,
    pub scopes: Vec<Scope>,
    /// The access it was given: it works within what of it the grant still has.
    pub access: Access,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    /// Set once a refresh token was exchanged.
    pub used_at: Option<OffsetDateTime>,
}

pub async fn insert_token(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
    token: &Token,
) -> sqlx::Result<()> {
    let (level, all, ids) = token.access.parts();
    sqlx::query!(
        "INSERT INTO oauth_tokens (id, hash, grant_id, kind, scopes, created_at, expires_at,
                                   used_at, access, all_workspaces, workspace_ids)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        token.id,
        hash,
        token.grant_id,
        token.kind.as_str(),
        &scope_texts(&token.scopes),
        token.created_at,
        token.expires_at,
        token.used_at,
        level.as_str(),
        all,
        &ids,
    )
    .execute(executor)
    .await?;
    Ok(())
}

struct TokenRow {
    id: Uuid,
    grant_id: Uuid,
    kind: String,
    scopes: Vec<String>,
    access: String,
    all_workspaces: bool,
    workspace_ids: Vec<Uuid>,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
    used_at: Option<OffsetDateTime>,
}

impl TryFrom<TokenRow> for Token {
    type Error = sqlx::Error;

    fn try_from(row: TokenRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.id,
            grant_id: row.grant_id,
            kind: decode("token kind", &row.kind, TokenKind::parse)?,
            scopes: parse_scopes(&row.scopes)?,
            access: given_access(&row.access, row.all_workspaces, &row.workspace_ids)?,
            created_at: row.created_at,
            expires_at: row.expires_at,
            used_at: row.used_at,
        })
    }
}

/// A refresh token by its hash, locked until the transaction ends, as [`lock_code`] locks
/// codes. Lock its grant first, with [`lock_grant_of_refresh`].
pub async fn lock_refresh(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
) -> sqlx::Result<Option<Token>> {
    sqlx::query_as!(
        TokenRow,
        "SELECT id, grant_id, kind, scopes, access, all_workspaces, workspace_ids, created_at,
                expires_at, used_at
         FROM oauth_tokens WHERE hash = $1 AND kind = 'refresh' FOR UPDATE",
        hash,
    )
    .fetch_optional(executor)
    .await?
    .map(Token::try_from)
    .transpose()
}

/// Marks a refresh token exchanged at `at`. It stays until it expires, so that a second
/// use is caught.
pub async fn use_token(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query!("UPDATE oauth_tokens SET used_at = $2 WHERE id = $1", id, at)
        .execute(executor)
        .await?;
    Ok(())
}

/// Marks a token used at `at`, unless it was before: an access token's first use.
pub async fn use_token_once(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "UPDATE oauth_tokens SET used_at = $2 WHERE id = $1 AND used_at IS NULL",
        id,
        at,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Records what a refresh token's exchange gave: the access token and refresh token it
/// issued, and the seed their secrets were made from.
pub async fn record_successors(
    executor: impl PgExecutor<'_>,
    id: Uuid,
    access: Uuid,
    refresh: Uuid,
    seed: &[u8],
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE oauth_tokens
         SET successor_access = $2, successor_refresh = $3, successor_seed = $4
         WHERE id = $1",
        id,
        access,
        refresh,
        seed,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// What a refresh token's exchange gave, while its seed is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Successors {
    pub seed: Vec<u8>,
    /// The access token issued, by hash, and the refresh token.
    pub access_hash: Vec<u8>,
    pub access: Token,
    pub refresh_hash: Vec<u8>,
    pub refresh: Token,
}

/// What the exchange of the refresh token `id` gave, while its seed is kept and both tokens
/// it issued are there.
pub async fn successors(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> sqlx::Result<Option<Successors>> {
    let Some(row) = sqlx::query!(
        r#"SELECT o.successor_seed AS "seed!",
                  a.hash AS access_hash, a.id AS access_id, a.grant_id AS access_grant,
                  a.kind AS access_kind, a.scopes AS access_scopes, a.access AS access_access,
                  a.all_workspaces AS access_all, a.workspace_ids AS access_ids,
                  a.created_at AS access_created, a.expires_at AS access_expires,
                  a.used_at AS access_used,
                  r.hash AS refresh_hash, r.id AS refresh_id, r.grant_id AS refresh_grant,
                  r.kind AS refresh_kind, r.scopes AS refresh_scopes,
                  r.access AS refresh_access, r.all_workspaces AS refresh_all,
                  r.workspace_ids AS refresh_ids, r.created_at AS refresh_created,
                  r.expires_at AS refresh_expires, r.used_at AS refresh_used
           FROM oauth_tokens o
           JOIN oauth_tokens a ON a.id = o.successor_access
           JOIN oauth_tokens r ON r.id = o.successor_refresh
           WHERE o.id = $1 AND o.successor_seed IS NOT NULL"#,
        id,
    )
    .fetch_optional(executor)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(Successors {
        seed: row.seed,
        access_hash: row.access_hash,
        access: Token::try_from(TokenRow {
            id: row.access_id,
            grant_id: row.access_grant,
            kind: row.access_kind,
            scopes: row.access_scopes,
            access: row.access_access,
            all_workspaces: row.access_all,
            workspace_ids: row.access_ids,
            created_at: row.access_created,
            expires_at: row.access_expires,
            used_at: row.access_used,
        })?,
        refresh_hash: row.refresh_hash,
        refresh: Token::try_from(TokenRow {
            id: row.refresh_id,
            grant_id: row.refresh_grant,
            kind: row.refresh_kind,
            scopes: row.refresh_scopes,
            access: row.refresh_access,
            all_workspaces: row.refresh_all,
            workspace_ids: row.refresh_ids,
            created_at: row.refresh_created,
            expires_at: row.refresh_expires,
            used_at: row.refresh_used,
        })?,
    }))
}

/// Forgets the seeds of the refresh tokens exchanged before `before`, which may no longer be
/// sent again, and says how many.
pub async fn forget_seeds(
    executor: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "UPDATE oauth_tokens SET successor_seed = NULL
         WHERE successor_seed IS NOT NULL AND used_at < $1",
        before,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected())
}

/// A token of either kind by its hash.
pub async fn token(executor: impl PgExecutor<'_>, hash: &[u8]) -> sqlx::Result<Option<Token>> {
    sqlx::query_as!(
        TokenRow,
        "SELECT id, grant_id, kind, scopes, access, all_workspaces, workspace_ids, created_at,
                expires_at, used_at
         FROM oauth_tokens WHERE hash = $1",
        hash,
    )
    .fetch_optional(executor)
    .await?
    .map(Token::try_from)
    .transpose()
}

/// Removes the codes that expired before `before`, and says how many.
pub async fn delete_expired_codes(
    executor: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!("DELETE FROM oauth_codes WHERE expires_at < $1", before)
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}

/// Removes the tokens that expired before `before`, and says how many.
pub async fn delete_expired_tokens(
    executor: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!("DELETE FROM oauth_tokens WHERE expires_at < $1", before)
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}

/// A grant with whom it acts as, its client's name, and what decides whether it works.
#[derive(Debug, Clone)]
pub struct FoundGrant {
    pub grant: Grant,
    pub client_name: String,
    /// Whom it acts as.
    pub user: User,
    pub standing: GrantStanding,
}

/// An access token with its grant, as each request with it needs.
#[derive(Debug, Clone)]
pub struct FoundAccess {
    pub token: Token,
    pub found: FoundGrant,
}

/// The access token of a hash with its grant, in one query.
pub async fn access_by_hash(
    executor: impl PgExecutor<'_>,
    hash: &[u8],
) -> sqlx::Result<Option<FoundAccess>> {
    sqlx::query_as!(
        AccessRow,
        r#"SELECT t.id AS token_id, t.kind AS token_kind, t.scopes AS token_scopes,
                  t.access AS token_access, t.all_workspaces AS token_all_workspaces,
                  t.workspace_ids AS token_workspace_ids,
                  t.created_at AS token_created_at, t.expires_at AS token_expires_at,
                  t.used_at AS token_used_at,
                  g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at,
                  c.name AS client_name,
                  u.kind, u.email, u.display_name, u.role, u.hue, u.email_verified_at,
                  u.disabled_at, u.created_at AS user_created_at,
                  u.updated_at AS user_updated_at, u.workspace_id AS user_workspace_id,
                  u.owner_id, u.deleted_at IS NOT NULL AS "deleted!",
                  EXISTS (
                      SELECT 1 FROM workspace_members m JOIN users o ON o.id = m.user_id
                      WHERE m.workspace_id = u.workspace_id AND m.user_id = u.owner_id
                        AND m.role <> 'guest' AND o.disabled_at IS NULL
                  ) AS "owner_active!",
                  COALESCE(w.agents_enabled, false) AS "workspace_agents_on!",
                  p.disabled_at IS NOT NULL AS "person_disabled!",
                  CASE
                      WHEN g.access = 'full' OR g.all_workspaces THEN true
                      WHEN g.workspace_id IS NOT NULL THEN EXISTS (
                          SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = g.workspace_id AND m.user_id = g.person_id)
                      ELSE EXISTS (
                          SELECT 1 FROM oauth_grant_workspaces gw
                          JOIN workspace_members m
                            ON m.workspace_id = gw.workspace_id AND m.user_id = g.person_id
                          WHERE gw.grant_id = g.id)
                  END AS "person_in_reach!"
           FROM oauth_tokens t
           JOIN oauth_grants g ON g.id = t.grant_id
           JOIN oauth_clients c ON c.id = g.client_id
           JOIN users u ON u.id = g.user_id
           JOIN users p ON p.id = g.person_id
           LEFT JOIN workspaces w ON w.id = u.workspace_id
           WHERE t.hash = $1 AND t.kind = 'access'"#,
        hash,
    )
    .fetch_optional(executor)
    .await?
    .map(AccessRow::split)
    .transpose()
}

/// The access token of an id with its grant, to tell whether it still holds.
pub async fn access_by_id(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> sqlx::Result<Option<FoundAccess>> {
    sqlx::query_as!(
        AccessRow,
        r#"SELECT t.id AS token_id, t.kind AS token_kind, t.scopes AS token_scopes,
                  t.access AS token_access, t.all_workspaces AS token_all_workspaces,
                  t.workspace_ids AS token_workspace_ids,
                  t.created_at AS token_created_at, t.expires_at AS token_expires_at,
                  t.used_at AS token_used_at,
                  g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at,
                  c.name AS client_name,
                  u.kind, u.email, u.display_name, u.role, u.hue, u.email_verified_at,
                  u.disabled_at, u.created_at AS user_created_at,
                  u.updated_at AS user_updated_at, u.workspace_id AS user_workspace_id,
                  u.owner_id, u.deleted_at IS NOT NULL AS "deleted!",
                  EXISTS (
                      SELECT 1 FROM workspace_members m JOIN users o ON o.id = m.user_id
                      WHERE m.workspace_id = u.workspace_id AND m.user_id = u.owner_id
                        AND m.role <> 'guest' AND o.disabled_at IS NULL
                  ) AS "owner_active!",
                  COALESCE(w.agents_enabled, false) AS "workspace_agents_on!",
                  p.disabled_at IS NOT NULL AS "person_disabled!",
                  CASE
                      WHEN g.access = 'full' OR g.all_workspaces THEN true
                      WHEN g.workspace_id IS NOT NULL THEN EXISTS (
                          SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = g.workspace_id AND m.user_id = g.person_id)
                      ELSE EXISTS (
                          SELECT 1 FROM oauth_grant_workspaces gw
                          JOIN workspace_members m
                            ON m.workspace_id = gw.workspace_id AND m.user_id = g.person_id
                          WHERE gw.grant_id = g.id)
                  END AS "person_in_reach!"
           FROM oauth_tokens t
           JOIN oauth_grants g ON g.id = t.grant_id
           JOIN oauth_clients c ON c.id = g.client_id
           JOIN users u ON u.id = g.user_id
           JOIN users p ON p.id = g.person_id
           LEFT JOIN workspaces w ON w.id = u.workspace_id
           WHERE t.id = $1 AND t.kind = 'access'"#,
        id,
    )
    .fetch_optional(executor)
    .await?
    .map(AccessRow::split)
    .transpose()
}

/// A grant with whom it acts as and what decides whether it works, for the token
/// endpoint.
pub async fn found_grant(
    executor: impl PgExecutor<'_>,
    id: Uuid,
) -> sqlx::Result<Option<FoundGrant>> {
    sqlx::query_as!(
        GrantStandingRow,
        r#"SELECT g.id, g.client_id, g.person_id, g.user_id, g.workspace_id, g.access,
                  g.all_workspaces,
                  ARRAY(SELECT gw.workspace_id FROM oauth_grant_workspaces gw
                        WHERE gw.grant_id = g.id ORDER BY 1) AS "set_ids!",
                  g.scopes, g.audience, g.created_at, g.updated_at, g.last_used_at,
                  c.name AS client_name,
                  u.kind, u.email, u.display_name, u.role, u.hue, u.email_verified_at,
                  u.disabled_at, u.created_at AS user_created_at,
                  u.updated_at AS user_updated_at, u.workspace_id AS user_workspace_id,
                  u.owner_id, u.deleted_at IS NOT NULL AS "deleted!",
                  EXISTS (
                      SELECT 1 FROM workspace_members m JOIN users o ON o.id = m.user_id
                      WHERE m.workspace_id = u.workspace_id AND m.user_id = u.owner_id
                        AND m.role <> 'guest' AND o.disabled_at IS NULL
                  ) AS "owner_active!",
                  COALESCE(w.agents_enabled, false) AS "workspace_agents_on!",
                  p.disabled_at IS NOT NULL AS "person_disabled!",
                  CASE
                      WHEN g.access = 'full' OR g.all_workspaces THEN true
                      WHEN g.workspace_id IS NOT NULL THEN EXISTS (
                          SELECT 1 FROM workspace_members m
                          WHERE m.workspace_id = g.workspace_id AND m.user_id = g.person_id)
                      ELSE EXISTS (
                          SELECT 1 FROM oauth_grant_workspaces gw
                          JOIN workspace_members m
                            ON m.workspace_id = gw.workspace_id AND m.user_id = g.person_id
                          WHERE gw.grant_id = g.id)
                  END AS "person_in_reach!"
           FROM oauth_grants g
           JOIN oauth_clients c ON c.id = g.client_id
           JOIN users u ON u.id = g.user_id
           JOIN users p ON p.id = g.person_id
           LEFT JOIN workspaces w ON w.id = u.workspace_id
           WHERE g.id = $1"#,
        id,
    )
    .fetch_optional(executor)
    .await?
    .map(GrantStandingRow::split)
    .transpose()
}

/// A grant's row with whom it acts as and what decides whether it works.
struct GrantStandingRow {
    id: Uuid,
    client_id: Uuid,
    person_id: Uuid,
    user_id: Uuid,
    workspace_id: Option<Uuid>,
    access: String,
    all_workspaces: bool,
    set_ids: Vec<Uuid>,
    scopes: Vec<String>,
    audience: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
    client_name: String,
    kind: String,
    email: Option<String>,
    display_name: String,
    role: String,
    hue: Option<i16>,
    email_verified_at: Option<OffsetDateTime>,
    disabled_at: Option<OffsetDateTime>,
    user_created_at: OffsetDateTime,
    user_updated_at: OffsetDateTime,
    user_workspace_id: Option<Uuid>,
    owner_id: Option<Uuid>,
    deleted: bool,
    owner_active: bool,
    workspace_agents_on: bool,
    person_disabled: bool,
    person_in_reach: bool,
}

impl GrantStandingRow {
    fn split(self) -> sqlx::Result<FoundGrant> {
        let user = User::try_from(UserRow {
            id: self.user_id,
            kind: self.kind,
            email: self.email,
            display_name: self.display_name,
            role: self.role,
            hue: self.hue,
            email_verified_at: self.email_verified_at,
            disabled_at: self.disabled_at,
            created_at: self.user_created_at,
            updated_at: self.user_updated_at,
            workspace_id: self.user_workspace_id,
            owner_id: self.owner_id,
        })?;
        let grant = Grant::try_from(GrantRow {
            id: self.id,
            client_id: self.client_id,
            person_id: self.person_id,
            user_id: self.user_id,
            workspace_id: self.workspace_id,
            access: self.access,
            all_workspaces: self.all_workspaces,
            set_ids: self.set_ids,
            scopes: self.scopes,
            audience: self.audience,
            created_at: self.created_at,
            updated_at: self.updated_at,
            last_used_at: self.last_used_at,
        })?;
        let standing = GrantStanding {
            person_disabled: self.person_disabled,
            person_in_reach: self.person_in_reach,
            kind: user.kind,
            owner_id: user.owner_id,
            identity_workspace_id: user.workspace_id,
            agent: Standing {
                deleted: self.deleted,
                owner_active: self.owner_active,
                workspace_agents_on: self.workspace_agents_on,
            },
        };
        Ok(FoundGrant {
            grant,
            client_name: self.client_name,
            user,
            standing,
        })
    }
}

/// An access token's row with its grant's.
struct AccessRow {
    token_id: Uuid,
    token_kind: String,
    token_scopes: Vec<String>,
    token_access: String,
    token_all_workspaces: bool,
    token_workspace_ids: Vec<Uuid>,
    token_created_at: OffsetDateTime,
    token_expires_at: OffsetDateTime,
    token_used_at: Option<OffsetDateTime>,
    id: Uuid,
    client_id: Uuid,
    person_id: Uuid,
    user_id: Uuid,
    workspace_id: Option<Uuid>,
    access: String,
    all_workspaces: bool,
    set_ids: Vec<Uuid>,
    scopes: Vec<String>,
    audience: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    last_used_at: Option<OffsetDateTime>,
    client_name: String,
    kind: String,
    email: Option<String>,
    display_name: String,
    role: String,
    hue: Option<i16>,
    email_verified_at: Option<OffsetDateTime>,
    disabled_at: Option<OffsetDateTime>,
    user_created_at: OffsetDateTime,
    user_updated_at: OffsetDateTime,
    user_workspace_id: Option<Uuid>,
    owner_id: Option<Uuid>,
    deleted: bool,
    owner_active: bool,
    workspace_agents_on: bool,
    person_disabled: bool,
    person_in_reach: bool,
}

impl AccessRow {
    fn split(self) -> sqlx::Result<FoundAccess> {
        let token = Token::try_from(TokenRow {
            id: self.token_id,
            grant_id: self.id,
            kind: self.token_kind,
            scopes: self.token_scopes,
            access: self.token_access,
            all_workspaces: self.token_all_workspaces,
            workspace_ids: self.token_workspace_ids,
            created_at: self.token_created_at,
            expires_at: self.token_expires_at,
            used_at: self.token_used_at,
        })?;
        let found = GrantStandingRow {
            id: self.id,
            client_id: self.client_id,
            person_id: self.person_id,
            user_id: self.user_id,
            workspace_id: self.workspace_id,
            access: self.access,
            all_workspaces: self.all_workspaces,
            set_ids: self.set_ids,
            scopes: self.scopes,
            audience: self.audience,
            created_at: self.created_at,
            updated_at: self.updated_at,
            last_used_at: self.last_used_at,
            client_name: self.client_name,
            kind: self.kind,
            email: self.email,
            display_name: self.display_name,
            role: self.role,
            hue: self.hue,
            email_verified_at: self.email_verified_at,
            disabled_at: self.disabled_at,
            user_created_at: self.user_created_at,
            user_updated_at: self.user_updated_at,
            user_workspace_id: self.user_workspace_id,
            owner_id: self.owner_id,
            deleted: self.deleted,
            owner_active: self.owner_active,
            workspace_agents_on: self.workspace_agents_on,
            person_disabled: self.person_disabled,
            person_in_reach: self.person_in_reach,
        }
        .split()?;
        Ok(FoundAccess { token, found })
    }
}
