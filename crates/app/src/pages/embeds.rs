//! Pages embedded by title alone, `![[Title]]` as Obsidian writes it: markdown sent to the API
//! or over MCP, or imported, reads such a paragraph as its text, and the page of that title
//! becomes what it embeds, when exactly one page out of the trash the caller may see in the
//! workspace has it, its case aside. Any other stays the text it is, so a title that names no
//! page, or several, or only pages the caller may not see, tells nothing of them. One write,
//! an edit of however many parts, a new page or an import, looks up at most
//! [`MAX_EMBED_TITLES`] titles, in one query, and only for a member of the workspace.

use std::collections::HashMap;

use neon_blocks::embeds::{TitleEmbeds, Titles, key};
use neon_blocks::{Block, EmbedProps};
use neon_domain::auth::Principal;
use neon_domain::workspaces::WorkspaceRole;
use neon_store::pages as repo;
use uuid::Uuid;

use super::{Facts, PageError, PageService};
use crate::standing::Standing;

/// The most titles one write or import resolves; past them, a title stays text.
pub const MAX_EMBED_TITLES: usize = 100;

/// How many pages of a title are looked at. A title with this many the caller may see,
/// or more, names no page alone: as the rules may hide some of them, it stays text.
const CANDIDATES: i64 = 8;

/// Blocks one write holds, with the paragraphs among them that embed a page by title alone.
pub type Embedding<'a> = (&'a mut [Block], &'a TitleEmbeds);

impl PageService {
    /// Turns each paragraph `writes` name that embeds a page by title alone into an embed of
    /// the page of that title in the workspace, as the module docs say, and tells how many it
    /// turned. The titles of all of them are looked up together, the first
    /// [`MAX_EMBED_TITLES`] of them; nothing is read when there are none.
    pub async fn resolve_embeds(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        writes: &mut [Embedding<'_>],
    ) -> Result<usize, PageError> {
        let mut titles = Titles::new(MAX_EMBED_TITLES);
        for (blocks, embeds) in writes.iter() {
            embeds.add_titles(blocks, &mut titles);
        }
        if titles.is_empty() {
            return Ok(0);
        }
        let pages = self
            .embedded_pages(principal, workspace_id, titles.as_slice())
            .await?;
        if pages.is_empty() {
            return Ok(0);
        }
        Ok(writes
            .iter_mut()
            .map(|(blocks, embeds)| {
                embeds.resolve(blocks, &mut |title| pages.get(&key(title)).cloned())
            })
            .sum())
    }

    /// The page each of `titles`, the first [`MAX_EMBED_TITLES`] of them, names alone in the
    /// workspace, as the module docs say, by the title's [`key`]. Nothing for a principal who
    /// is not in the workspace, whose title is not even looked up.
    pub async fn embedded_pages(
        &self,
        principal: &Principal,
        workspace_id: Uuid,
        titles: &[String],
    ) -> Result<HashMap<String, EmbedProps>, PageError> {
        self.observe("embedded_pages", async {
            let mut found = HashMap::new();
            let mut keys = Titles::new(MAX_EMBED_TITLES);
            for title in titles {
                if keys.is_full() {
                    break;
                }
                keys.add(title);
            }
            if keys.is_empty() || !principal.reaches(workspace_id) {
                return Ok(found);
            }
            let mut conn = self.pool().acquire().await?;
            let standing = Standing::read(&mut conn, principal, workspace_id).await?;
            let Some(role) = standing.role() else {
                return Ok(found);
            };
            let rows = repo::titled_any_of_for(
                &mut *conn,
                workspace_id,
                principal.user.id,
                role == WorkspaceRole::Guest,
                keys.as_slice(),
                CANDIDATES,
            )
            .await?;
            let ids: Vec<Uuid> = rows.iter().map(|(id, _)| *id).collect();
            let seen = Facts::read(&mut conn, principal, &ids)
                .await?
                .seen(principal)?;
            // For each title, how many pages have it, and those the principal sees.
            let mut by_title: HashMap<&str, (i64, Vec<EmbedProps>)> = HashMap::new();
            for (id, title) in &rows {
                let (count, pages) = by_title.entry(title.as_str()).or_default();
                *count += 1;
                if let Some(Some(view)) = seen.get(id)
                    && !view.page.is_trashed()
                {
                    pages.push(EmbedProps {
                        page_id: view.page.id.to_string(),
                        title: view.page.title.clone(),
                    });
                }
            }
            for (title, (count, mut pages)) in by_title {
                if count < CANDIDATES && pages.len() == 1 {
                    found.insert(title.to_owned(), pages.remove(0));
                }
            }
            Ok(found)
        })
        .await
    }
}
