//! Pages embedded by title alone. Obsidian embeds a note with `![[Title]]`, or
//! `![[Title|alias]]`; markdown reads such a line as a paragraph of that text, as this crate
//! cannot know which page a title names. The server can. Reading markdown with
//! [`from_markdown_with_embeds`](crate::markdown::from_markdown_with_embeds) gives, beside
//! the blocks, the [`TitleEmbeds`]: where the paragraphs are that embed a page so. Their
//! titles go into [`Titles`], each once and at most so many, for the server to find pages
//! for, and [`TitleEmbeds::resolve`] turns each paragraph whose title names a page into an
//! embed of that page. The others stay the text they are.

use std::collections::HashSet;

use crate::model::{Block, BlockKind, EmbedProps, Inline};

/// Where, among blocks read from markdown, the paragraphs are that embed a page by title
/// alone: each is `![[Title]]` or `![[Title|alias]]`, written as Obsidian writes it, alone in
/// its paragraph and unstyled. Escaped, as `!\[\[Title\]\]`, or with anything else in its
/// paragraph, even a character reference, the same text embeds nothing, so a writer can keep
/// a paragraph of that text as text. Each is named by its path: its index among the blocks at
/// the top, then among the children of each block it is under.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleEmbeds {
    paths: Vec<Vec<usize>>,
}

impl TitleEmbeds {
    pub(crate) fn new(paths: Vec<Vec<usize>>) -> Self {
        Self { paths }
    }

    /// Whether no paragraph embeds a page by title alone.
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// How many paragraphs embed a page by title alone.
    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// Follows the blocks the top-level block at `index` was taken out of: a paragraph in it
    /// or under it embeds nothing now, and those after it are one place earlier.
    pub fn remove_top(&mut self, index: usize) {
        self.paths.retain(|path| path.first() != Some(&index));
        for path in &mut self.paths {
            if let Some(first) = path.first_mut()
                && *first > index
            {
                *first -= 1;
            }
        }
    }

    /// The paragraphs of `blocks` that embed a page by title alone, in the order they come.
    pub fn paragraphs<'a>(&'a self, blocks: &'a [Block]) -> impl Iterator<Item = &'a Block> + 'a {
        self.paths.iter().filter_map(|path| block_at(blocks, path))
    }

    /// Keeps only the paragraphs of `blocks` that `keep` holds for: the others stay the text
    /// they are, whatever page their title names.
    pub fn retain(&mut self, blocks: &[Block], mut keep: impl FnMut(&Block) -> bool) {
        self.paths
            .retain(|path| block_at(blocks, path).is_some_and(&mut keep));
    }

    /// The titles the paragraphs of `blocks` embed pages by, in the order they come.
    fn titles<'a>(&'a self, blocks: &'a [Block]) -> impl Iterator<Item = &'a str> + 'a {
        self.paths
            .iter()
            .filter_map(|path| block_at(blocks, path).and_then(embedded_title))
    }

    /// Adds the titles the paragraphs of `blocks` embed pages by to `titles`, until it holds
    /// as many as it takes.
    pub fn add_titles(&self, blocks: &[Block], titles: &mut Titles) {
        for title in self.titles(blocks) {
            if titles.is_full() {
                return;
            }
            titles.add(title);
        }
    }

    /// Turns each paragraph of `blocks` that embeds a page by title alone into an embed of
    /// the page `page` gives for the title, when it gives one; the paragraph's id and
    /// children stay. Says how many it turned.
    pub fn resolve(
        &self,
        blocks: &mut [Block],
        page: &mut dyn FnMut(&str) -> Option<EmbedProps>,
    ) -> usize {
        let mut turned = 0;
        for path in &self.paths {
            let Some(block) = block_at_mut(blocks, path) else {
                continue;
            };
            if let Some(props) = embedded_title(block).and_then(&mut *page) {
                block.kind = BlockKind::Embed { props };
                turned += 1;
            }
        }
        turned
    }
}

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

fn block_at<'a>(blocks: &'a [Block], path: &[usize]) -> Option<&'a Block> {
    let (first, rest) = path.split_first()?;
    let block = blocks.get(*first)?;
    if rest.is_empty() {
        Some(block)
    } else {
        block_at(&block.children, rest)
    }
}

fn block_at_mut<'a>(blocks: &'a mut [Block], path: &[usize]) -> Option<&'a mut Block> {
    let (first, rest) = path.split_first()?;
    let block = blocks.get_mut(*first)?;
    if rest.is_empty() {
        Some(block)
    } else {
        block_at_mut(&mut block.children, rest)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::from_markdown_with_embeds;

    fn page(title: &str) -> Option<EmbedProps> {
        (key(title) == "roadmap").then(|| EmbedProps {
            page_id: "0193a5b2-0000-7000-8000-0000000000a1".into(),
            title: "Roadmap".into(),
        })
    }

    fn titles(markdown: &str, max: usize) -> Vec<String> {
        let (document, embeds) = from_markdown_with_embeds(markdown);
        let mut titles = Titles::new(max);
        embeds.add_titles(&document.blocks, &mut titles);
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
        let markdown: String = (0..2_000)
            .map(|n| format!("![[Title {}]]\n\n", n % 500))
            .collect();
        let titles = titles(&markdown, 100);
        assert_eq!(titles.len(), 100);
        assert_eq!(titles[99], "title 99");
        // The same title, in any case, is one.
        let mut titles = Titles::new(3);
        for title in ["A", "a", "B", "b", "A", "C", "D"] {
            titles.add(title);
        }
        assert_eq!(titles.as_slice(), ["a", "b", "c"]);
    }

    #[test]
    fn an_escaped_embed_or_one_with_more_in_its_paragraph_names_none() {
        for markdown in [
            "!\\[\\[Roadmap\\]\\]",
            "\\![[Roadmap]]",
            "![[Roadmap]]&#32;",
            "&#33;[[Roadmap]]",
            "<!-- block a -->\n!\\[\\[Roadmap\\]\\]",
        ] {
            let (document, embeds) = from_markdown_with_embeds(markdown);
            assert!(embeds.is_empty(), "{markdown}");
            let text = match document.blocks.as_slice() {
                [block] => block.kind.inline_content().map(crate::inline::plain_text),
                _ => None,
            };
            assert_eq!(text.as_deref().map(str::trim), Some("![[Roadmap]]"));
        }
        assert_eq!(titles("<!-- block a -->\n![[Roadmap]]", 100), ["roadmap"]);
    }

    #[test]
    fn titles_with_a_page_become_embeds_and_the_others_stay_text() {
        let (mut document, embeds) = from_markdown_with_embeds(
            "![[Roadmap|Our roadmap]]\n\n![[Unknown]]\n\n!\\[\\[Roadmap\\]\\]\n",
        );
        document.blocks[0].id = Some("kept".into());
        let turned = embeds.resolve(&mut document.blocks, &mut page);
        assert_eq!(turned, 1);
        assert_eq!(
            document.blocks,
            [
                Block::new(BlockKind::Embed {
                    props: page("Roadmap").expect("a page"),
                })
                .with_id("kept"),
                Block::paragraph("![[Unknown]]"),
                Block::paragraph("![[Roadmap]]"),
            ]
        );
    }

    #[test]
    fn a_paragraph_left_out_stays_text() {
        let (mut document, mut embeds) =
            from_markdown_with_embeds("![[Roadmap]]\n\n- a\n\n  ![[Roadmap|the plan]]\n");
        let found: Vec<_> = embeds.paragraphs(&document.blocks).cloned().collect();
        assert_eq!(
            found,
            [
                Block::paragraph("![[Roadmap]]"),
                Block::paragraph("![[Roadmap|the plan]]"),
            ]
        );
        embeds.retain(&document.blocks, |block| {
            block.kind.inline_content().map(crate::inline::plain_text)
                != Some("![[Roadmap]]".into())
        });
        assert_eq!(embeds.len(), 1);
        assert_eq!(embeds.resolve(&mut document.blocks, &mut page), 1);
        assert_eq!(document.blocks[0], Block::paragraph("![[Roadmap]]"));
        assert!(matches!(
            document.blocks[1].children[0].kind,
            BlockKind::Embed { .. }
        ));
    }

    #[test]
    fn taking_a_block_out_moves_the_paths_after_it() {
        let (mut document, mut embeds) =
            from_markdown_with_embeds("# Title\n\n![[Roadmap]]\n\n- a\n\n  ![[Roadmap]]\n");
        document.blocks.remove(0);
        embeds.remove_top(0);
        assert_eq!(embeds.resolve(&mut document.blocks, &mut page), 2);
        let (_, mut gone) = from_markdown_with_embeds("![[Roadmap]]\n\nText\n");
        gone.remove_top(0);
        assert!(gone.is_empty());
    }
}
