//! Pages embedded by title alone, `![[Title]]` as Obsidian writes it: markdown sent to the API
//! or over MCP, or imported, reads such a line as a paragraph of its text, and the page of that
//! title becomes what it embeds, when exactly one page out of the trash the caller may see in
//! the workspace has it, its case aside. Any other stays the text it is, so a title that names
//! no page, or several, or only pages the caller may not see, tells nothing of them.

use std::collections::HashMap;

use neon_blocks::embeds::{embed_titles, resolve_embeds};
use neon_blocks::{Block, EmbedProps};
use neon_domain::auth::Principal;
use neon_domain::workspaces::WorkspaceRole;
use neon_store::pages as repo;
use uuid::Uuid;

use super::{Facts, PageError, PageService};
use crate::standing::Standing;

/// The most titles one write or import resolves; past them, a title stays text.
pub const MAX_EMBED_TITLES: usize = 100;

/// How many pages of a title are looked at: two tell that it is not one alone.
const CANDIDATES: i64 = 8;

impl PageService {
    /// Turns each paragraph of `blocks` that embeds a page by title alone into an embed of
    /// the page of that title in the workspace, as the module docs say, and tells how many it
    /// turned. Nothing is read when no block embeds a page so.
    pub async fn resolve_embeds(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        blocks: &mut [Block],
    ) -> Result<usize, PageError> {
        let titles = embed_titles(blocks);
        if titles.is_empty() {
            return Ok(0);
        }
        let pages = self
            .embedded_pages(principal, workspace_id, &titles)
            .await?;
        Ok(resolve_embeds(blocks, &mut |title| {
            pages.get(&title.to_lowercase()).cloned()
        }))
    }

    /// The page each of `titles`, the first [`MAX_EMBED_TITLES`] of them, names alone in the
    /// workspace, as the module docs say, by the title in lower case.
    pub async fn embedded_pages(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        titles: &[String],
    ) -> Result<HashMap<String, EmbedProps>, PageError> {
        self.observe("embedded_pages", async {
            let mut found = HashMap::new();
            if !principal.reaches(workspace_id) {
                return Ok(found);
            }
            let mut conn = self.pool().acquire().await?;
            let standing = Standing::read(&mut conn, principal, workspace_id).await?;
            let guest = standing.role() == Some(WorkspaceRole::Guest);
            for title in titles.iter().take(MAX_EMBED_TITLES) {
                let key = title.to_lowercase();
                if found.contains_key(&key) {
                    continue;
                }
                let ids = repo::titled_exactly_for(
                    &mut *conn,
                    workspace_id,
                    principal.user.id,
                    guest,
                    title,
                    CANDIDATES,
                )
                .await?;
                let seen = Facts::read(&mut conn, principal, &ids)
                    .await?
                    .seen(principal)?;
                let mut pages = ids
                    .iter()
                    .filter_map(|id| seen.get(id).cloned().flatten())
                    .filter(|view| !view.page.is_trashed());
                if let (Some(view), None) = (pages.next(), pages.next()) {
                    found.insert(
                        key,
                        EmbedProps {
                            page_id: view.page.id.to_string(),
                            title: view.page.title,
                        },
                    );
                }
            }
            Ok(found)
        })
        .await
    }
}
