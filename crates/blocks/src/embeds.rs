//! Pages embedded by title alone. Obsidian embeds a note with `![[Title]]`, or
//! `![[Title|alias]]`; markdown reads such a line as a paragraph of that text, as this crate
//! cannot know which page a title names. The server can: [`embed_titles`] adds the titles
//! blocks embed so to [`Titles`], each once and at most so many, for the server to find pages
//! for, and [`resolve_embeds`] turns each such paragraph whose title names a page into an
//! embed of that page. The others stay the text they are.

use std::collections::HashSet;

use crate::model::{Block, BlockKind, EmbedProps, Inline};

/// The titles of embeds to find pages for, each once, its case aside, at most so many: what
/// one write looks up, however many paragraphs it has.
#[derive(Debug, Clone)]
pub struct Titles {
    max: usize,
    keys: HashSet<String>,
    titles: Vec<String>,
}

impl Titles {
    /// No titles yet, and room for `max`.
    pub fn new(max: usize) -> Self {
        Self {
            max,
            keys: HashSet::new(),
            titles: Vec::new(),
        }
    }

    /// Adds a title, in lower case, unless it is in already or there is no room.
    pub fn add(&mut self, title: &str) {
        if self.is_full() {
            return;
        }
        let key = key(title);
        if self.keys.insert(key.clone()) {
            self.titles.push(key);
        }
    }

    /// Whether there is room for no more.
    pub fn is_full(&self) -> bool {
        self.titles.len() >= self.max
    }

    /// Whether it holds no title.
    pub fn is_empty(&self) -> bool {
        self.titles.is_empty()
    }

    /// The titles, in lower case, in the order they were added: each the key a page found
    /// for it is under, as [`key`] gives it.
    pub fn as_slice(&self) -> &[String] {
        &self.titles
    }
}

/// A title as pages found for embeds are kept under: in lower case, as titles match their
/// case aside.
pub fn key(title: &str) -> String {
    title.to_lowercase()
}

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

/// Adds the titles `blocks` and the blocks under them embed pages by alone to `titles`, in
/// the order they come, until it holds as many as it takes.
pub fn embed_titles(blocks: &[Block], titles: &mut Titles) {
    for block in blocks {
        if titles.is_full() {
            return;
        }
        if let Some(title) = embedded_title(block) {
            titles.add(title);
        }
        embed_titles(&block.children, titles);
    }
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
        (key(title) == "roadmap").then(|| EmbedProps {
            page_id: "0193a5b2-0000-7000-8000-0000000000a1".into(),
            title: "Roadmap".into(),
        })
    }

    fn titles(markdown: &str, max: usize) -> Vec<String> {
        let document = from_markdown(markdown);
        let mut titles = Titles::new(max);
        embed_titles(&document.blocks, &mut titles);
        titles.as_slice().to_vec()
    }

    #[test]
    fn a_paragraph_that_is_an_embed_alone_names_a_title() {
        let markdown = "![[Roadmap]]\n\n![[ Plan | the plan ]]\n\n> [!note]\n>\n> ![[Nested]]\n\n\
             - ![[In a list item]]\n\n![[Roadmap]] and text\n\n\
             **![[Bold]]**\n\n![[]]\n\n![[ROADMAP]]\n\n:::toggle T\n\n![[In a toggle]]\n\n:::\n";
        assert_eq!(
            titles(markdown, 100),
            ["roadmap", "plan", "nested", "in a toggle"]
        );
        assert_eq!(titles(markdown, 2), ["roadmap", "plan"]);
    }

    #[test]
    fn many_titles_are_gathered_in_time_and_only_up_to_the_most() {
        let mut markdown = String::new();
        for n in 0..2_000 {
            markdown.push_str(&format!("![[Title {}]]\n\n", n % 500));
        }
        let document = from_markdown(&markdown);
        let mut titles = Titles::new(100);
        embed_titles(&document.blocks, &mut titles);
        assert_eq!(titles.as_slice().len(), 100);
        assert_eq!(titles.as_slice()[99], "title 99");
        // The same title, in any case, is one.
        let mut titles = Titles::new(3);
        for title in ["A", "a", "B", "b", "A", "C", "D"] {
            titles.add(title);
        }
        assert_eq!(titles.as_slice(), ["a", "b", "c"]);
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
