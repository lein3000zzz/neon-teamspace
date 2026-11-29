//! Who a request acts as.
//!
//! A request proves it with `Authorization: Bearer nw_…`, an API token, `Bearer nwo_…`, an
//! OAuth access token, or with the session cookie. An OAuth access token stands for the person
//! who consented or the agent they chose, reaching what its grant reaches. A bearer header that does not authenticate is refused
//! outright, without falling back to the cookie. A token's scopes decide what it may do: reading needs `read`, every
//! other method `write`, but for the few `POST`s that only read, and the admin routes
//! `admin`. A token inside workspaces, bound to one as every agent's is, or an OAuth token
//! of some or all of its person's workspaces, works on those workspaces' routes alone,
//! which the use cases check, and is refused on the account's and the instance admins'
//! routes, which [`Account`] and [`Admin`] guard. A person's API token across the instance
//! and an OAuth token with full access pass them. Unauthenticated requests get 401, and
//! those their role, scopes or binding do not allow 403, both in the error shape.

use axum::extract::FromRequestParts;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header::{AUTHORIZATION, SET_COOKIE};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use neon_app::auth::AuthError;
use neon_domain::auth::{Principal, Scope};

use super::AppState;
use super::answers::AnsweredFor;
use super::error::ApiError;

/// Any authenticated user, with the scope the request's method needs.
pub struct Authenticated(pub Principal);

/// An admin, through a session, or a token across the instance or an OAuth token with full
/// access, either with the admin scope.
pub struct Admin(pub Principal);

/// A person acting on their own account, or on the instance beyond any one workspace,
/// through a session, a token across the instance or an OAuth token with full access, with
/// the scope the request's method needs. A token inside workspaces is refused.
pub struct Account(pub Principal);

impl FromRequestParts<AppState> for Account {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let Authenticated(principal) = Authenticated::from_request_parts(parts, state).await?;
        if !principal.account_wide() {
            return Err(bound_token(&principal));
        }
        Ok(Self(principal))
    }
}

/// Any authenticated user with the read scope, whatever the method: for a `POST` that only
/// reads, such as a database query whose filter is too large for a query string.
pub struct Reader(pub Principal);

impl FromRequestParts<AppState> for Reader {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let principal = authenticate(parts, state)
            .await
            .map_err(|refusal| refusal.into_response(state))?;
        if !principal.can(Scope::Read) {
            return Err(missing_scope(Scope::Read));
        }
        Ok(Self(principal))
    }
}

impl FromRequestParts<AppState> for Authenticated {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let principal = authenticate(parts, state)
            .await
            .map_err(|refusal| refusal.into_response(state))?;
        let needed = if parts.method.is_safe() {
            Scope::Read
        } else {
            Scope::Write
        };
        if !principal.can(needed) {
            return Err(missing_scope(needed));
        }
        Ok(Self(principal))
    }
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let principal = authenticate(parts, state)
            .await
            .map_err(|refusal| refusal.into_response(state))?;
        if principal.is_admin() {
            Ok(Self(principal))
        } else if !principal.account_wide() {
            Err(bound_token(&principal))
        } else if principal.user.is_admin() {
            Err(missing_scope(Scope::Admin))
        } else {
            Err(ApiError::forbidden("only an admin may do this").into_response())
        }
    }
}

/// Why a request is not authenticated.
struct Refusal {
    error: ApiError,
    /// The session cookie it sent no longer works, so the answer clears it.
    clear_cookie: bool,
}

impl Refusal {
    fn new(error: ApiError) -> Self {
        Self {
            error,
            clear_cookie: false,
        }
    }

    fn into_response(self, state: &AppState) -> Response {
        let mut response = self.error.into_response();
        if self.clear_cookie {
            response
                .headers_mut()
                .insert(SET_COOKIE, state.web.clear_cookie());
        }
        response
    }
}

/// The principal of the bearer token, or else of the session cookie, noted as the one the
/// answer is for.
async fn authenticate(parts: &Parts, state: &AppState) -> Result<Principal, Refusal> {
    let principal = principal_of(parts, state).await?;
    if let Some(answered_for) = parts.extensions.get::<AnsweredFor>() {
        answered_for.note(principal.user.owner_id.unwrap_or(principal.user.id));
    }
    if let Some(grant_id) = principal.via_grant() {
        let span = tracing::Span::current();
        span.record("oauth.grant_id", tracing::field::display(grant_id));
        span.record("oauth.access", crate::mcp::access_label(&principal));
    }
    Ok(principal)
}

async fn principal_of(parts: &Parts, state: &AppState) -> Result<Principal, Refusal> {
    if let Some(header) = parts.headers.get(AUTHORIZATION) {
        return bearer(state, header).await.map_err(Refusal::new);
    }
    let Some(token) = state.web.session_token(&parts.headers) else {
        return Err(Refusal::new(ApiError::unauthenticated("sign in first")));
    };
    state
        .auth
        .authenticate_session(token)
        .await
        .map_err(|error| match error {
            AuthError::Unauthenticated => Refusal {
                error: ApiError::unauthenticated("the session has ended: sign in again"),
                clear_cookie: true,
            },
            other => Refusal::new(other.into()),
        })
}

/// The principal of an `Authorization` header's bearer token. The MCP server, which takes
/// no cookie, authenticates its requests with this alone.
pub(crate) async fn bearer(state: &AppState, header: &HeaderValue) -> Result<Principal, ApiError> {
    let token = header.to_str().ok().and_then(bearer_token).ok_or_else(|| {
        ApiError::unauthenticated("the Authorization header wants Bearer and an API token")
    })?;
    state
        .auth
        .authenticate_token(token)
        .await
        .map_err(|error| match error {
            AuthError::Unauthenticated => ApiError::unauthenticated(
                "the API token does not work: it is unknown, revoked or expired",
            ),
            other => other.into(),
        })
}

/// The token of an `Authorization` value of the Bearer scheme, whose name is matched
/// whatever its case (RFC 9110, section 11.1).
pub(crate) fn bearer_token(value: &str) -> Option<&str> {
    let (scheme, token) = value.trim_start().split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

fn bound_token(principal: &Principal) -> Response {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "token_bound",
        principal.bound_refusal(),
    )
    .into_response()
}

fn missing_scope(scope: Scope) -> Response {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "insufficient_scope",
        format!("this API token lacks the {scope} scope"),
    )
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::bearer_token;

    #[test]
    fn the_bearer_scheme_is_matched_whatever_its_case() {
        for value in [
            "Bearer nw_abc",
            "bearer nw_abc",
            "BEARER  nw_abc ",
            " Bearer nw_abc",
        ] {
            assert_eq!(bearer_token(value), Some("nw_abc"), "{value:?}");
        }
        for value in ["Basic abc", "Bearernw_abc", "Bearer", "nw_abc", ""] {
            assert_eq!(bearer_token(value), None, "{value:?}");
        }
    }
}
