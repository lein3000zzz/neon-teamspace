//! `/api/v1/admin`: accounts, invites, requests to join, runtime settings, their history and
//! mail. Every route needs an admin: a session of one, or their API token with the admin scope.
//! Making accounts, changing their role or disable, the settings that say where secrets go, and
//! a test mail to another address than the admin's own need the session.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use neon_app::auth::{InviteSpec, NewAccount, UserUpdate};
use neon_app::mail;
use neon_app::settings::{Change, mcp, oauth};
use neon_domain::auth::JoinRequestStatus;
use neon_domain::settings::{Kind, Problem, Secret, Source};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::dto::{CodeRequest, CreatedInvite, Invite, Role, User};
use super::error::{ApiError, ErrorBody};
use super::extract::{Json as JsonBody, Path, Query};
use super::principal::Admin;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListUsers {
    /// Accounts on the page, 1 to 200; 50 when absent.
    pub limit: Option<i64>,
    /// The `next` of the page before.
    pub after: Option<Uuid>,
}

/// A page of accounts in the order they were made.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UserPage {
    pub users: Vec<User>,
    /// Pass it as `after` for the next page; absent on the last one.
    pub next: Option<Uuid>,
}

#[utoipa::path(
    get,
    path = "/admin/users",
    tag = "admin",
    summary = "List accounts",
    params(ListUsers),
    responses(
        (status = OK, description = "A page of accounts.", body = UserPage),
        (status = BAD_REQUEST, description = "invalid_input or invalid_query.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_users(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Query(query): Query<ListUsers>,
) -> Result<JsonBody<UserPage>, ApiError> {
    let page = state
        .auth
        .list_users(&admin, query.after, query.limit)
        .await?;
    Ok(JsonBody(UserPage {
        users: page.users.into_iter().map(User::from).collect(),
        next: page.next,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateUser {
    #[schema(example = "ada@example.com")]
    pub email: String,
    #[schema(format = Password)]
    pub password: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// `user` when absent.
    #[serde(default)]
    pub role: Option<Role>,
}

#[utoipa::path(
    post,
    path = "/admin/users",
    tag = "admin",
    summary = "Create an account",
    description = "Works whatever the registration mode, closed included. The address counts as \
                   verified. Only from a browser session: an API token invites people instead.",
    request_body = CreateUser,
    responses(
        (status = CREATED, description = "The account.", body = User),
        (status = BAD_REQUEST, description = "invalid_input, invalid_email or weak_password.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, as for an API token, or insufficient_scope.", body = ErrorBody),
        (status = CONFLICT, description = "email_taken.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn create_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    JsonBody(body): JsonBody<CreateUser>,
) -> Result<(StatusCode, JsonBody<User>), ApiError> {
    let user = state
        .auth
        .create_user(
            &admin,
            NewAccount {
                email: body.email,
                password: Secret::new(body.password),
                display_name: body.display_name,
                role: body.role.unwrap_or(Role::User).into(),
            },
        )
        .await?;
    Ok((StatusCode::CREATED, JsonBody(user.into())))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateUser {
    #[serde(default)]
    pub role: Option<Role>,
    /// Disabling signs the account out everywhere.
    #[serde(default)]
    pub disabled: Option<bool>,
    /// True marks the address verified; it cannot be made false.
    #[serde(default)]
    pub email_verified: Option<bool>,
}

#[utoipa::path(
    patch,
    path = "/admin/users/{id}",
    tag = "admin",
    summary = "Change an account's role, disable or enable it, or verify its address",
    description = "Changes only what the body names. The last admin who can sign in can be \
                   neither demoted nor disabled. A change of role or of the disable needs a \
                   browser session; an API token may only verify the address.",
    params(("id" = Uuid, Path, description = "The account's id.")),
    request_body = UpdateUser,
    responses(
        (status = OK, description = "The account.", body = User),
        (status = BAD_REQUEST, description = "invalid_input.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, as for an API token changing a role or the disable, or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "last_admin.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn update_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
    JsonBody(body): JsonBody<UpdateUser>,
) -> Result<JsonBody<User>, ApiError> {
    let update = UserUpdate {
        role: body.role.map(Into::into),
        disabled: body.disabled,
        email_verified: body.email_verified,
    };
    let user = state.auth.update_user(&admin, id, update).await?;
    Ok(JsonBody(user.into()))
}

#[utoipa::path(
    post,
    path = "/admin/users/{id}/verification",
    tag = "admin",
    summary = "Mail an account its verification link again",
    params(("id" = Uuid, Path, description = "The account's id.")),
    responses(
        (status = NO_CONTENT, description = "The link was made and its mail queued."),
        (status = BAD_REQUEST, description = "invalid_input: verified already.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "mail_not_set_up, saying what is missing.", body = ErrorBody),
        (status = TOO_MANY_REQUESTS, description = "rate_limited: one a minute, five a day.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn send_verification(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.auth.send_verification_link(&admin, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct InviteList {
    /// Newest first.
    pub invites: Vec<Invite>,
    /// Whether invites can be mailed now: switched on, and mail set up.
    pub by_email: bool,
}

#[utoipa::path(
    get,
    path = "/admin/invites",
    tag = "admin",
    summary = "List invites",
    description = "Each invite with who signed up with it. Codes are not listed: copy one with \
                   `GET /admin/invites/{id}/code`.",
    responses(
        (status = OK, description = "The invites.", body = InviteList),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_invites(
    State(state): State<AppState>,
    Admin(admin): Admin,
) -> Result<JsonBody<InviteList>, ApiError> {
    let now = OffsetDateTime::now_utc();
    let invites = state.auth.list_invites(&admin).await?;
    Ok(JsonBody(InviteList {
        invites: invites
            .into_iter()
            .map(|entry| Invite::new(entry.invite, entry.signups, now))
            .collect(),
        by_email: state.auth.invite_email_available(),
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInvite {
    /// Mails the invite there; only that address signs up with it, once. The server makes
    /// its code and its end, so it takes none of the fields below.
    #[serde(default)]
    pub email: Option<String>,
    /// 8 to 64 letters, digits, `-` and `_`, matched whatever their case; made by the
    /// server when absent.
    #[serde(default)]
    pub code: Option<String>,
    /// 1 to 1000; 1 when absent.
    #[serde(default)]
    pub max_uses: Option<i32>,
    /// After now and within a year; `auth.invite_ttl` from now when absent.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

#[utoipa::path(
    post,
    path = "/admin/invites",
    tag = "admin",
    summary = "Create an invite",
    description = "With an address, mails the invite there, naming the admin: the mail is \
                   queued with the invite, and `queued` is true.",
    request_body = CreateInvite,
    responses(
        (status = CREATED, description = "The invite and its code.", body = CreatedInvite),
        (status = BAD_REQUEST, description = "invalid_input or invalid_email.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, insufficient_scope or invite_email_off.", body = ErrorBody),
        (status = CONFLICT, description = "invite_code_taken, or email_taken: the address has an account.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn create_invite(
    State(state): State<AppState>,
    Admin(admin): Admin,
    JsonBody(body): JsonBody<CreateInvite>,
) -> Result<(StatusCode, JsonBody<CreatedInvite>), ApiError> {
    let email = body.email.filter(|email| !email.trim().is_empty());
    let (created, queued) = match email {
        Some(email) => {
            if body.code.is_some() || body.max_uses.is_some() || body.expires_at.is_some() {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "a mailed invite admits its address once, with a code and an end the server picks",
                ));
            }
            let created = state.auth.invite_by_email(&admin, &email).await?;
            (created, Some(true))
        }
        None => {
            let spec = InviteSpec {
                code: body.code.map(Secret::new),
                max_uses: body.max_uses,
                expires_at: body.expires_at,
            };
            (state.auth.create_invite(&admin, spec).await?, None)
        }
    };
    Ok((
        StatusCode::CREATED,
        JsonBody(created_invite(created, queued)),
    ))
}

fn created_invite(created: neon_app::auth::CreatedInvite, queued: Option<bool>) -> CreatedInvite {
    CreatedInvite {
        code: created.code.expose().to_owned(),
        invite: Invite::new(created.invite, Vec::new(), OffsetDateTime::now_utc()),
        queued,
    }
}

/// What keeps a typed code from making an invite.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct InviteCodeCheck {
    /// Its form, or another invite having it; absent when it can make one.
    pub problem: Option<String>,
}

#[utoipa::path(
    post,
    path = "/admin/invites/check",
    tag = "admin",
    summary = "Check a code as it is typed",
    request_body = CodeRequest,
    responses(
        (status = OK, description = "The problem, if any.", body = InviteCodeCheck),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn check_invite_code(
    State(state): State<AppState>,
    Admin(admin): Admin,
    JsonBody(body): JsonBody<CodeRequest>,
) -> Result<JsonBody<InviteCodeCheck>, ApiError> {
    let problem = state
        .auth
        .check_invite_code(&admin, &Secret::new(body.code))
        .await?;
    Ok(JsonBody(InviteCodeCheck {
        problem: problem.map(str::to_owned),
    }))
}

/// An invite's code, to copy again.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct InviteCode {
    pub code: String,
}

#[utoipa::path(
    get,
    path = "/admin/invites/{id}/code",
    tag = "admin",
    summary = "Copy an invite's code again",
    description = "Opens the code's sealed copy, which is kept while a secret key is configured.",
    params(("id" = Uuid, Path, description = "The invite's id.")),
    responses(
        (status = OK, description = "The code.", body = InviteCode),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "code_unavailable: it was not kept, or its key is gone.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn invite_code(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
) -> Result<JsonBody<InviteCode>, ApiError> {
    let code = state.auth.invite_code_of(&admin, id).await?;
    Ok(JsonBody(InviteCode {
        code: code.expose().to_owned(),
    }))
}

#[utoipa::path(
    post,
    path = "/admin/invites/{id}/revoke",
    tag = "admin",
    summary = "Revoke an invite",
    description = "It admits no more sign-ups, and stays listed.",
    params(("id" = Uuid, Path, description = "The invite's id.")),
    responses(
        (status = NO_CONTENT, description = "Revoked."),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn revoke_invite(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.auth.revoke_invite(&admin, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where a request to join is.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JoinStatus {
    Pending,
    Approved,
    Denied,
}

/// A confirmed request to join.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JoinRequest {
    pub id: Uuid,
    pub email: String,
    /// Theirs, plain text.
    pub note: String,
    pub status: JoinStatus,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decided_by: Option<Uuid>,
    /// The invite an approval made.
    pub invite_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct JoinRequestList {
    /// Those waiting first, then those decided in the last 30 days.
    pub requests: Vec<JoinRequest>,
}

#[utoipa::path(
    get,
    path = "/admin/join-requests",
    tag = "admin",
    summary = "List requests to join",
    description = "Only confirmed requests: an address must open its mailed link first.",
    responses(
        (status = OK, description = "The requests.", body = JoinRequestList),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_join_requests(
    State(state): State<AppState>,
    Admin(admin): Admin,
) -> Result<JsonBody<JoinRequestList>, ApiError> {
    let requests = state.auth.list_join_requests(&admin).await?;
    Ok(JsonBody(JoinRequestList {
        requests: requests
            .into_iter()
            .map(|request| JoinRequest {
                status: match request.status() {
                    JoinRequestStatus::Approved => JoinStatus::Approved,
                    JoinRequestStatus::Denied => JoinStatus::Denied,
                    JoinRequestStatus::Pending | JoinRequestStatus::Unconfirmed => {
                        JoinStatus::Pending
                    }
                },
                id: request.id,
                email: request.email,
                note: request.note,
                created_at: request.created_at,
                confirmed_at: request.confirmed_at,
                decided_at: request.decided_at,
                decided_by: request.decided_by,
                invite_id: request.invite_id,
            })
            .collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/admin/join-requests/{id}/approve",
    tag = "admin",
    summary = "Approve a request to join",
    description = "Makes an invite bound to the request's address, for one sign-up, and mails it \
                   there, the mail queued with the invite. While mail is not set up the invite \
                   is made all the same, `queued` is false, and the code can be handed over.",
    params(("id" = Uuid, Path, description = "The request's id.")),
    responses(
        (status = OK, description = "The invite and its code.", body = CreatedInvite),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: no such request, or it is not waiting.", body = ErrorBody),
        (status = CONFLICT, description = "email_taken: the address has an account.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn approve_join(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
) -> Result<JsonBody<CreatedInvite>, ApiError> {
    let (created, queued) = state.auth.approve_join(&admin, id).await?;
    Ok(JsonBody(created_invite(created, Some(queued))))
}

#[utoipa::path(
    post,
    path = "/admin/join-requests/{id}/deny",
    tag = "admin",
    summary = "Deny a request to join",
    description = "The address may ask again in 30 days, and is told so by mail while \
                   `auth.request_denied_mail` is on and mail is set up.",
    params(("id" = Uuid, Path, description = "The request's id.")),
    responses(
        (status = NO_CONTENT, description = "Denied."),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: no such request, or it is not waiting.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn deny_join(
    State(state): State<AppState>,
    Admin(admin): Admin,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.auth.deny_join(&admin, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Where a setting's value comes from.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    Env,
    Yaml,
    Database,
    Default,
}

/// A runtime setting as admins see it, with secrets redacted.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Setting {
    #[schema(example = "auth.registration")]
    pub key: String,
    /// Its name as people read it, which the admin page shows, with the key beside it.
    #[schema(example = "Registration")]
    pub label: String,
    /// `bool`, `integer`, `string`, `enum`, `duration`, `set` or `secret`.
    #[schema(example = "enum")]
    pub kind: String,
    /// An enum's options, or those a set picks from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    /// What it does, in full, as the settings reference says.
    pub description: String,
    /// What it does in a line or two, which the admin page shows: the description itself
    /// where that is short.
    pub summary: String,
    /// A secret shows as `[redacted]` when set, and empty when not.
    pub value: Json,
    pub default: Json,
    pub source: SettingSource,
    /// Set by the environment or the config file, so it cannot change here.
    pub pinned: bool,
    /// Changes only from a browser session, never with a token: a secret, a setting that
    /// says where one goes, such as the mail server, or one that says what tokens may do.
    pub browser_only: bool,
    #[schema(example = "NEON_SETTINGS__AUTH__REGISTRATION")]
    pub env_var: String,
}

/// Whether mail can go, and how it went lately.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MailStatus {
    /// Mail can go now: `mail.enabled` on, `mail.host` and `mail.from` set, a secret key in
    /// `secrets.keys` to seal it while it waits, and `server.public_url` for its links.
    pub configured: bool,
    /// What is missing, while it cannot go.
    #[schema(example = "mail.host is not set")]
    pub problem: Option<String>,
    /// When the mail server last took a mail, since the server started.
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_sent_at: Option<OffsetDateTime>,
    /// The last delivery that failed, since the server started.
    pub last_failure: Option<MailFailure>,
}

/// A delivery that failed.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MailFailure {
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// The kind of mail: `verification`, `password_reset`, `password_changed`, `invite`,
    /// `join_confirmation`, `join_denied`, `join_requested` or `test`.
    #[schema(example = "test")]
    pub kind: String,
    /// What the mail server answered, or why it could not be reached.
    #[schema(example = "permanent error (535): 5.7.8 Authentication credentials invalid")]
    pub error: String,
    /// It will not be tried again: the server refused the address, or the link expired.
    pub permanent: bool,
}

impl From<mail::MailStatus> for MailStatus {
    fn from(status: mail::MailStatus) -> Self {
        Self {
            configured: status.configured,
            problem: status.problem,
            last_sent_at: status.deliveries.last_sent_at,
            last_failure: status.deliveries.last_failure.map(|failure| MailFailure {
                at: failure.at,
                kind: failure.kind.to_owned(),
                error: failure.error,
                permanent: failure.permanent,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SettingList {
    /// In key order.
    pub settings: Vec<Setting>,
    pub mail: MailStatus,
    /// `secrets.keys` holds a key, which secret settings are sealed with: without one, they
    /// cannot be saved, mail cannot go, and webhooks cannot keep their secrets.
    pub secret_key_configured: bool,
}

fn setting_list(state: &AppState) -> SettingList {
    SettingList {
        mail: state.auth.mail_status().into(),
        secret_key_configured: state.settings.has_secret_key(),
        settings: state
            .settings
            .entries()
            .into_iter()
            .map(|entry| Setting {
                key: entry.key.to_owned(),
                label: entry.label.to_owned(),
                kind: entry.kind.to_string(),
                options: match entry.kind {
                    Kind::Enum(options) | Kind::Set(options) => {
                        Some(options.iter().map(|o| (*o).to_owned()).collect())
                    }
                    _ => None,
                },
                description: entry.description.to_owned(),
                summary: entry.summary.to_owned(),
                value: entry.value,
                default: entry.default,
                pinned: entry.source.is_pinned(),
                browser_only: entry.browser_only,
                source: match entry.source {
                    Source::Env => SettingSource::Env,
                    Source::Yaml => SettingSource::Yaml,
                    Source::Database => SettingSource::Database,
                    Source::Default => SettingSource::Default,
                },
                env_var: entry.env_var,
            })
            .collect(),
    }
}

#[utoipa::path(
    get,
    path = "/admin/settings",
    tag = "admin",
    summary = "List runtime settings",
    description = "Every setting with its label, value, default and where the value comes \
                   from; whether mail can go; and whether a secret key is configured.",
    responses(
        (status = OK, description = "The settings.", body = SettingList),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_settings(
    State(state): State<AppState>,
    Admin(_): Admin,
) -> JsonBody<SettingList> {
    JsonBody(setting_list(&state))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettings {
    /// By key: the new value, as JSON of the setting's type, a list of options for a set,
    /// or null to go back to the default.
    #[schema(value_type = Object, example = json!({"auth.registration": "open", "auth.invite_ttl": "3d"}))]
    pub changes: BTreeMap<String, Option<Json>>,
}

#[utoipa::path(
    patch,
    path = "/admin/settings",
    tag = "admin",
    summary = "Change runtime settings",
    description = "Applies the changes together, at once and without a restart, or none of \
                   them: every value is checked, then the rules across settings. Settings \
                   pinned by the environment or the config file cannot change here. Secret \
                   settings need `secrets.keys`, as they are kept encrypted. Settings marked \
                   `browser_only` change only from a browser session.",
    request_body = UpdateSettings,
    responses(
        (status = OK, description = "The settings after the change.", body = SettingList),
        (status = BAD_REQUEST, description = "invalid_settings, with each problem.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, with a problem for each browser-only setting an API token tried to change; or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn update_settings(
    State(state): State<AppState>,
    Admin(admin): Admin,
    JsonBody(body): JsonBody<UpdateSettings>,
) -> Result<JsonBody<SettingList>, ApiError> {
    if !admin.via_session() {
        let registry = state.settings.registry();
        let held: Vec<Problem> = body
            .changes
            .keys()
            .filter(|key| registry.get(key).is_some_and(|def| def.is_browser_only()))
            .map(|key| {
                Problem::new(
                    key.as_str(),
                    "changes only from a browser session: it is a secret, says where one goes, or \
                     what tokens may do",
                )
            })
            .collect();
        if !held.is_empty() {
            if let Some(grant_id) = admin.via_grant() {
                tracing::info!(
                    user_id = %admin.user.id,
                    %grant_id,
                    operation = "update_settings",
                    "OAuth token refused a browser-only action"
                );
            }
            return Err(ApiError::forbidden(
                "an API token cannot change these settings: change them signed in at a browser",
            )
            .with_problems(held));
        }
    }
    let agents = body.changes.contains_key(mcp::IDENTITIES.name())
        || body.changes.contains_key(oauth::FULL_ACCESS.name());
    let changes = body.changes.into_iter().map(|(key, value)| {
        let change = value.map_or(Change::Reset, Change::Set);
        (key, change)
    });
    state.settings.update(changes, Some(admin.user.id)).await?;
    if agents {
        // Agents' open connections close at once while agents are off, and those of OAuth
        // tokens at once while their mode, or full access, is.
        state.workspaces.agents_switched();
    }
    Ok(JsonBody(setting_list(&state)))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListSettingChanges {
    /// Changes on the page, 1 to 200; 50 when absent.
    pub limit: Option<i64>,
    /// The `next` of the page before.
    pub after: Option<Uuid>,
}

/// The account that saved a change.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChangedBy {
    pub id: Uuid,
    /// Absent once the account is deleted.
    #[schema(example = "admin@example.com")]
    pub email: Option<String>,
    /// Absent once the account is deleted.
    #[schema(example = "Ada Lovelace")]
    pub display_name: Option<String>,
}

/// A change saved to a runtime setting.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SettingChange {
    pub id: Uuid,
    #[schema(example = "mail.host")]
    pub key: String,
    /// The setting's label; its key again once the server no longer has the setting.
    #[schema(example = "Mail server")]
    pub label: String,
    /// The setting is a secret, so its values show only as `[redacted]`, or empty while
    /// unset.
    pub secret: bool,
    /// What applied before the change, as `value` of `GET /admin/settings` showed it.
    pub old_value: Json,
    /// What applied after it.
    pub new_value: Json,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
    /// Absent for a change the server made itself.
    pub changed_by: Option<ChangedBy>,
}

/// A page of the settings' history, newest first.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SettingChangePage {
    pub changes: Vec<SettingChange>,
    /// Pass it as `after` for the next page; absent on the last one.
    pub next: Option<Uuid>,
}

/// Changes on a page of the settings' history, at most and when unsaid.
const MAX_CHANGES: i64 = 200;
const DEFAULT_CHANGES: i64 = 50;

#[utoipa::path(
    get,
    path = "/admin/settings/history",
    tag = "admin",
    summary = "List changes to runtime settings",
    description = "The changes saved with `PATCH /admin/settings`, newest first: who saved \
                   each, when, and the values before and after, a secret's redacted.",
    params(ListSettingChanges),
    responses(
        (status = OK, description = "A page of changes.", body = SettingChangePage),
        (status = BAD_REQUEST, description = "invalid_input or invalid_query.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden or insufficient_scope.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_setting_changes(
    State(state): State<AppState>,
    Admin(_): Admin,
    Query(query): Query<ListSettingChanges>,
) -> Result<JsonBody<SettingChangePage>, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_CHANGES);
    if !(1..=MAX_CHANGES).contains(&limit) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            format!("a page lists 1 to {MAX_CHANGES} changes"),
        ));
    }
    let page = state
        .settings
        .history(query.after, limit)
        .await
        .map_err(|error| {
            tracing::error!(%error, "reading the settings' history failed");
            ApiError::internal()
        })?;
    Ok(JsonBody(SettingChangePage {
        changes: page
            .changes
            .into_iter()
            .map(|change| SettingChange {
                id: change.id,
                key: change.key,
                label: change.label,
                secret: change.secret,
                old_value: change.old_value,
                new_value: change.new_value,
                changed_at: change.changed_at,
                changed_by: change.changed_by.map(|by| ChangedBy {
                    id: by.id,
                    email: by.email,
                    display_name: by.display_name,
                }),
            })
            .collect(),
        next: page.next,
    }))
}

/// Where to send a test mail.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SendTestMail {
    /// The address to send it to, checked as every recipient's is. The admin's own when
    /// absent; another address needs a browser session.
    #[serde(default)]
    #[schema(example = "someone@example.com")]
    pub to: Option<String>,
}

/// Where a test mail went.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TestMail {
    /// Always true in a 202: the mail is in the queue.
    pub queued: bool,
    /// The address it went to: the one asked for, or the admin's own.
    #[schema(example = "someone@example.com")]
    pub to: String,
}

#[utoipa::path(
    post,
    path = "/admin/mail/test",
    tag = "admin",
    summary = "Send a test mail",
    description = "Queues a test mail to the address in `to`, or without a body or `to` to the \
                   admin calling. The mail says which instance it is from and which admin sent \
                   it. Another address than the admin's own needs a browser session, and each \
                   admin sends 3 test mails at once, then one every 20 seconds. Whether the \
                   mail server took it shows in the mail status of `GET /admin/settings`, with \
                   what it answered when it did not, and in the recipient's inbox.",
    request_body = Option<SendTestMail>,
    responses(
        (status = ACCEPTED, description = "Queued.", body = TestMail),
        (status = BAD_REQUEST, description = "invalid_email, invalid_input or invalid_json.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, as for an API token sending to another address, or insufficient_scope.", body = ErrorBody),
        (status = CONFLICT, description = "mail_not_set_up, saying what is missing.", body = ErrorBody),
        (status = TOO_MANY_REQUESTS, description = "rate_limited, with Retry-After.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn send_test_mail(
    State(state): State<AppState>,
    Admin(admin): Admin,
    body: Option<JsonBody<SendTestMail>>,
) -> Result<(StatusCode, JsonBody<TestMail>), ApiError> {
    let asked = body.and_then(|JsonBody(body)| body.to);
    let to = state.auth.send_test_mail(&admin, asked.as_deref()).await?;
    Ok((
        StatusCode::ACCEPTED,
        JsonBody(TestMail { queued: true, to }),
    ))
}
