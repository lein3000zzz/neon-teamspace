//! The keys clients name requests by, so that one sent again does nothing again: each with
//! what was asked, and the answer once given. Which requests take one, and how their answers
//! read, is the use cases' business; these queries keep the keys.

use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

/// A key as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The SHA-256 of what was asked.
    pub request: Vec<u8>,
    /// The answer's status and body, once given; `None` while the request runs.
    pub answer: Option<(i16, Vec<u8>)>,
}

/// A request to take a key for.
#[derive(Debug, Clone, Copy)]
pub struct Claim<'a> {
    pub user_id: Uuid,
    pub client_ref: &'a str,
    pub request: &'a [u8],
    pub at: OffsetDateTime,
    /// When the key goes, answered or not.
    pub expires_at: OffsetDateTime,
    /// When the request counts as lost, unanswered.
    pub running_until: OffsetDateTime,
}

/// Takes the key for a request about to run: one nobody holds, or holds no longer, as it
/// expired or its request was lost. Whether it was taken.
pub async fn claim(executor: impl PgExecutor<'_>, claim: Claim<'_>) -> sqlx::Result<bool> {
    Ok(sqlx::query_scalar!(
        r#"INSERT INTO client_refs (user_id, client_ref, request, created_at, expires_at,
                                    running_until)
           VALUES ($1, $2, $3, $4, $5, $6)
           ON CONFLICT (user_id, client_ref) DO UPDATE
           SET request = EXCLUDED.request, status = NULL, response = NULL,
               created_at = EXCLUDED.created_at, expires_at = EXCLUDED.expires_at,
               running_until = EXCLUDED.running_until
           WHERE client_refs.expires_at <= $4 OR client_refs.running_until <= $4
           RETURNING true AS "taken!""#,
        claim.user_id,
        claim.client_ref,
        claim.request,
        claim.at,
        claim.expires_at,
        claim.running_until,
    )
    .fetch_optional(executor)
    .await?
    .is_some())
}

/// The key of `user_id` named `client_ref`, unless it expired by `now`.
pub async fn find(
    executor: impl PgExecutor<'_>,
    user_id: Uuid,
    client_ref: &str,
    now: OffsetDateTime,
) -> sqlx::Result<Option<Kept>> {
    Ok(sqlx::query!(
        "SELECT request, status, response FROM client_refs
         WHERE user_id = $1 AND client_ref = $2 AND expires_at > $3",
        user_id,
        client_ref,
        now,
    )
    .fetch_optional(executor)
    .await?
    .map(|row| Kept {
        request: row.request,
        answer: row.status.zip(row.response),
    }))
}

/// A key as one request took it: its caller, its name, what was asked, and when the request
/// counts as lost, which is that claim's own, as a later claim of the same key sets another.
#[derive(Debug, Clone, Copy)]
pub struct Taken<'a> {
    pub user_id: Uuid,
    pub client_ref: &'a str,
    pub request: &'a [u8],
    pub running_until: OffsetDateTime,
}

/// Keeps the answer of the request a key was taken for. Whether the key was still its: a
/// request that ran past its claim, whose key was taken again since, keeps nothing.
pub async fn answer(
    executor: impl PgExecutor<'_>,
    taken: Taken<'_>,
    status: i16,
    response: &[u8],
) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "UPDATE client_refs SET status = $5, response = $6, running_until = NULL
         WHERE user_id = $1 AND client_ref = $2 AND request = $3 AND running_until = $4
           AND status IS NULL",
        taken.user_id,
        taken.client_ref,
        taken.request,
        taken.running_until,
        status,
        response,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Gives up a key taken for a request that failed, so the next may run. Whether the key was
/// still its: a request that ran past its claim gives up no later one.
pub async fn release(executor: impl PgExecutor<'_>, taken: Taken<'_>) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM client_refs
         WHERE user_id = $1 AND client_ref = $2 AND request = $3 AND running_until = $4
           AND status IS NULL",
        taken.user_id,
        taken.client_ref,
        taken.request,
        taken.running_until,
    )
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Deletes the keys expired by `now`, and says how many.
pub async fn delete_expired(
    executor: impl PgExecutor<'_>,
    now: OffsetDateTime,
) -> sqlx::Result<u64> {
    let result = sqlx::query!("DELETE FROM client_refs WHERE expires_at <= $1", now)
        .execute(executor)
        .await?;
    Ok(result.rows_affected())
}
