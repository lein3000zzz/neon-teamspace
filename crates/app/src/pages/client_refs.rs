//! Requests that make or change pages, which a client may name with a key of its own, a
//! `client_ref`: making a page or a row, uploading a file to a page, and editing a page's
//! content. Sent again by the same caller within [`CLIENT_REF_KEPT`], as after an answer lost
//! on the way, such a request does nothing again and answers as the first did; with the same
//! key but something else asked, it is refused with `client_ref_reused`; while the first
//! still runs, with `client_ref_in_progress`.
//!
//! The caller takes the key before the request runs, then keeps the answer with it, or gives
//! it up when the request failed, so the next try runs afresh. A request that never comes to
//! either, as when the server stops under it, holds its key only for the time it was given
//! to run. Expired keys go with the hourly cleanup.
//!
//! An answer is given again only to a caller who could still send the request: one who is
//! still in its workspace, or still edits its page, through the credential they send it
//! with now. Someone whose access went since, or a token bound to another workspace, is
//! refused as the request itself would refuse them, and learns nothing of the first answer.

use std::time::Duration;

use neon_domain::auth::Principal;
use neon_domain::pages::PageAccess;
use neon_domain::workspaces::Action;
use neon_store::client_refs::{self as repo, Claim, Taken};
use serde_json::Value as Json;
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use tracing::{info, warn};
use uuid::Uuid;

use super::{PageError, PageService, in_workspace};

/// The longest key, in characters.
pub const MAX_CLIENT_REF: usize = 64;

/// How long a key is kept from its first request.
pub const CLIENT_REF_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// A key, if it is one: 1 to [`MAX_CLIENT_REF`] printable ASCII characters.
pub fn check_client_ref(client_ref: &str) -> Result<(), PageError> {
    let printable = client_ref.bytes().all(|byte| (b' '..=b'~').contains(&byte));
    if client_ref.is_empty() || client_ref.len() > MAX_CLIENT_REF || !printable {
        return Err(PageError::InvalidInput(format!(
            "a client_ref is 1 to {MAX_CLIENT_REF} printable ASCII characters"
        )));
    }
    Ok(())
}

/// The SHA-256 of a request as a key names it: the operation, the ids it acts on, and its
/// JSON body with each object's fields in order of their names and no spaces, so neither
/// counts. A body that is not JSON counts as its bytes.
pub fn client_ref_request(operation: &str, ids: &[Uuid], body: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(operation.as_bytes());
    for id in ids {
        hash.update(b"\0");
        hash.update(id.as_bytes());
    }
    hash.update(b"\0");
    match serde_json::from_slice::<Json>(body) {
        Ok(value) => {
            let mut text = String::new();
            canonical(&value, &mut text);
            hash.update(text.as_bytes());
        }
        Err(_) => hash.update(body),
    }
    hash.finalize().into()
}

/// `value` as JSON with each object's fields in order of their names and no spaces.
fn canonical(value: &Json, out: &mut String) {
    match value {
        Json::Object(fields) => {
            let mut sorted: Vec<(&String, &Json)> = fields.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (name, field)) in sorted.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Json::String(name.clone()).to_string());
                out.push(':');
                canonical(field, out);
            }
            out.push('}');
        }
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// What a request a key names acts on, which a caller sending it again must still reach
/// for its first answer to be given again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientRefTarget {
    /// A workspace the caller is in, as making a page there asks.
    Workspace(Uuid),
    /// A page the caller edits, in the trash or not, as adding a row to a database,
    /// uploading a file to a page or editing its content asks.
    Page(Uuid),
}

/// What a key says of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientRefClaim {
    /// The request is to run, holding the key: then [`PageService::answer_client_ref`] or
    /// [`PageService::release_client_ref`].
    Run(ClientRefTicket),
    /// It ran already, and answered this, its status and JSON body.
    Answered { status: u16, body: Vec<u8> },
}

/// A key taken for a request that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientRefTicket {
    user_id: Uuid,
    client_ref: String,
    request: [u8; 32],
    running_for: Duration,
    /// When this claim of the key lapses: what tells it from a later claim of the same key.
    running_until: OffsetDateTime,
}

impl ClientRefTicket {
    /// How long the request was given to run: past it, the key may be taken again, and the
    /// request may no longer answer with it.
    pub fn running_for(&self) -> Duration {
        self.running_for
    }

    fn taken(&self) -> Taken<'_> {
        Taken {
            user_id: self.user_id,
            client_ref: &self.client_ref,
            request: &self.request,
            running_until: self.running_until,
        }
    }
}

impl PageService {
    /// Takes `client_ref` for the principal's request whose SHA-256 is `request`, acting on
    /// `target`, to run for at most `running_for`; or what it answered, when it ran already
    /// and the principal still reaches `target`. Refused when the key names another request,
    /// or one still running, and as the request would be when the principal no longer
    /// reaches its target.
    pub async fn claim_client_ref(
        &self,
        principal: &Principal,
        client_ref: &str,
        request: [u8; 32],
        target: ClientRefTarget,
        running_for: Duration,
    ) -> Result<ClientRefClaim, PageError> {
        self.observe("claim_client_ref", async {
            check_client_ref(client_ref)?;
            let user_id = principal.user.id;
            // A key that expires between taking and reading it is taken on the next round.
            for _ in 0..2 {
                let at = self.now();
                let running_until = at + running_for;
                let taken = repo::claim(
                    self.pool(),
                    Claim {
                        user_id,
                        client_ref,
                        request: &request,
                        at,
                        expires_at: at + CLIENT_REF_KEPT,
                        running_until,
                    },
                )
                .await?;
                if taken {
                    return Ok(ClientRefClaim::Run(ClientRefTicket {
                        user_id,
                        client_ref: client_ref.to_owned(),
                        request,
                        running_for,
                        running_until,
                    }));
                }
                let Some(kept) = repo::find(self.pool(), user_id, client_ref, at).await? else {
                    continue;
                };
                if kept.request != request {
                    return Err(PageError::ClientRefReused);
                }
                let Some((status, body)) = kept.answer else {
                    return Err(PageError::ClientRefInProgress);
                };
                self.still_reaches(principal, target).await?;
                return Ok(ClientRefClaim::Answered {
                    status: u16::try_from(status).map_err(|_| {
                        PageError::Internal(format!("a kept answer's status {status}"))
                    })?,
                    body,
                });
            }
            Err(PageError::ClientRefInProgress)
        })
        .await
    }

    /// Whether the principal still reaches what a request acts on, as the request itself
    /// asks; refused as it would refuse them otherwise.
    async fn still_reaches(
        &self,
        principal: &Principal,
        target: ClientRefTarget,
    ) -> Result<(), PageError> {
        let mut conn = self.pool().acquire().await?;
        match target {
            ClientRefTarget::Workspace(workspace_id) => {
                in_workspace(&mut conn, principal, workspace_id).await?;
            }
            ClientRefTarget::Page(page_id) => {
                let context = self.context(&mut conn, principal, page_id).await?;
                context.check(Action::ViewPage)?;
                if context.access() != Some(PageAccess::Edit) {
                    return Err(PageError::Forbidden(
                        "you view this page and do not edit it",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Keeps the answer of the request `ticket` was taken for, a status and a JSON body, for
    /// the requests sent again to answer with. Whether the key was still the ticket's: once
    /// the request ran past its time and the key was taken again, it keeps nothing.
    pub async fn answer_client_ref(
        &self,
        ticket: &ClientRefTicket,
        status: u16,
        body: &[u8],
    ) -> Result<bool, PageError> {
        self.observe("answer_client_ref", async {
            let status = i16::try_from(status)
                .map_err(|_| PageError::Internal(format!("an answer's status {status}")))?;
            let kept = repo::answer(self.pool(), ticket.taken(), status, body).await?;
            if !kept {
                warn!(
                    user_id = %ticket.user_id,
                    "a client_ref's request ran longer than its key held; its answer is not kept"
                );
            }
            Ok(kept)
        })
        .await
    }

    /// Gives up the key `ticket` was taken for, as its request failed: the next may run.
    /// Whether the key was still the ticket's: once the request ran past its time and the key
    /// was taken again, it gives up nothing.
    pub async fn release_client_ref(&self, ticket: &ClientRefTicket) -> Result<bool, PageError> {
        self.observe("release_client_ref", async {
            Ok(repo::release(self.pool(), ticket.taken()).await?)
        })
        .await
    }

    /// Deletes the keys past [`CLIENT_REF_KEPT`], and says how many. The hourly cleanup runs
    /// it.
    pub async fn forget_client_refs(&self) -> Result<u64, PageError> {
        self.observe("forget_client_refs", async {
            let forgotten = repo::delete_expired(self.pool(), self.now()).await?;
            if forgotten > 0 {
                info!(keys = forgotten, "expired client_refs deleted");
            }
            Ok(forgotten)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_request_is_its_operation_ids_and_body_whatever_its_order_and_spaces() {
        let id = Uuid::from_u128(1);
        let body = r#"{"title": "Plan", "style": {"font": "serif", "full_width": true}}"#;
        let first = client_ref_request("create_page", &[id], body.as_bytes());
        assert_eq!(
            first,
            client_ref_request(
                "create_page",
                &[id],
                br#"{"style":{"full_width":true,"font":"serif"},"title":"Plan"}"#
            )
        );
        for other in [
            client_ref_request("create_page", &[id], br#"{"title": "Plan B"}"#),
            client_ref_request("create_row", &[id], body.as_bytes()),
            client_ref_request("create_page", &[Uuid::from_u128(2)], body.as_bytes()),
            client_ref_request("create_page", &[], body.as_bytes()),
        ] {
            assert_ne!(first, other);
        }
        let mut text = String::new();
        canonical(
            &json!({"b": [1, {"d": "x\"y", "c": null}], "a": 1.5}),
            &mut text,
        );
        assert_eq!(text, r#"{"a":1.5,"b":[1,{"c":null,"d":"x\"y"}]}"#);
    }

    #[test]
    fn keys_are_short_printable_ascii() {
        for good in [
            "a",
            "0193a5b2-0000-7000-8000-0000000000a1",
            "push #12: notes/a b.md",
            "~",
        ] {
            assert!(check_client_ref(good).is_ok(), "{good:?}");
        }
        assert!(check_client_ref(&"k".repeat(MAX_CLIENT_REF)).is_ok());
        for bad in [
            String::new(),
            "k".repeat(MAX_CLIENT_REF + 1),
            "tab\there".to_owned(),
            "line\nbreak".to_owned(),
            "café".to_owned(),
            "\u{7f}".to_owned(),
        ] {
            assert!(check_client_ref(&bad).is_err(), "{bad:?}");
        }
    }
}
