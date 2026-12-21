//! The token endpoint, exchanging a code or a refresh token, and revocation (RFC 7009).
//!
//! A refresh token works once. Sent a second time, it ends its grant, as one of the two uses
//! was a copy's, but for the same client sending it again within [`REFRESH_GRACE`] of its
//! exchange while neither token that exchange gave was used: then the answer was likely lost
//! on the way, and the client is given the same two tokens again. To give them again without
//! keeping them, the exchange makes their secrets from the refresh token's own and a random
//! seed it keeps, which makes nothing without the refresh token.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;

use neon_domain::auth::Scope;
use neon_domain::oauth::{
    ACCESS_TOKEN_PREFIX, Access, Audience, Client, Endpoints, ErrorCode, Grant,
    REFRESH_TOKEN_PREFIX, TokenKind, check_verifier, narrowed, refreshed_scopes,
};
use neon_domain::settings::Secret;
use neon_store::oauth::{self as repo, FoundGrant, Token};
use sqlx::PgConnection;
use tracing::{debug, info, warn};
use uuid::Uuid;

use super::access::access_settings;
use super::{OAuthError, OAuthService};
use crate::crypto::{hash_secret, new_secret, pkce_matches};
use crate::ratelimit::Bucket;

/// The longest code or token read. Longer text matches nothing.
const MAX_SECRET: usize = 128;

/// How long after a refresh token's exchange the same client may send it again, while
/// neither token the exchange gave was used, and be given those two again, rather than
/// have its grant ended.
pub const REFRESH_GRACE: Duration = Duration::from_secs(30);

/// Bytes in the seed a refresh token's exchange makes its tokens' secrets from.
const SEED_BYTES: usize = 32;

type HmacSha256 = Hmac<Sha256>;

/// The secrets of the access token and refresh token an exchange of the refresh token
/// `old` gives, made from it and `seed`: the same for the same two, and nothing anyone can
/// make without both.
fn successor_secrets(old: &str, seed: &[u8]) -> Result<(String, String), OAuthError> {
    let derive = |prefix: &str, label: &[u8]| -> Result<String, OAuthError> {
        let mut mac = HmacSha256::new_from_slice(seed)
            .map_err(|_| OAuthError::Internal("a seed HMAC does not take".to_owned()))?;
        mac.update(label);
        mac.update(&[0]);
        mac.update(old.as_bytes());
        let mut secret = String::with_capacity(prefix.len() + 43);
        secret.push_str(prefix);
        URL_SAFE_NO_PAD.encode_string(mac.finalize().into_bytes(), &mut secret);
        Ok(secret)
    };
    Ok((
        derive(ACCESS_TOKEN_PREFIX, b"access")?,
        derive(REFRESH_TOKEN_PREFIX, b"refresh")?,
    ))
}

/// Why a code or refresh token of workspace access gives no tokens once each of its
/// workspaces left the grant.
const NO_WORKSPACE_LEFT: &str = "none of its workspaces is granted any more";

/// A request to the token endpoint, as its form has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenRequest {
    pub grant_type: Option<String>,
    pub client_id: Option<String>,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
    pub scope: Option<String>,
    pub resource: Option<String>,
}

/// What the token endpoint gives: an access token, and a refresh token that works once.
/// Their secrets exist only here and in the answer.
#[derive(Debug, Clone)]
pub struct IssuedTokens {
    pub access_token: Secret,
    pub refresh_token: Secret,
    /// How long the access token works.
    pub expires_in: Duration,
    pub scopes: Vec<Scope>,
}

fn invalid_request(description: &str) -> OAuthError {
    OAuthError::protocol(ErrorCode::InvalidRequest, description)
}

fn invalid_grant(description: &str) -> OAuthError {
    OAuthError::protocol(ErrorCode::InvalidGrant, description)
}

fn invalid_target(description: &str) -> OAuthError {
    OAuthError::protocol(ErrorCode::InvalidTarget, description)
}

impl OAuthService {
    /// Exchanges a code, with its PKCE verifier, or a refresh token, for an access token
    /// and a new refresh token. A code or refresh token used a second time means one of the
    /// two uses was a copy: its grant is revoked with every token issued from it, and the
    /// person connects the client again. The same client sending a refresh token again within
    /// [`REFRESH_GRACE`], while neither token its exchange gave was used, is given those two
    /// again instead.
    pub async fn token(
        &self,
        request: &TokenRequest,
        endpoints: &Endpoints,
    ) -> Result<IssuedTokens, OAuthError> {
        self.observe("token", async {
            let client_id = request
                .client_id
                .as_deref()
                .ok_or_else(|| invalid_request("the request names no client_id"))?;
            let client = self.client(client_id).await?;
            let audience = match request.resource.as_deref() {
                None => None,
                Some(indicator) => Some(endpoints.audience_of(indicator).ok_or_else(|| {
                    invalid_target(
                        "the resource is this server's MCP endpoint, /mcp, or its API, /api/v1",
                    )
                })?),
            };
            let exchanging = request.grant_type.as_deref() == Some("authorization_code");
            let mut tx = self.pool().begin().await?;
            let issued = match request.grant_type.as_deref() {
                Some("authorization_code") => {
                    self.exchange(&mut tx, &client, request, audience).await
                }
                Some("refresh_token") => self.refresh(&mut tx, &client, request, audience).await,
                Some(_) => Err(Refused(OAuthError::protocol(
                    ErrorCode::UnsupportedGrantType,
                    "the grant types are authorization_code and refresh_token",
                ))),
                None => Err(Refused(invalid_request("the request names no grant_type"))),
            };
            let Issue {
                grant,
                scopes,
                access,
                rotated,
            } = match issued {
                Ok(issued) => issued,
                Err(Again(tokens)) => {
                    tx.commit().await?;
                    info!(client_id = %client.id, "OAuth refresh token sent again within its grace: the same tokens given");
                    return Ok(tokens);
                }
                Err(Reused(grant_id, what)) => {
                    let revoked = repo::delete_grant(&mut *tx, grant_id).await?;
                    tx.commit().await?;
                    warn!(%grant_id, client_id = %client.id, "OAuth grant revoked: {what} used twice");
                    if let Some(grant) = revoked {
                        self.grant_changed(grant.user_id);
                    }
                    return Err(invalid_grant(&format!(
                        "the {what} was used already: everything issued from it is revoked"
                    )));
                }
                Err(Refused(error)) => return Err(error),
            };
            let tokens = self
                .issue(&mut tx, &grant, scopes, &access, rotated.as_ref())
                .await?;
            tx.commit().await?;
            let level = access.level().as_str();
            if exchanging {
                info!(grant_id = %grant.id, client_id = %grant.client_id, access = level, scopes = ?tokens.scopes, "OAuth code exchanged for tokens");
            } else {
                debug!(grant_id = %grant.id, client_id = %grant.client_id, access = level, scopes = ?tokens.scopes, "OAuth tokens refreshed");
            }
            Ok(tokens)
        })
        .await
    }

    /// The code's grant, and the scopes and access of its tokens: what the code was given
    /// that the grant still has. The code is marked used. Refused, the code stays as it was,
    /// so a client that sent a wrong parameter may try again within its minute. A resource
    /// named must be the one the code was given for.
    ///
    /// It locks the grant, then the code, the order in which revoking a grant locks them,
    /// so that an exchange and a revocation or a second exchange take turns.
    async fn exchange(
        &self,
        tx: &mut PgConnection,
        client: &Client,
        request: &TokenRequest,
        audience: Option<Audience>,
    ) -> Result<Issue, Outcome> {
        let (Some(code), Some(redirect_uri), Some(verifier)) = (
            request.code.as_deref(),
            request.redirect_uri.as_deref(),
            request.code_verifier.as_deref(),
        ) else {
            return Err(Refused(invalid_request(
                "a code needs its redirect_uri and code_verifier",
            )));
        };
        if code.len() > MAX_SECRET {
            return Err(Refused(invalid_grant("no such code")));
        }
        let hash = hash_secret(code);
        let locked = repo::lock_grant_of_code(&mut *tx, &hash)
            .await
            .map_err(failed)?;
        let found = match locked {
            Some(_) => repo::lock_code(&mut *tx, &hash).await.map_err(failed)?,
            None => None,
        };
        let Some(found) = found else {
            return Err(Refused(invalid_grant("no such code")));
        };
        if found.used_at.is_some() {
            return Err(Reused(found.grant_id, "code"));
        }
        self.limit_exchanges(found.grant_id).await?;
        let now = self.now();
        let grant = self.working_grant(&mut *tx, found.grant_id, client).await?;
        if now >= found.expires_at {
            return Err(Refused(invalid_grant("the code expired")));
        }
        if redirect_uri != found.redirect_uri {
            return Err(Refused(invalid_grant(
                "the redirect_uri is not the one the code was given to",
            )));
        }
        if !check_verifier(verifier) || !pkce_matches(verifier, &found.challenge) {
            return Err(Refused(invalid_grant("the code_verifier does not match")));
        }
        if audience.is_some_and(|audience| audience != found.audience) {
            return Err(Refused(invalid_target(
                "the resource is not the one the code was given for",
            )));
        }
        let scopes = narrowed(&found.scopes, &grant.scopes);
        if scopes.is_empty() {
            return Err(Refused(invalid_grant(
                "none of the scopes is granted any more",
            )));
        }
        let access = found.access.intersect(&grant.access);
        if access.reaches_nothing() {
            return Err(Refused(invalid_grant(NO_WORKSPACE_LEFT)));
        }
        repo::use_code(&mut *tx, &hash, now).await.map_err(failed)?;
        Ok(Issue {
            grant,
            scopes,
            access,
            rotated: None,
        })
    }

    /// The refresh token's grant, and the scopes and access of its successor: what the
    /// refresh token had that the grant still has, never more. The token is marked used.
    /// Refused, it stays as it was, so a client whose agent is suspended for now may
    /// refresh once it resumes. A resource named must be the one the grant was last
    /// allowed for, as its scopes are those last allowed.
    ///
    /// It locks the grant, then the refresh token, as [`exchange`](Self::exchange) does.
    async fn refresh(
        &self,
        tx: &mut PgConnection,
        client: &Client,
        request: &TokenRequest,
        audience: Option<Audience>,
    ) -> Result<Issue, Outcome> {
        let Some(secret) = request.refresh_token.as_deref() else {
            return Err(Refused(invalid_request(
                "the request names no refresh_token",
            )));
        };
        if !secret.starts_with(REFRESH_TOKEN_PREFIX) || secret.len() > MAX_SECRET {
            return Err(Refused(invalid_grant("no such refresh token")));
        }
        let hash = hash_secret(secret);
        let locked = repo::lock_grant_of_refresh(&mut *tx, &hash)
            .await
            .map_err(failed)?;
        let found = match locked {
            Some(_) => repo::lock_refresh(&mut *tx, &hash).await.map_err(failed)?,
            None => None,
        };
        let Some(old) = found else {
            return Err(Refused(invalid_grant("no such refresh token")));
        };
        if old.used_at.is_some() {
            return match self.again(&mut *tx, client, &old, secret).await {
                Ok(Some(tokens)) => Err(Again(tokens)),
                Ok(None) => Err(Reused(old.grant_id, "refresh token")),
                Err(error) => Err(Refused(error)),
            };
        }
        self.limit_exchanges(old.grant_id).await?;
        let now = self.now();
        let grant = self.working_grant(&mut *tx, old.grant_id, client).await?;
        if now >= old.expires_at {
            return Err(Refused(invalid_grant("the refresh token expired")));
        }
        if audience.is_some_and(|audience| audience != grant.audience) {
            return Err(Refused(invalid_target(
                "the resource is not the one the grant was allowed for",
            )));
        }
        let scopes = refreshed_scopes(request.scope.as_deref(), &old.scopes, &grant.scopes)
            .map_err(|problem| Refused(OAuthError::Protocol(problem)))?;
        let access = old.access.intersect(&grant.access);
        if access.reaches_nothing() {
            return Err(Refused(invalid_grant(NO_WORKSPACE_LEFT)));
        }
        repo::use_token(&mut *tx, old.id, now)
            .await
            .map_err(failed)?;
        Ok(Issue {
            grant,
            scopes,
            access,
            rotated: Some(Rotation {
                old: old.id,
                secret: secret.to_owned(),
            }),
        })
    }

    /// The tokens the exchange of the refresh token `old`, of secret `secret`, gave, for its
    /// grant's client sending it again within [`REFRESH_GRACE`] of that exchange, while
    /// neither token was used and the access token still works; `None` otherwise, when the
    /// second use is a copy's.
    async fn again(
        &self,
        conn: &mut PgConnection,
        client: &Client,
        old: &Token,
        secret: &str,
    ) -> Result<Option<IssuedTokens>, OAuthError> {
        let now = self.now();
        let Some(used) = old.used_at else {
            return Ok(None);
        };
        if now < used || now - used >= REFRESH_GRACE {
            return Ok(None);
        }
        let ours = repo::grant(&mut *conn, old.grant_id)
            .await?
            .is_some_and(|grant| grant.client_id == client.id);
        if !ours {
            return Ok(None);
        }
        let Some(next) = repo::successors(&mut *conn, old.id).await? else {
            return Ok(None);
        };
        if next.access.used_at.is_some()
            || next.refresh.used_at.is_some()
            || now >= next.access.expires_at
        {
            return Ok(None);
        }
        let (access, refresh) = successor_secrets(secret, &next.seed)?;
        if hash_secret(&access) != next.access_hash || hash_secret(&refresh) != next.refresh_hash {
            return Ok(None);
        }
        Ok(Some(IssuedTokens {
            access_token: Secret::new(access),
            refresh_token: Secret::new(refresh),
            expires_in: (next.access.expires_at - now).unsigned_abs(),
            scopes: next.access.scopes,
        }))
    }

    /// Takes an exchange from the grant's rate limit. A refresh token spent stays until it
    /// expires, so that a second use is caught, and the limit bounds how many one grant
    /// keeps, however fast its client refreshes. A second use is never limited: it ends
    /// the grant at once.
    async fn limit_exchanges(&self, grant_id: Uuid) -> Result<(), Outcome> {
        self.limit(Bucket::OAuthToken, &grant_id.to_string())
            .await
            .map_err(Refused)
    }

    /// The grant of a code or refresh token, while it is the client's and works.
    async fn working_grant(
        &self,
        conn: &mut PgConnection,
        id: Uuid,
        client: &Client,
    ) -> Result<Grant, Outcome> {
        let found = repo::found_grant(&mut *conn, id).await.map_err(failed)?;
        let Some(FoundGrant {
            grant, standing, ..
        }) = found
        else {
            return Err(Refused(invalid_grant("the grant was revoked")));
        };
        if grant.client_id != client.id {
            return Err(Refused(invalid_grant("the grant is another client's")));
        }
        if !standing.works(&grant, &access_settings(&self.settings())) {
            return Err(Refused(invalid_grant(
                "the grant does not work now: its person cannot sign in or is out of its \
                 workspaces, the agent it acts as is suspended or switched off, or full \
                 access is turned off",
            )));
        }
        Ok(grant)
    }

    /// A new access token and refresh token of `grant`, with `scopes` and `access`: for the
    /// exchange of a refresh token, `rotated`, made from it and a seed kept with it, for the
    /// same client to be given again within [`REFRESH_GRACE`].
    async fn issue(
        &self,
        conn: &mut PgConnection,
        grant: &Grant,
        scopes: Vec<Scope>,
        reach: &Access,
        rotated: Option<&Rotation>,
    ) -> Result<IssuedTokens, OAuthError> {
        let now = self.now();
        let (access, refresh, seed) = match rotated {
            Some(rotation) => {
                let mut seed = [0u8; SEED_BYTES];
                rand::fill(&mut seed);
                let (access, refresh) = successor_secrets(&rotation.secret, &seed)?;
                (access, refresh, Some(seed))
            }
            None => (
                new_secret(ACCESS_TOKEN_PREFIX),
                new_secret(REFRESH_TOKEN_PREFIX),
                None,
            ),
        };
        let access_ttl = self.access_ttl();
        let mut ids = Vec::with_capacity(2);
        for (secret, kind, ttl) in [
            (&access, TokenKind::Access, access_ttl),
            (&refresh, TokenKind::Refresh, self.refresh_ttl()),
        ] {
            let token = Token {
                id: Uuid::now_v7(),
                grant_id: grant.id,
                kind,
                scopes: scopes.clone(),
                access: reach.clone(),
                created_at: now,
                expires_at: now + ttl,
                used_at: None,
            };
            repo::insert_token(&mut *conn, &hash_secret(secret), &token).await?;
            ids.push(token.id);
        }
        if let (Some(rotation), Some(seed), [access_id, refresh_id]) =
            (rotated, seed, ids.as_slice())
        {
            repo::record_successors(&mut *conn, rotation.old, *access_id, *refresh_id, &seed)
                .await?;
        }
        repo::touch_grant(&mut *conn, grant.id, now).await?;
        repo::touch_client(&mut *conn, grant.client_id, now).await?;
        Ok(IssuedTokens {
            access_token: Secret::new(access),
            refresh_token: Secret::new(refresh),
            expires_in: access_ttl,
            scopes,
        })
    }

    /// Revokes the grant of an access or refresh token, as its client asks when it signs
    /// out (RFC 7009): every token of it stops working. A token that is unknown, or
    /// another client's, changes nothing, and the answer is the same.
    pub async fn revoke(
        &self,
        token: Option<&str>,
        client_id: Option<&str>,
    ) -> Result<(), OAuthError> {
        self.observe("revoke", async {
            let token = token.ok_or_else(|| invalid_request("the request names no token"))?;
            let client_id =
                client_id.ok_or_else(|| invalid_request("the request names no client_id"))?;
            let client = self.client(client_id).await?;
            let ours = token.starts_with(ACCESS_TOKEN_PREFIX)
                || token.starts_with(REFRESH_TOKEN_PREFIX);
            if !ours || token.len() > MAX_SECRET {
                return Ok(());
            }
            let Some(found) = repo::token(self.pool(), &hash_secret(token)).await? else {
                return Ok(());
            };
            let mut tx = self.pool().begin().await?;
            let owned = repo::grant(&mut *tx, found.grant_id)
                .await?
                .is_some_and(|grant| grant.client_id == client.id);
            if !owned {
                return Ok(());
            }
            let revoked = repo::delete_grant(&mut *tx, found.grant_id).await?;
            tx.commit().await?;
            if let Some(grant) = revoked {
                info!(grant_id = %grant.id, client_id = %client.id, "OAuth grant revoked by its client");
                self.grant_changed(grant.user_id);
            }
            Ok(())
        })
        .await
    }

    /// The client of a token request, which public clients name to identify themselves.
    async fn client(&self, client_id: &str) -> Result<Client, OAuthError> {
        let unknown = || OAuthError::protocol(ErrorCode::InvalidClient, "no such client");
        let id = Uuid::try_parse(client_id).map_err(|_| unknown())?;
        repo::client(self.pool(), id).await?.ok_or_else(unknown)
    }
}

/// What an exchange gives tokens of: the grant, and their scopes and access; and for a
/// refresh token's, the token exchanged.
struct Issue {
    grant: Grant,
    scopes: Vec<Scope>,
    access: Access,
    rotated: Option<Rotation>,
}

/// A refresh token exchanged: its id and its secret, which the new tokens' secrets are made
/// from.
struct Rotation {
    old: Uuid,
    secret: String,
}

/// Why an exchange gave no new tokens.
enum Outcome {
    /// The refresh token was sent again within its grace: the tokens its exchange gave.
    Again(IssuedTokens),
    /// The code or refresh token of the grant was used before.
    Reused(Uuid, &'static str),
    Refused(OAuthError),
}

use Outcome::{Again, Refused, Reused};

fn failed(error: sqlx::Error) -> Outcome {
    Refused(OAuthError::Database(error))
}
