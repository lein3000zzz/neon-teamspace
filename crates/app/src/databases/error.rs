use neon_domain::databases::filter::InvalidFilter;
use neon_domain::databases::{InvalidUniqueId, InvalidValue, InvalidView, SchemaError};

use super::{Conflict, Holder};
use crate::pages::PageError;

/// Who holds a row, as a claim refused tells it: names, else ids.
fn holders(holders: &[Holder]) -> String {
    holders
        .iter()
        .map(|holder| {
            if holder.name.is_empty() {
                holder.id.to_string()
            } else {
                format!("{} ({})", holder.name, holder.id)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The properties a change found changed, by name, without their values.
fn changed(conflicts: &[Conflict]) -> String {
    let names: Vec<String> = conflicts
        .iter()
        .map(|conflict| format!("{:?}", conflict.property.name))
        .collect();
    match names.as_slice() {
        [one] => format!("{one} changed"),
        [rest @ .., last] => format!("{} and {last} changed", rest.join(", ")),
        [] => "nothing changed".to_owned(),
    }
}

/// Why a database use case refused, or failed.
///
/// Every variant but [`Database`](Self::Database), [`Internal`](Self::Internal) and the
/// failures of [`Page`](Self::Page) is expected: it is the caller's to fix, and its message
/// is safe to show them. No message holds a property's value.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("{0}")]
    InvalidInput(String),
    /// Something that does not exist, or that the caller may not know of.
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Forbidden(&'static str),
    /// A list of tasks across more workspaces than [`MAX_SPAN`](crate::workspaces::MAX_SPAN).
    #[error(
        "a list of tasks across workspaces covers at most {} of them: name one with \
         workspace_id",
        crate::workspaces::MAX_SPAN
    )]
    WorkspaceRequired,
    /// Another property, or option, has the name.
    #[error("{0}")]
    NameTaken(String),
    /// A change of a property's type that loses values, asked without confirming it.
    #[error(
        "{lost} rows would lose their value of this property: send confirm: true to change it \
         anyway"
    )]
    LossyChange { lost: usize },
    /// Past one of the bounds of a database: its rows, properties or views.
    #[error("{0}")]
    TooMany(String),
    /// A row someone claimed already: whom its person property names.
    #[error("already claimed by {}: a claim takes a row nobody holds", holders(.0))]
    AlreadyClaimed(Vec<Holder>),
    /// A change to a row's values that found properties at other values than it expected,
    /// and changed nothing: those properties, with their values now.
    #[error(
        "{} since it was read, and nothing was changed: read the row again, or send \
         partial: true to change the other properties",
        changed(.0)
    )]
    PropertyConflict(Vec<Conflict>),
    /// A refusal or failure of the pages the database and its rows are.
    #[error(transparent)]
    Page(#[from] PageError),
    #[error("database: {0}")]
    Database(sqlx::Error),
    #[error("{0}")]
    Internal(String),
}

from_cause!(DatabaseError { Database(sqlx::Error) });

impl DatabaseError {
    /// A stable code for programs, as the API's error shape carries it.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "invalid_input",
            Self::NotFound(_) => "not_found",
            Self::Forbidden(_) => "forbidden",
            Self::WorkspaceRequired => "workspace_required",
            Self::NameTaken(_) => "name_taken",
            Self::LossyChange { .. } => "lossy_change",
            Self::TooMany(_) => "limit_reached",
            Self::AlreadyClaimed(_) => "already_claimed",
            Self::PropertyConflict(_) => "property_conflict",
            Self::Page(error) => error.code(),
            Self::Database(_) | Self::Internal(_) => "internal",
        }
    }

    /// Part of normal operation: the caller's to fix, not the server's.
    pub fn is_expected(&self) -> bool {
        match self {
            Self::Page(error) => error.is_expected(),
            Self::Database(_) | Self::Internal(_) => false,
            _ => true,
        }
    }
}

impl From<SchemaError> for DatabaseError {
    fn from(error: SchemaError) -> Self {
        match error {
            SchemaError::Invalid(message) => Self::InvalidInput(message),
            SchemaError::NameTaken(message) => Self::NameTaken(message),
            SchemaError::TooMany(message) => Self::TooMany(message),
            SchemaError::NoProperty => Self::NotFound(super::NO_PROPERTY),
        }
    }
}

impl From<InvalidValue> for DatabaseError {
    fn from(error: InvalidValue) -> Self {
        Self::InvalidInput(error.0)
    }
}

impl From<InvalidView> for DatabaseError {
    fn from(error: InvalidView) -> Self {
        Self::InvalidInput(error.0)
    }
}

impl From<InvalidFilter> for DatabaseError {
    fn from(error: InvalidFilter) -> Self {
        Self::InvalidInput(error.0)
    }
}

impl From<InvalidUniqueId> for DatabaseError {
    fn from(error: InvalidUniqueId) -> Self {
        Self::InvalidInput(error.0)
    }
}

impl From<neon_domain::pages::InvalidPosition> for DatabaseError {
    /// Positions come from keys the database holds, so one that cannot be ordered is the
    /// server's problem.
    fn from(error: neon_domain::pages::InvalidPosition) -> Self {
        Self::Internal(format!("positions: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_failures_of_the_server_are_unexpected() {
        assert!(DatabaseError::LossyChange { lost: 3 }.is_expected());
        assert!(DatabaseError::Page(PageError::TooManyRows).is_expected());
        assert!(!DatabaseError::Page(PageError::Internal("broken".into())).is_expected());
        assert!(!DatabaseError::Internal("broken".into()).is_expected());
        assert!(!DatabaseError::Database(sqlx::Error::PoolTimedOut).is_expected());
    }

    #[test]
    fn codes_are_stable() {
        assert_eq!(
            DatabaseError::LossyChange { lost: 3 }.code(),
            "lossy_change"
        );
        assert_eq!(
            DatabaseError::LossyChange { lost: 3 }.to_string(),
            "3 rows would lose their value of this property: send confirm: true to change it \
             anyway"
        );
        assert_eq!(
            DatabaseError::Page(PageError::TooManyRows).code(),
            "too_many_rows"
        );
        assert_eq!(
            DatabaseError::from(SchemaError::NameTaken("taken".into())).code(),
            "name_taken"
        );
        assert_eq!(
            DatabaseError::from(SchemaError::NoProperty).code(),
            "not_found"
        );
        assert_eq!(
            DatabaseError::TooMany("views".into()).code(),
            "limit_reached"
        );
    }

    #[test]
    fn a_conflict_names_the_properties_and_never_their_values() {
        let conflict = |name: &str, value: &str| Conflict {
            property: neon_domain::databases::Property {
                id: uuid::Uuid::now_v7(),
                name: name.to_owned(),
                ty: neon_domain::databases::PropertyType::Text,
            },
            value: Some(serde_json::json!(value)),
            etag: "etag".to_owned(),
        };
        let one = DatabaseError::PropertyConflict(vec![conflict("Notes", "secret plan")]);
        assert_eq!(one.code(), "property_conflict");
        assert!(one.is_expected());
        assert_eq!(
            one.to_string(),
            "\"Notes\" changed since it was read, and nothing was changed: read the row again, \
             or send partial: true to change the other properties"
        );
        let three = DatabaseError::PropertyConflict(vec![
            conflict("Notes", "secret plan"),
            conflict("Due", "secret day"),
            conflict("Link", "secret link"),
        ]);
        let message = three.to_string();
        assert!(
            message.starts_with("\"Notes\", \"Due\" and \"Link\" changed since"),
            "{message}"
        );
        assert!(!message.contains("secret"), "{message}");
    }
}
