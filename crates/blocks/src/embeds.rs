//! Pages embedded by title alone. Obsidian embeds a note with `![[Title]]`, or
//! `![[Title|alias]]`; markdown reads such a line as a paragraph of that text, as this crate
//! cannot know which page a title names. The server can: [`embed_titles`] gives the titles
//! blocks embed so, and [`resolve_embeds`] turns each such paragraph whose title names a page
//! into an embed of that page. The others stay the text they are.

use crate::model::{Block, BlockKind, EmbedProps, Inline};

/// The title a paragraph embeds a page by: its whole text is `![[Title]]` or
/// `![[Title|alias]]`, unstyled, on one line. The title is what comes before `|`, without the
/// whitespace around it, and not empty.
fn embedded_title(block: &Block) -> Option<&str> {
    let BlockKind::Paragraph { content, .. } = &block.kind else {
        return None;
    };
    let [Inline::Text(run)] = content.as_slice() else {
        return None;
    };
    if run.styles != Default::default() {
        return None;
    }
    let inside = run.text.trim().strip_prefix("![[")?.strip_suffix("]]")?;
    if inside.contains(['[', ']', '\n']) {
        return None;
    }
    let title = inside.split('|').next().unwrap_or_default().trim();
    (!title.is_empty()).then_some(title)
}

/// The titles `blocks` and the blocks under them embed pages by alone, each once, in the
/// order they first come.
pub fn embed_titles(blocks: &[Block]) -> Vec<String> {
    fn walk(blocks: &[Block], titles: &mut Vec<String>) {
        for block in blocks {
            if let Some(title) = embedded_title(block)
                && !titles.iter().any(|known| known == title)
            {
                titles.push(title.to_owned());
            }
            walk(&block.children, titles);
        }
    }
    let mut titles = Vec::new();
    walk(blocks, &mut titles);
    titles
}

/// Turns each paragraph of `blocks`, and of the blocks under them, that embeds a page by
/// title alone into an embed of the page `page` gives for the title, when it gives one; the
/// paragraph's id and children stay. Says how many it turned.
pub fn resolve_embeds(
    blocks: &mut [Block],
    page: &mut dyn FnMut(&str) -> Option<EmbedProps>,
) -> usize {
    let mut turned = 0;
    for block in blocks {
        if let Some(props) = embedded_title(block).and_then(&mut *page) {
            block.kind = BlockKind::Embed { props };
            turned += 1;
        }
        turned += resolve_embeds(&mut block.children, page);
    }
    turned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::from_markdown;

    fn page(title: &str) -> Option<EmbedProps> {
        (title == "Roadmap").then(|| EmbedProps {
            page_id: "0193a5b2-0000-7000-8000-0000000000a1".into(),
            title: "Roadmap".into(),
        })
    }

    #[test]
    fn a_paragraph_that_is_an_embed_alone_names_a_title() {
        let document = from_markdown(
            "![[Roadmap]]\n\n![[ Plan | the plan ]]\n\n> [!note]\n>\n> ![[Nested]]\n\n\
             - ![[In a list item]]\n\n![[Roadmap]] and text\n\n\
             **![[Bold]]**\n\n![[]]\n\n![[Roadmap]]\n",
        );
        assert_eq!(
            embed_titles(&document.blocks),
            ["Roadmap", "Plan", "Nested"]
        );
    }

    #[test]
    fn titles_with_a_page_become_embeds_and_the_others_stay_text() {
        let mut document = from_markdown("![[Roadmap|Our roadmap]]\n\n![[Unknown]]\n");
        document.blocks[0].id = Some("kept".into());
        let turned = resolve_embeds(&mut document.blocks, &mut page);
        assert_eq!(turned, 1);
        assert_eq!(
            document.blocks,
            [
                Block::new(BlockKind::Embed {
                    props: page("Roadmap").expect("a page"),
                })
                .with_id("kept"),
                Block::paragraph("![[Unknown]]"),
            ]
        );
    }
}
