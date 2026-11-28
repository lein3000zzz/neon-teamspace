//! Runtime settings: the server's definitions, and the service that resolves them, saves
//! changes from the admin page and lists those changes.

mod definitions;
mod service;

pub use definitions::{
    INSTANCE_NAME, attachments, auth, history, mail, mail_set_up, mcp, notifications, oauth, pages,
    registry, updates, webhooks, workspaces,
};
pub use service::{
    Change, ChangedBy, Entry, HistoryPage, LoadError, RecordedChange, SettingsService, UpdateError,
};
