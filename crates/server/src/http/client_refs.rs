//! `client_ref`, a key of the client's own that a request making a page or a row, uploading
//! a file or editing a page's content may carry: sent again by the same caller within a day,
//! the request does nothing again and answers as the first did, with the header
//! `Idempotent-Replayed: true`. What a key names is the operation, the ids of its path and
//! its body, read as JSON, so neither the order of an object's fields nor the spaces between
//! count; the same key with another of those is refused with `409 client_ref_reused`, and
//! while the first still runs, with `409 client_ref_in_progress` and `Retry-After`. The answer
//! is given again only to a caller who could still send the request, as
//! [`claim_client_ref`](neon_app::pages::PageService::claim_client_ref) checks.
//!
//! A request with a key runs in a task of its own, which keeps its answer whether or not the
//! client is still there to read it: an answer lost on the way is what the key is for. The
//! task stops short of the time its key was taken for, giving the key up with `503 timeout`,
//! so no request runs on once its key may be taken again: only the request that took a key
//! keeps an answer with it or gives it up.

use std::future::Future;
use std::time::Duration;

use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use neon_app::pages::{ClientRefClaim, ClientRefTarget, ClientRefTicket};
use neon_domain::auth::Principal;
use neon_domain::duration;
use serde::Serialize;
use tracing::{Instrument as _, error};

use super::AppState;
use super::error::ApiError;

/// The header that marks an answer given again for a key.
pub(super) const REPLAYED: HeaderName = HeaderName::from_static("idempotent-replayed");

/// How long a request with a key may run before the key counts it as lost: past the time
/// limit of a request, with room to spare.
pub(super) const RUNNING_FOR: Duration = Duration::from_secs(120);

/// An answer of a JSON body already written.
fn answer(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [(CONTENT_TYPE, HeaderValue::from_static("application/json"))],
        body,
    )
        .into_response()
}

/// An answer given again for a key.
pub(super) fn replayed(status: u16, body: Vec<u8>) -> Result<Response, ApiError> {
    let status = StatusCode::from_u16(status).map_err(|_| ApiError::internal())?;
    let mut response = answer(status, body);
    response
        .headers_mut()
        .insert(REPLAYED, HeaderValue::from_static("true"));
    Ok(response)
}

/// Runs `work`, the request whose [`client_ref_request`](neon_app::pages::client_ref_request)
/// is `request`, acting on `target`, once for `client_ref` when there is one, as the
/// [module docs](self) describe, for at most `running_for`; without one, as it is.
pub(super) async fn once<T, W>(
    state: &AppState,
    principal: &Principal,
    client_ref: Option<&str>,
    request: [u8; 32],
    target: ClientRefTarget,
    running_for: Duration,
    work: W,
) -> Result<Response, ApiError>
where
    T: Serialize + Send + 'static,
    W: Future<Output = Result<(StatusCode, T), ApiError>> + Send + 'static,
{
    let Some(client_ref) = client_ref else {
        let (status, value) = work.await?;
        return Ok((status, super::extract::Json(value)).into_response());
    };
    match claim(state, principal, client_ref, request, target, running_for).await? {
        ClientRefClaim::Answered { status, body } => replayed(status, body),
        ClientRefClaim::Run(ticket) => run_claimed(state, ticket, work, Kept::Whole).await,
    }
}

/// Takes `client_ref` for the principal's request whose
/// [`client_ref_request`](neon_app::pages::client_ref_request) is `request`, acting on
/// `target`, to run for at most `running_for`; or what it answered, when it ran already.
pub(super) async fn claim(
    state: &AppState,
    principal: &Principal,
    client_ref: &str,
    request: [u8; 32],
    target: ClientRefTarget,
    running_for: Duration,
) -> Result<ClientRefClaim, ApiError> {
    Ok(state
        .pages
        .claim_client_ref(principal, client_ref, request, target, running_for)
        .await?)
}

/// What a key keeps of an answer, to give again.
pub(super) enum Kept<T> {
    /// All of it, as it was sent.
    Whole,
    /// What this makes of it, as JSON: for an answer whose route gives the rest again as it
    /// is then, rather than keep a large part of it for a day.
    Part(fn(&T) -> serde_json::Result<Vec<u8>>),
}

/// How long a request a key was taken for `running_for` may run: short of that, so that it
/// stops, and gives the key up, before the key may be taken again.
fn run_limit(running_for: Duration) -> Duration {
    running_for.saturating_sub((running_for / 4).min(Duration::from_secs(30)))
}

/// Runs `work`, the request a key was taken for as `ticket`, in a task of its own, then
/// keeps what `kept` says of its answer with the key, or gives the key up when it failed or
/// ran out of [`run_limit`].
pub(super) async fn run_claimed<T, W>(
    state: &AppState,
    ticket: ClientRefTicket,
    work: W,
    kept: Kept<T>,
) -> Result<Response, ApiError>
where
    T: Serialize + Send + 'static,
    W: Future<Output = Result<(StatusCode, T), ApiError>> + Send + 'static,
{
    let pages = state.pages.clone();
    let limit = run_limit(ticket.running_for());
    let task = tokio::spawn(
        async move {
            let done = tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
                error!(
                    timeout = %duration::format(limit),
                    "a request with a client_ref did not answer in time"
                );
                Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "timeout",
                    format!(
                        "the server did not answer within {}",
                        duration::format(limit)
                    ),
                ))
            });
            match done {
                Ok((status, value)) => {
                    let unwritten = |error: serde_json::Error| {
                        error!(%error, "an answer does not serialize");
                        ApiError::internal()
                    };
                    let body = serde_json::to_vec(&value).map_err(unwritten)?;
                    let keep = match kept {
                        Kept::Whole => None,
                        Kept::Part(part) => Some(part(&value).map_err(unwritten)?),
                    };
                    if let Err(error) = pages
                        .answer_client_ref(
                            &ticket,
                            status.as_u16(),
                            keep.as_deref().unwrap_or(&body),
                        )
                        .await
                    {
                        error!(%error, "cannot keep the answer of a request with a client_ref");
                    }
                    Ok(answer(status, body))
                }
                Err(refused) => {
                    if let Err(error) = pages.release_client_ref(&ticket).await {
                        error!(%error, "cannot give up the client_ref of a request that failed");
                    }
                    Err(refused)
                }
            }
        }
        .in_current_span(),
    );
    task.await.map_err(|error| {
        error!(%error, "a request with a client_ref failed");
        ApiError::internal()
    })?
}
