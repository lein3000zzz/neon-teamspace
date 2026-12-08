//! A database's rows: querying them, adding them, reading and changing their values,
//! moving them, and finding one by its unique id. A row is a page too: its title, icon,
//! body, sharing and trash are the pages' routes'.
//!
//! Every route needs a browser session or an API token: `read` for `GET` and for the query,
//! a `POST` only because its filter is too large for a query string, and `write` for the
//! rest.

use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use neon_app::databases::{
    Conflict, Expected, GroupMove, NewRow, QueryInput, QueryResult, RowMove, RowView,
    Task as AppTask, UpdatedRow,
};
use neon_app::pages::{ClientRefTarget, client_ref_request};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::client_refs::{RUNNING_FOR, once};
use super::databases::{Filter, PropertyKind, Sort, StatusGroup};
use super::error::{ApiError, ErrorBody};
use super::extract::{Json as Body, JsonBytes, Path, Query};
use super::pages::{PageAccess, Placement};
use super::principal::{Authenticated, Reader};

/// A row of a database, with its values.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Row {
    /// Its page's id.
    pub id: Uuid,
    /// Its database; null for someone who sees the row only through its own share and not
    /// its database, as its page then leaves out the page above it.
    pub database_id: Option<Uuid>,
    /// Its number in the database, which no other row of it has had or will have.
    pub number: i64,
    /// Its number after the unique id property's prefix, `NW-42`, or alone without one.
    #[schema(example = "NW-42")]
    pub unique_id: String,
    pub title: String,
    pub icon: Option<String>,
    /// Its key among the rows: their manual order.
    #[schema(example = "a0")]
    pub position: String,
    /// Each property's value, by property id, for those it has one of. A title, text or
    /// URL is a string; a number a number; a select or status an option's id; a
    /// multi-select a list of option ids; a date `{"start": ..., "end": ...}`, each a day
    /// `2026-11-22` or an RFC 3339 moment, the end optional; a person a list of members'
    /// ids; a checkbox `true`; a unique id its text, `NW-42`; a created or last edited time
    /// an RFC 3339 moment; created or last edited by a member's id. Guests, who know no
    /// other member, get no person values, nor who made or changed a row.
    #[schema(value_type = Object)]
    pub values: Map<String, Json>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Absent for guests, as is `last_edited_by`.
    pub created_by: Option<Uuid>,
    /// When its title, values, icon, place, cover, font, width or body last changed: the
    /// later of `updated_at` and `content_updated_at`. Like `updated_at`, it does not move
    /// with a new unique id prefix.
    #[serde(with = "time::serde::rfc3339")]
    pub last_edited_at: OffsetDateTime,
    pub last_edited_by: Option<Uuid>,
    /// When the row last changed through itself or its page: its title, values, icon,
    /// place, cover, font or width, and its values rewritten by a change to the database's
    /// properties, as a new type, deleted options or a deleted property rewrite them. A new
    /// unique id prefix, which changes every row's unique id, does not move it: read the
    /// rows again when the database's `updated_at` moves, and compare `etags` to find which
    /// values changed. A body edit moves `content_updated_at` instead, and with it a last
    /// edited time property's value.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// When its body last changed.
    #[serde(with = "time::serde::rfc3339")]
    pub content_updated_at: OffsetDateTime,
    /// The number of its body's latest change, as page trees and the workspace's page
    /// listing give it: it grows whenever the body changes, and only then, so a client that
    /// kept the number it read knows whether to read the body again. A row whose body never
    /// changed since it was made has 0.
    #[schema(example = 4182)]
    pub content_seq: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub trashed_at: Option<OffsetDateTime>,
    pub access: PageAccess,
    /// In a grouped query, the group it is listed in: an option's id, a person's id, or
    /// null for the rows without a value. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Uuid>)]
    pub group: Option<Option<Uuid>>,
    /// Each property's etag, by property id, those without a value included: a short hash
    /// of the value as `values` gives it, the same as long as the value is, which a change
    /// names in `expect` to change only what is still as it was read. Answers about one row
    /// carry them, and a query's rows when it asks with `etags`; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = json!({"0193a5b2-0000-7000-8000-0000000000c1": "kq3Hn0Wv1bQyXl2s"}))]
    pub etags: Option<BTreeMap<String, String>>,
}

impl From<RowView> for Row {
    fn from(row: RowView) -> Self {
        Self {
            id: row.id,
            database_id: row.database_id,
            number: row.number,
            unique_id: row.unique_id,
            title: row.title,
            icon: row.icon,
            position: row.position,
            values: row.values,
            created_at: row.created_at,
            created_by: row.created_by,
            last_edited_at: row.last_edited_at,
            last_edited_by: row.last_edited_by,
            updated_at: row.updated_at,
            content_updated_at: row.content_updated_at,
            content_seq: row.content_seq,
            trashed_at: row.trashed_at,
            access: row.access.into(),
            group: row.group,
            etags: row.etags,
        }
    }
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct QueryRows {
    /// The view whose filter, sorts and grouping to use; every row, in manual order, when
    /// absent.
    #[serde(default)]
    pub view_id: Option<Uuid>,
    /// In place of the view's filter.
    #[serde(default)]
    pub filter: Option<Filter>,
    /// In place of the view's sorts.
    #[serde(default)]
    pub sorts: Option<Vec<Sort>>,
    /// Rows in the part, 1 to 1000; 100 when absent.
    #[serde(default)]
    pub limit: Option<usize>,
    /// The `next` of the part before.
    #[serde(default)]
    pub after: Option<String>,
    /// The caller's UTC offset in minutes, -840 to 840, which days are told at: `today`,
    /// and the day a moment falls on. 0 when absent.
    #[serde(default)]
    pub utc_offset_minutes: Option<i16>,
    /// True to have each row with its `etags`, as a client that keeps the rows and changes
    /// them later wants; false when absent.
    #[serde(default)]
    pub etags: bool,
}

/// A group of a grouped query.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueryGroup {
    /// An option's id, a person's id, or null for the rows without a value.
    pub key: Option<Uuid>,
    /// How many rows that passed the filter it holds.
    pub count: usize,
    /// The view hides its rows, which the answer leaves out.
    pub hidden: bool,
}

/// A part of a query's answer.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueryAnswer {
    /// In order; grouped, in the order of the groups, a row once in each group it is in.
    pub rows: Vec<Row>,
    /// For a view that groups: every group, in its order, hidden ones too.
    pub groups: Option<Vec<QueryGroup>>,
    /// How many entries the whole answer holds.
    pub total: usize,
    /// Pass it as `after` for the next part; absent on the last one.
    pub next: Option<String>,
}

impl From<QueryResult> for QueryAnswer {
    fn from(result: QueryResult) -> Self {
        Self {
            rows: result.rows.into_iter().map(Row::from).collect(),
            groups: result.groups.map(|groups| {
                groups
                    .into_iter()
                    .map(|group| QueryGroup {
                        key: group.key,
                        count: group.count,
                        hidden: group.hidden,
                    })
                    .collect()
            }),
            total: result.total,
            next: result.next,
        }
    }
}

#[utoipa::path(
    post,
    path = "/databases/{id}/query",
    tag = "databases",
    summary = "Query rows",
    description = "The rows of a database the caller sees, out of the trash, as a view has them \
                   or with a filter and sorts of the caller's, a part at a time. Grouped by its \
                   view, they come group by group, a row naming two people once in each \
                   person's group, with the groups and their counts. With `etags`, each row has \
                   its properties' etags, which a change names in `expect`. The databases \
                   reference lists the operators each type takes. Needs only the `read` scope.",
    params(("id" = Uuid, Path, description = "The database's id.")),
    request_body = QueryRows,
    responses(
        (status = OK, description = "The rows, or a part of them.", body = QueryAnswer),
        (status = BAD_REQUEST, description = "invalid_input: a filter or sort naming what the database lacks or a type does not take, past its bounds, or a limit, cursor or offset out of bounds.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the database or the view.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn query_rows(
    State(state): State<AppState>,
    Reader(principal): Reader,
    Path(id): Path<Uuid>,
    Body(body): Body<QueryRows>,
) -> Result<Body<QueryAnswer>, ApiError> {
    let input = QueryInput {
        view_id: body.view_id,
        filter: body.filter.map(Into::into),
        sorts: body
            .sorts
            .map(|sorts| sorts.into_iter().map(Into::into).collect()),
        limit: body.limit,
        after: body.after,
        utc_offset_minutes: body.utc_offset_minutes,
        etags: body.etags,
    };
    Ok(Body(
        state.databases.query(&principal, id, input).await?.into(),
    ))
}

/// A group of a view.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InGroup {
    pub view_id: Uuid,
    /// An option's id, a person's id, or null for the group of rows without a value.
    #[serde(default)]
    pub key: Option<Uuid>,
}

#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CreateRow {
    /// Values by property id or name, as rows give them; the title property's is the
    /// row's title. Options may be named by name too.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub values: Map<String, Json>,
    /// Among the rows; `"last"` when absent.
    #[serde(default)]
    pub placement: Option<Placement>,
    /// The group of a view the row goes in, as a card added to a board's column.
    #[serde(default)]
    pub group: Option<InGroup>,
    /// A key of the client's own for this request, 1 to 64 printable ASCII characters such
    /// as a UUID: sent again by the same caller within a day, the request does nothing
    /// again and answers as the first did; with another request, it is refused with
    /// `client_ref_reused`.
    #[serde(default)]
    #[schema(example = "0193a5b2-0000-7000-8000-00000000c0de")]
    pub client_ref: Option<String>,
}

#[utoipa::path(
    post,
    path = "/databases/{id}/rows",
    tag = "databases",
    summary = "Add a row",
    description = "A page of kind `row` under the database, for those who edit it, with its \
                   values, the database's next number, and an empty body. A database holds at \
                   most 10,000 rows out of the trash. With `client_ref`, a request sent again \
                   adds no second row: it answers as the first did, with \
                   `Idempotent-Replayed: true`.",
    params(("id" = Uuid, Path, description = "The database's id.")),
    request_body = CreateRow,
    responses(
        (status = CREATED, description = "The row.", body = Row),
        (status = BAD_REQUEST, description = "invalid_input: a value its property does not take, a property the database lacks or computes, a person who is not a member, a view that does not group, a placement beside a page that is not a row of it, or a client_ref that is not 1 to 64 printable ASCII characters.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden: the caller views the database and does not edit it, it is in the trash, or a guest names people; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the database or the view.", body = ErrorBody),
        (status = CONFLICT, description = "too_many_rows; limit_reached: the row's values would take more than 64 KiB; client_ref_reused: the client_ref was sent with another request; or client_ref_in_progress, with Retry-After: the request first sent with it still runs.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn create_row(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
    JsonBytes(body, bytes): JsonBytes<CreateRow>,
) -> Result<Response, ApiError> {
    let request = client_ref_request("create_row", &[id], &bytes);
    let client_ref = body.client_ref.clone();
    let work = {
        let state = state.clone();
        let principal = principal.clone();
        async move {
            let new = NewRow {
                values: body.values,
                placement: body.placement.map(Into::into).unwrap_or_default(),
                group: body.group.map(|group| (group.view_id, group.key)),
            };
            let row = state.databases.create_row(&principal, id, new).await?;
            Ok((StatusCode::CREATED, Row::from(row)))
        }
    };
    once(
        &state,
        &principal,
        client_ref.as_deref(),
        request,
        ClientRefTarget::Page(id),
        RUNNING_FOR,
        work,
    )
    .await
}

#[utoipa::path(
    get,
    path = "/databases/{id}/rows/{unique_id}",
    tag = "databases",
    summary = "A row by its unique id",
    description = "The row whose unique id is `NW-42`, its prefix in any case, or `42` alone: how \
                   people and agents name a task. One in the trash shows only to those who could \
                   edit it.",
    params(
        ("id" = Uuid, Path, description = "The database's id."),
        ("unique_id" = String, Path, description = "The row's unique id, such as NW-42."),
    ),
    responses(
        (status = OK, description = "The row.", body = Row),
        (status = BAD_REQUEST, description = "invalid_input: not a unique id of this database.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the database, or no row of it has the id.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn row_by_unique_id(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path((id, unique_id)): Path<(Uuid, String)>,
) -> Result<Body<Row>, ApiError> {
    let row = state
        .databases
        .row_by_unique_id(&principal, id, &unique_id)
        .await?;
    Ok(Body(row.into()))
}

#[utoipa::path(
    get,
    path = "/rows/{id}",
    tag = "databases",
    summary = "A row",
    description = "Its values and their etags, for those who see it. One in the trash shows only \
                   to those who could edit it.",
    params(("id" = Uuid, Path, description = "The row's id: its page's.")),
    responses(
        (status = OK, description = "The row.", body = Row),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn get_row(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
) -> Result<Body<Row>, ApiError> {
    Ok(Body(state.databases.row(&principal, id).await?.into()))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeRow {
    /// The values to set, by property id or name; null clears one. The others stay.
    #[schema(value_type = Object)]
    pub values: Map<String, Json>,
    /// The etag each property is expected at, by property id or name, as the row's `etags`
    /// gave it when it was read: a property at another etag changed since, and is not
    /// changed. A property this names need not be among `values`, and one it leaves out is
    /// not checked.
    #[serde(default)]
    #[schema(example = json!({"Status": "kq3Hn0Wv1bQyXl2s"}))]
    pub expect: Option<BTreeMap<String, String>>,
    /// When a property is not at the etag `expect` names: true to change the values of the
    /// others and list those in `conflicts`; false or absent to change nothing and answer
    /// `409 property_conflict`.
    #[serde(default)]
    pub partial: bool,
}

impl ChangeRow {
    fn expected(&mut self) -> Expected {
        Expected {
            etags: self.expect.take().unwrap_or_default(),
            partial: self.partial,
        }
    }
}

/// A property a change found at another etag than it expected, and left as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PropertyConflict {
    pub id: Uuid,
    #[schema(example = "Status")]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyKind,
    /// Its value now, as rows give it; null without one.
    pub value: Option<Json>,
    /// Its etag now, which `expect` names to change it from this value.
    #[schema(example = "kq3Hn0Wv1bQyXl2s")]
    pub etag: String,
}

impl From<Conflict> for PropertyConflict {
    fn from(conflict: Conflict) -> Self {
        Self {
            id: conflict.property.id,
            kind: conflict.property.kind().into(),
            name: conflict.property.name,
            value: conflict.value,
            etag: conflict.etag,
        }
    }
}

/// A row after a change to its values, with its etags.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChangedRow {
    #[serde(flatten)]
    pub row: Row,
    /// With `partial`, the properties found at other etags than `expect` named, which kept
    /// their values, in the database's order; empty otherwise.
    pub conflicts: Vec<PropertyConflict>,
}

impl From<UpdatedRow> for ChangedRow {
    fn from(updated: UpdatedRow) -> Self {
        Self {
            row: updated.row.into(),
            conflicts: updated.conflicts.into_iter().map(Into::into).collect(),
        }
    }
}

#[utoipa::path(
    patch,
    path = "/rows/{id}",
    tag = "databases",
    summary = "Change a row's values",
    description = "Sets the values the body names and leaves the others, for those who edit the \
                   row: of two changes to one property, the last wins, and changes to different \
                   properties both hold. With `expect`, each property it names must be at the \
                   etag it names, as the caller sees the row: else nothing changes and the \
                   answer is `409 property_conflict`, listing each such property with its value \
                   and etag now in the error's `conflicts`; with `partial`, the other values \
                   change and the answer lists those properties in `conflicts`. The title \
                   property's value is the row's title. People a person value adds must be \
                   members; those it named already stay. Guests neither set nor clear people.",
    params(("id" = Uuid, Path, description = "The row's id.")),
    request_body = ChangeRow,
    responses(
        (status = OK, description = "The row, with its etags, and the properties left as they were.", body = ChangedRow),
        (status = BAD_REQUEST, description = "invalid_input: no values, a value its property does not take, a property the database lacks or computes, `expect` naming a property the database lacks or one twice, or a person added who is not a member.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden: the caller views it and does not edit it, it is in the trash, or a guest sets or clears people; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "property_conflict: a property `expect` names is at another etag, and without `partial` nothing changed; the error's conflicts list each with its value and etag now. limit_reached: the row's values would take more than 64 KiB.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn change_row(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
    Body(mut body): Body<ChangeRow>,
) -> Result<Body<ChangedRow>, ApiError> {
    let expected = body.expected();
    let updated = state
        .databases
        .update_row_expecting(&principal, id, body.values, expected)
        .await?;
    Ok(Body(updated.into()))
}

/// A row moving between groups of a view.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ToGroup {
    pub view_id: Uuid,
    /// The group it leaves: for a person property, whose person makes room for the one of
    /// `to`, the others staying. Null or absent for the group without a value.
    #[serde(default)]
    pub from: Option<Uuid>,
    /// The group it goes to: an option's id, a person's id, or null for no value.
    #[serde(default)]
    pub to: Option<Uuid>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveRow {
    /// Among the rows, beside another row: their manual order, which views without sorts
    /// keep.
    #[serde(default)]
    pub placement: Option<Placement>,
    /// Into another group of a view, which sets the row's value of the view's grouping
    /// property.
    #[serde(default)]
    pub group: Option<ToGroup>,
}

#[utoipa::path(
    post,
    path = "/rows/{id}/move",
    tag = "databases",
    summary = "Move a row",
    description = "Elsewhere among the database's rows, into another group of a view, or both at \
                   once, as a card dragged across a board. A group needs edit access to the row; \
                   a placement, to the database too.",
    params(("id" = Uuid, Path, description = "The row's id.")),
    request_body = MoveRow,
    responses(
        (status = OK, description = "The row.", body = Row),
        (status = BAD_REQUEST, description = "invalid_input: neither a placement nor a group, a view that does not group, a group that is no option or member, or a placement beside a page that is not a row of the database.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden: as for changing its values, a guest moving it between people's groups included; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the row, its database or the view.", body = ErrorBody),
        (status = CONFLICT, description = "limit_reached: the row's values would take more than 64 KiB.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn move_row(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
    Body(body): Body<MoveRow>,
) -> Result<Body<Row>, ApiError> {
    let to = RowMove {
        placement: body.placement.map(Into::into),
        group: body.group.map(|group| GroupMove {
            view_id: group.view_id,
            from: group.from,
            to: group.to,
        }),
    };
    Ok(Body(
        state.databases.move_row(&principal, id, to).await?.into(),
    ))
}

#[utoipa::path(
    patch,
    path = "/databases/{id}/rows/{unique_id}",
    tag = "databases",
    summary = "Change a row's values by its unique id",
    description = "As `PATCH /rows/{id}`, for the row whose unique id is `NW-42`, its prefix in \
                   any case, or `42` alone.",
    params(
        ("id" = Uuid, Path, description = "The database's id."),
        ("unique_id" = String, Path, description = "The row's unique id, such as NW-42."),
    ),
    request_body = ChangeRow,
    responses(
        (status = OK, description = "The row, with its etags, and the properties left as they were.", body = ChangedRow),
        (status = BAD_REQUEST, description = "invalid_input: not a unique id of this database, or the values or `expect` as for `PATCH /rows/{id}`.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, as for `PATCH /rows/{id}`; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the database, or no row of it has the id.", body = ErrorBody),
        (status = CONFLICT, description = "property_conflict, with the error's conflicts, or limit_reached, as for `PATCH /rows/{id}`.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn change_row_by_unique_id(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path((id, unique_id)): Path<(Uuid, String)>,
    Body(mut body): Body<ChangeRow>,
) -> Result<Body<ChangedRow>, ApiError> {
    let row = state
        .databases
        .row_by_unique_id(&principal, id, &unique_id)
        .await?;
    let expected = body.expected();
    let updated = state
        .databases
        .update_row_expecting(&principal, row.id, body.values, expected)
        .await?;
    Ok(Body(updated.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The person property to name the caller in, by id or name; the database's first
    /// person property when absent.
    #[serde(default)]
    pub person_property: Option<String>,
}

#[utoipa::path(
    post,
    path = "/rows/{id}/claim",
    tag = "databases",
    summary = "Claim a row",
    description = "Names the caller in the person property, the database's first unless one is \
                   named, and moves the row to the first option in progress of its status \
                   property, the database's first: in one transaction, and only while that \
                   person property names nobody. Of claims of one row at once, exactly one wins; \
                   the others answer `already_claimed`, naming who holds it. Needs edit access \
                   to the row.",
    params(("id" = Uuid, Path, description = "The row's id."), Claim),
    responses(
        (status = OK, description = "The row, claimed.", body = Row),
        (status = BAD_REQUEST, description = "invalid_input: the database has no person property, or none of that name, or no status property with an option in progress.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden: the caller views the row and does not edit it, it is in the trash, or the caller is a guest; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found.", body = ErrorBody),
        (status = CONFLICT, description = "already_claimed: the person property names someone already, whom the message names with their ids and the error's holders list.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn claim_row(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
    Query(claim): Query<Claim>,
) -> Result<Body<Row>, ApiError> {
    let row = state
        .databases
        .claim_row(&principal, id, claim.person_property.as_deref())
        .await?;
    Ok(Body(row.into()))
}

#[utoipa::path(
    post,
    path = "/databases/{id}/rows/{unique_id}/claim",
    tag = "databases",
    summary = "Claim a row by its unique id",
    description = "As `POST /rows/{id}/claim`, for the row whose unique id is `NW-42`, its \
                   prefix in any case, or `42` alone.",
    params(
        ("id" = Uuid, Path, description = "The database's id."),
        ("unique_id" = String, Path, description = "The row's unique id, such as NW-42."),
        Claim,
    ),
    responses(
        (status = OK, description = "The row, claimed.", body = Row),
        (status = BAD_REQUEST, description = "invalid_input: not a unique id of this database, or as for `POST /rows/{id}/claim`.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "forbidden, as for `POST /rows/{id}/claim`; or insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: the database, or no row of it has the id.", body = ErrorBody),
        (status = CONFLICT, description = "already_claimed, naming who holds it in its message and holders.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn claim_row_by_unique_id(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path((id, unique_id)): Path<(Uuid, String)>,
    Query(claim): Query<Claim>,
) -> Result<Body<Row>, ApiError> {
    let row = state
        .databases
        .row_by_unique_id(&principal, id, &unique_id)
        .await?;
    let row = state
        .databases
        .claim_row(&principal, row.id, claim.person_property.as_deref())
        .await?;
    Ok(Body(row.into()))
}

/// A row assigned to the caller.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Task {
    /// The workspace it is in.
    pub workspace_id: Uuid,
    pub row: Row,
    /// Its database's title, absent when the caller sees the row alone.
    pub database_title: Option<String>,
    /// Its value of its database's status property.
    pub status: Option<TaskStatus>,
}

/// A status option, as a task holds it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TaskStatus {
    pub id: Uuid,
    #[schema(example = "In progress")]
    pub name: String,
    pub group: Option<StatusGroup>,
}

impl From<AppTask> for Task {
    fn from(task: AppTask) -> Self {
        Self {
            workspace_id: task.workspace_id,
            row: task.row.into(),
            database_title: task.database_title,
            status: task.status.map(|status| TaskStatus {
                id: status.id,
                name: status.name,
                group: status.group.map(Into::into),
            }),
        }
    }
}

/// The rows assigned to the caller.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TaskList {
    /// The most recently changed first, at most 100.
    pub tasks: Vec<Task>,
}

#[utoipa::path(
    get,
    path = "/workspaces/{id}/tasks",
    tag = "databases",
    summary = "The rows assigned to the caller",
    description = "The rows of the workspace's databases that a person property names the caller \
                   in, out of the trash, that the caller sees: the most recently changed first, \
                   at most 100, each with its status.",
    params(("id" = Uuid, Path, description = "The workspace's id.")),
    responses(
        (status = OK, description = "The tasks.", body = TaskList),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: no such workspace, or one the caller is not in.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_tasks(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Path(id): Path<Uuid>,
) -> Result<Body<TaskList>, ApiError> {
    let tasks = state.databases.tasks(&principal, id).await?;
    Ok(Body(TaskList {
        tasks: tasks.into_iter().map(Into::into).collect(),
    }))
}

/// Which of the caller's workspaces to read across.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct AcrossParams {
    /// Only this workspace's; every workspace the caller reaches when absent.
    #[serde(default)]
    pub workspace_id: Option<Uuid>,
}

#[utoipa::path(
    get,
    path = "/tasks",
    tag = "databases",
    summary = "The rows assigned to the caller, in every workspace",
    description = "The rows of the databases of every workspace the caller is in and the \
                   request reaches, or of the one `workspace_id` names, that a person property \
                   names the caller in, out of the trash, that the caller sees: the most \
                   recently changed first, at most 100, each with its workspace and status. A \
                   token inside some workspaces reads those alone. Across more than 100 \
                   workspaces, the request names one.",
    params(AcrossParams),
    responses(
        (status = OK, description = "The tasks.", body = TaskList),
        (status = BAD_REQUEST, description = "workspace_required: the caller reaches more than 100 workspaces and names none, and the error's workspaces name up to 20 of them; invalid_query: a parameter that does not read.", body = ErrorBody),
        (status = UNAUTHORIZED, description = "unauthenticated.", body = ErrorBody),
        (status = FORBIDDEN, description = "insufficient_scope.", body = ErrorBody),
        (status = NOT_FOUND, description = "not_found: no such workspace, or one the caller is not in or the token does not reach.", body = ErrorBody),
        (status = "default", description = "An error.", body = ErrorBody),
    ),
    security(("session_cookie" = []), ("api_token" = []))
)]
pub(super) async fn list_all_tasks(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Query(params): Query<AcrossParams>,
) -> Result<Body<TaskList>, ApiError> {
    let tasks = match params.workspace_id {
        Some(id) => state.databases.tasks(&principal, id).await?,
        None => {
            let reached = super::workspaces::Reached::read(&state, &principal).await?;
            state
                .databases
                .tasks_across(&principal, &reached.ids())
                .await
                .map_err(|error| reached.refused(error))?
        }
    };
    Ok(Body(TaskList {
        tasks: tasks.into_iter().map(Into::into).collect(),
    }))
}
