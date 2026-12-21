//! Markdown to document. pulldown-cmark parses the markdown into events, which become a tree
//! of markdown's own blocks first; the extension's lines are then found among the
//! paragraphs, and the tree becomes the document's blocks.

use std::borrow::Cow;
use std::collections::HashSet;
use std::iter::Peekable;
use std::ops::Range;

use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, LinkType, OffsetIter, Options, Parser, Tag, TagEnd,
};

use super::write::{ID_CLOSE, ID_OPEN};
use crate::embeds::TitleEmbeds;
use crate::inline::{Marks, Piece, plain_text, to_inline, to_pieces};
use crate::model::{
    AudioProps, Block, BlockKind, CalloutFold, CalloutKind, CalloutProps, CheckListItemProps,
    CodeBlockProps, DEFAULT_LANGUAGE, DatabaseProps, Document, EmbedProps, FileProps,
    HIGHLIGHT_COLOR, HeadingProps, ImageProps, Inline, Mention, MentionKind, NoProps,
    NumberedListItemProps, QuoteProps, TableCell, TableCellProps, TableContent, TableProps,
    TableRow, TextAlignment, TextProps,
};

/// The most levels blocks nest in a document read from markdown: a top-level block is at
/// the first. What markdown nests deeper is read at the last level instead, as the module
/// docs say, so no markdown makes a document whose depth would exhaust the stack of the code
/// that walks it.
pub const MAX_DEPTH: usize = 32;

/// Markdown whose blocks nest deeper than [`MAX_DEPTH`] levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("blocks nest at most {MAX_DEPTH} levels deep")]
pub struct TooDeep;

/// The blocks of a markdown text. Any text is markdown, so this cannot fail; the blocks have
/// no ids, and nest at most [`MAX_DEPTH`] levels deep. The lines naming blocks that
/// [`to_markdown_with_ids`](super::to_markdown_with_ids) writes are left out, so its markdown
/// reads as [`to_markdown`](super::to_markdown)'s does, but for a line naming a block that
/// has no lines of its own: an empty paragraph, which it stays.
pub fn from_markdown(markdown: &str) -> Document {
    read(markdown).document
}

/// As [`from_markdown`], refusing markdown whose blocks nest deeper than [`MAX_DEPTH`]
/// levels rather than reading them at the last.
pub fn try_from_markdown(markdown: &str) -> Result<Document, TooDeep> {
    try_from_markdown_with_embeds(markdown).map(|(document, _)| document)
}

/// As [`from_markdown`], with the paragraphs among the blocks that embed a page by title
/// alone, as [`TitleEmbeds`] says, for a reader that knows the pages to find.
pub fn from_markdown_with_embeds(markdown: &str) -> (Document, TitleEmbeds) {
    let read = read(markdown);
    (read.document, read.embeds)
}

/// As [`try_from_markdown`], with the paragraphs among the blocks that embed a page by title
/// alone, as [`TitleEmbeds`] says.
pub fn try_from_markdown_with_embeds(markdown: &str) -> Result<(Document, TitleEmbeds), TooDeep> {
    match read(markdown) {
        Read {
            document,
            nesting: Nesting { lifted: false },
            embeds,
            ..
        } => Ok((document, embeds)),
        _ => Err(TooDeep),
    }
}

/// Markdown read as inline content alone, as a comment holds it: each line's text with its
/// styles, links and mentions, the lines joined by line breaks. Nothing starts a block: a
/// line that would start one, such as `# x`, `- x`, `> x`, `1. x`, a fence or a thematic
/// break, is that text, and an image is its `!` before a link to its file.
pub fn inline_from_markdown(markdown: &str) -> Vec<Inline> {
    let mut pieces = Vec::new();
    for (index, line) in markdown.split('\n').enumerate() {
        if index > 0 {
            pieces.push(Piece::Break);
        }
        let line = line.trim_end_matches('\r').trim_start();
        if line.is_empty() {
            continue;
        }
        let document = read(&inline_line(line)).document;
        for (at, content) in document
            .walk()
            .filter_map(|block| block.kind.inline_content())
            .enumerate()
        {
            if at > 0 {
                pieces.push(Piece::Break);
            }
            pieces.extend(to_pieces(content));
        }
    }
    to_inline(pieces)
}

/// One line of a comment, escaped where markdown would read it as the start of a block,
/// and with each image's `!` escaped, so it reads as a paragraph of its text.
fn inline_line(line: &str) -> String {
    let mut escaped = String::with_capacity(line.len() + 1);
    let mut backslashes = 0;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '!' && backslashes % 2 == 0 && chars.peek() == Some(&'[') {
            escaped.push('\\');
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        escaped.push(c);
    }
    paragraph_line(escaped)
}

/// The inline content one line of markdown reads as when it is a paragraph of its own, or,
/// unless `starts_block`, when nothing it starts with would start a block, as in a heading or
/// a table cell; `None` when it reads as anything else.
pub(super) fn read_line(line: &str, starts_block: bool) -> Option<Vec<Inline>> {
    let line = if starts_block {
        line.to_owned()
    } else {
        paragraph_line(line.to_owned())
    };
    let document = read(&line).document;
    match document.blocks.as_slice() {
        [] => Some(Vec::new()),
        [
            Block {
                kind: BlockKind::Paragraph { content, .. },
                children,
                ..
            },
        ] if children.is_empty() => Some(content.clone()),
        _ => None,
    }
}

/// A line escaped where markdown would read it as the start of a block, so it reads as a
/// paragraph.
fn paragraph_line(line: String) -> String {
    let second = line.chars().nth(1);
    let thematic = |marker: char| {
        line.chars().filter(|c| *c == marker).count() >= 3
            && line.chars().all(|c| c == marker || c == ' ' || c == '\t')
    };
    let escape = match line.chars().next() {
        Some('#' | '>' | '-' | '+' | '=') => true,
        Some(':') => line.starts_with(":::"),
        Some('`') => line.starts_with("```"),
        Some('~') => line.starts_with("~~~"),
        Some('<') => line.starts_with("<!--"),
        Some(marker @ ('*' | '_')) => second.is_none_or(char::is_whitespace) || thematic(marker),
        Some('[') => line
            .find("]:")
            .is_some_and(|close| !line[1..close].contains(['[', ']'])),
        _ => false,
    };
    if escape {
        return format!("\\{line}");
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(punctuation @ ('.' | ')')) = line[digits..].chars().next()
    {
        return format!("{}\\{punctuation}{}", &line[..digits], &line[digits + 1..]);
    }
    line
}

/// As [`try_from_markdown`], each block named by the line before it that
/// [`to_markdown_with_ids`](super::to_markdown_with_ids) writes keeping the id it names.
///
/// Every block of such markdown has its line, so the lines name the blocks in document order,
/// parents before their children: blocks get their ids only when the lines and the blocks
/// pair so, one line to each block, the lines naming empty paragraphs to those, and each
/// other line right before the first line of its block, as markdown writes it but for
/// indentation, quote and list markers. None does otherwise, as when lines were added, left
/// out or moved, or the markdown is written another way. An id named twice names the first of
/// its blocks.
pub fn try_from_markdown_with_ids(markdown: &str) -> Result<Document, TooDeep> {
    try_from_markdown_with_ids_and_embeds(markdown).map(|(document, _)| document)
}

/// As [`try_from_markdown_with_ids`], with the paragraphs among the blocks that embed a page
/// by title alone, as [`TitleEmbeds`] says.
pub fn try_from_markdown_with_ids_and_embeds(
    markdown: &str,
) -> Result<(Document, TitleEmbeds), TooDeep> {
    let Read {
        mut document,
        nesting,
        embeds,
        lines,
    } = read(markdown);
    if nesting.lifted {
        return Err(TooDeep);
    }
    name_blocks(&mut document, &lines);
    Ok((document, embeds))
}

/// Gives the blocks the ids of the lines naming them, when each line pairs with a block in
/// document order: see [`try_from_markdown_with_ids`].
fn name_blocks(document: &mut Document, lines: &[IdLine]) {
    fn fill(blocks: &mut [Block], ids: &mut impl Iterator<Item = Option<String>>) {
        for block in blocks {
            block.id = ids.next().flatten();
            fill(&mut block.children, ids);
        }
    }
    if document.walk().count() != lines.len() {
        return;
    }
    let paired = document.walk().zip(lines).all(|(block, line)| {
        let empty = block.children.is_empty()
            && matches!(&block.kind, BlockKind::Paragraph { content, .. } if content.is_empty());
        if empty || line.empty {
            return empty == line.empty;
        }
        let written = super::to_markdown(&Document::new(vec![Block::new(block.kind.clone())]));
        let first = written.lines().next().unwrap_or_default();
        bare_line(first) == bare_line(&line.next)
    });
    if !paired {
        return;
    }
    let mut seen = HashSet::new();
    let mut ids = lines.iter().map(|line| {
        let id = decode_id(&line.id);
        seen.insert(id.clone()).then_some(id)
    });
    fill(&mut document.blocks, &mut ids);
}

/// What markdown reads as: its blocks, whether any were lifted out of a parent nested too
/// deep, the paragraphs among them that embed a page by title alone, and the lines in it that
/// name blocks.
struct Read {
    document: Document,
    nesting: Nesting,
    embeds: TitleEmbeds,
    lines: Vec<IdLine>,
}

fn read(markdown: &str) -> Read {
    let (markdown, escaped) = bound_markers(markdown);
    let lines = id_lines(&markdown);
    let kept = without_ids(&markdown, &lines);
    let mut nesting = Nesting { lifted: escaped };
    let blocks = parse(&kept, &mut nesting);
    let mut blocks = convert(blocks, 1, &mut nesting);
    let mut paths = Vec::new();
    take_embed_marks(&mut blocks, &mut Vec::new(), &mut paths);
    Read {
        document: Document::new(blocks),
        nesting,
        embeds: TitleEmbeds::new(paths),
        lines,
    }
}

/// What a paragraph that embeds a page by title alone is marked with while the blocks are
/// read: an id no block read from markdown otherwise has, as none has an id.
const EMBED_MARK: &str = "\0embed";

/// Takes the marks [`EMBED_MARK`] off the blocks and those under them, adding where each was,
/// by its index at each level from the top, to `paths`; `at` is where `blocks` are.
fn take_embed_marks(blocks: &mut [Block], at: &mut Vec<usize>, paths: &mut Vec<Vec<usize>>) {
    for (index, block) in blocks.iter_mut().enumerate() {
        at.push(index);
        if block.id.as_deref() == Some(EMBED_MARK) {
            block.id = None;
            paths.push(at.clone());
        }
        take_embed_marks(&mut block.children, at, paths);
        at.pop();
    }
}

/// Whether a read lifted blocks out of a parent nested too deep to hold them.
#[derive(Debug, Default)]
struct Nesting {
    lifted: bool,
}

/// The most quote and list markers the start of a line is read as: one more than blocks
/// nest, so that a line nesting deeper is still found too deep.
const MAX_MARKERS: usize = MAX_DEPTH + 1;

/// The markdown with the first quote or list marker past [`MAX_MARKERS`] at the start of
/// each line escaped, so the rest of the line is text, and whether any was. Only a line's
/// markers open containers, and pulldown-cmark takes time in proportion to those open on
/// each line it reads: bounding them bounds it, where a line of thousands of `>` followed
/// by thousands of lines that continue it would take seconds.
pub(super) fn bound_markers(markdown: &str) -> (Cow<'_, str>, bool) {
    let mut escaped: Option<String> = None;
    let mut copied = 0;
    let mut start = 0;
    for line in markdown.split_inclusive('\n') {
        if let Some(at) = excess_marker(line) {
            let out = escaped.get_or_insert_with(|| String::with_capacity(markdown.len() + 1));
            out.push_str(&markdown[copied..start + at]);
            out.push('\\');
            copied = start + at;
        }
        start += line.len();
    }
    match escaped {
        Some(mut out) => {
            out.push_str(&markdown[copied..]);
            (Cow::Owned(out), true)
        }
        None => (Cow::Borrowed(markdown), false),
    }
}

/// Where a backslash goes in a line that starts with more than [`MAX_MARKERS`] quote or list
/// markers: before the first marker past them. A thematic break of many `- ` is left alone.
fn excess_marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let spaced = |at: usize| bytes.get(at).is_none_or(u8::is_ascii_whitespace);
    let mut at = 0;
    let mut markers = 0;
    loop {
        while matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        let (marker, next) = match bytes.get(at)? {
            b'>' => (at, at + 1),
            b'-' | b'+' | b'*' if spaced(at + 1) => (at, at + 1),
            b'0'..=b'9' => {
                let digits = bytes[at..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let end = at + digits;
                if digits > 9 || !matches!(bytes.get(end), Some(b'.' | b')')) || !spaced(end + 1) {
                    return None;
                }
                (end, end + 1)
            }
            _ => return None,
        };
        markers += 1;
        if markers > MAX_MARKERS {
            return (!is_rule(&line[at..])).then_some(marker);
        }
        at = next;
    }
}

/// Whether text is a thematic break: three or more of one of `-`, `*` and `_`, and
/// whitespace.
fn is_rule(text: &str) -> bool {
    let mut marks = text.chars().filter(|c| !c.is_whitespace());
    let Some(first) = marks.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && marks.clone().all(|c| c == first) && marks.count() >= 2
}

/// A line naming a block: where it is, the id as written, whether the block it names is an
/// empty paragraph, which has no other line, and the line after it.
#[derive(Debug)]
struct IdLine {
    /// The whole line, its line break included.
    range: Range<usize>,
    id: String,
    empty: bool,
    next: String,
}

/// A line without its indentation, its quote markers, a list marker after them and the
/// whitespace at its end: what of a block's first line stays wherever it is written.
fn bare_line(line: &str) -> &str {
    let line = line.trim_start_matches(['>', ' ', '\t']).trim_end();
    let marker = match line.as_bytes() {
        [b'-' | b'*' | b'+', b' ', ..] => Some(2),
        bytes => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            match bytes.get(digits..digits + 2) {
                Some([b'.' | b')', b' ']) if (1..=9).contains(&digits) => Some(digits + 2),
                _ => None,
            }
        }
    };
    marker.map_or(line, |at| line[at..].trim_start())
}

/// The lines that name a block, in order: each an HTML block of its own, so none in code is
/// taken.
fn id_lines(markdown: &str) -> Vec<IdLine> {
    if !markdown.contains(ID_OPEN) {
        return Vec::new();
    }
    let events: Vec<(Event<'_>, Range<usize>)> = Parser::new_ext(markdown, options())
        .into_offset_iter()
        .collect();
    let mut lines = Vec::new();
    for (index, (event, range)) in events.iter().enumerate() {
        let Event::Html(html) = event else {
            continue;
        };
        let Some(id) = named_id(html) else {
            continue;
        };
        let start = markdown[..range.start].rfind('\n').map_or(0, |at| at + 1);
        // What comes before it on its line: indentation, or the markers of a quote.
        if !markdown[start..range.start]
            .chars()
            .all(|c| c == ' ' || c == '\t' || c == '>')
        {
            continue;
        }
        let end = if markdown[..range.end].ends_with('\n') {
            range.end
        } else {
            markdown[range.end..]
                .find('\n')
                .map_or(markdown.len(), |at| range.end + at + 1)
        };
        let next = markdown[end..].split('\n').next().unwrap_or_default();
        lines.push(IdLine {
            range: start..end,
            id: id.to_owned(),
            empty: names_empty_paragraph(markdown, end, &events[index + 1..]),
            next: next.to_owned(),
        });
    }
    lines
}

/// The markdown without the lines that name a block, `lines`: each gone with its line, so
/// blocks around it read as if it never was. One that names an empty paragraph stays, to be
/// read as one.
fn without_ids<'a>(markdown: &'a str, lines: &[IdLine]) -> Cow<'a, str> {
    let cuts: Vec<Range<usize>> = lines
        .iter()
        .filter(|line| !line.empty)
        .map(|line| line.range.clone())
        .collect();
    if cuts.is_empty() {
        return Cow::Borrowed(markdown);
    }
    let mut kept = String::with_capacity(markdown.len());
    let mut from = 0;
    for cut in cuts {
        if cut.start >= from {
            kept.push_str(&markdown[from..cut.start]);
            from = cut.end;
        }
    }
    kept.push_str(&markdown[from..]);
    Cow::Owned(kept)
}

/// Whether a line naming a block, ending at `end`, names one with no lines of its own: an
/// empty paragraph. The lines of any other block follow right after it, so it is one when
/// what follows is a blank line, another line naming a block, the end of what holds it, or
/// nothing. `after` are the events after the line's.
fn names_empty_paragraph(markdown: &str, end: usize, after: &[(Event<'_>, Range<usize>)]) -> bool {
    let mut after = after
        .iter()
        .filter(|(event, _)| !matches!(event, Event::End(TagEnd::HtmlBlock)));
    let Some((next, range)) = after.next() else {
        return true;
    };
    let blank_between = markdown[end..range.start.max(end)]
        .split_inclusive('\n')
        .any(|line| line.ends_with('\n') && line.chars().all(|c| c.is_whitespace() || c == '>'));
    match next {
        Event::End(_) => true,
        Event::Start(Tag::HtmlBlock) => {
            blank_between
                || matches!(after.next(), Some((Event::Html(html), _)) if names_block(html))
        }
        _ => blank_between,
    }
}

/// Whether an HTML block's line is one naming a block: `<!-- block <id> -->`, the id one word.
fn names_block(html: &str) -> bool {
    named_id(html).is_some()
}

/// The id an HTML block's line naming a block names, as written.
fn named_id(html: &str) -> Option<&str> {
    html.trim()
        .strip_prefix(ID_OPEN)
        .and_then(|rest| rest.strip_suffix(ID_CLOSE))
        .map(str::trim_end)
        .filter(|id| {
            !id.is_empty()
                && id.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'%')
                })
        })
}

/// The parser's options: CommonMark with GitHub's tables, strikethrough and task lists, and
/// math and Obsidian's wikilinks, which are kept as they are written.
pub(super) fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
}

fn parse<'a>(markdown: &'a str, nesting: &mut Nesting) -> Vec<Md<'a>> {
    let mut events = Parser::new_ext(markdown, options())
        .into_offset_iter()
        .peekable();
    parse_blocks(&mut events, markdown, 1, nesting)
}

type Events<'a> = Peekable<OffsetIter<'a, pulldown_cmark::DefaultBrokenLinkCallback>>;

/// A markdown block, before it becomes the document's.
#[derive(Debug)]
enum Md<'a> {
    Paragraph(Vec<Line<'a>>),
    Heading(u8, Vec<Line<'a>>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Md<'a>>>,
    },
    Quote(Vec<Md<'a>>),
    Code {
        language: String,
        code: String,
    },
    Rule,
    Table {
        alignments: Vec<Alignment>,
        rows: Vec<Vec<Vec<Line<'a>>>>,
    },
    Html(String),
}

/// One line of a paragraph: its inline content, and its source, in which the extension's
/// lines are found.
#[derive(Debug)]
struct Line<'a> {
    parts: Vec<Part>,
    source: &'a str,
    /// How it is joined to the line before it: a soft break, with the marks around it, or a
    /// hard break.
    joint: Joint,
    /// The task list marker the line starts with, in a list item's first line.
    task: Option<bool>,
}

#[derive(Debug, Clone)]
enum Joint {
    First,
    Soft(Marks),
    Hard,
}

impl Part {
    /// The piece of inline content a part other than an image is: a `==` that delimits no
    /// highlight is its text, and so is an embed of a wikilink.
    fn into_piece(self) -> Option<Piece> {
        match self {
            Part::Piece(piece) => Some(piece),
            Part::Highlight { marks, .. } => Some(Piece::Text {
                text: "==".to_owned(),
                marks,
            }),
            Part::Embed { text, marks } => Some(Piece::Text { text, marks }),
            Part::Image { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
enum Part {
    Piece(Piece),
    Image {
        url: String,
        alt: String,
        title: String,
    },
    /// `==`, which may open or close a highlight: whether it can open, before something
    /// other than whitespace, and close, after something other than whitespace, and the
    /// marks around it, which it has as text when it does neither.
    Highlight {
        opens: bool,
        closes: bool,
        marks: Marks,
    },
    /// An embed of a wikilink, `![[…]]`, as it is written, which is text; alone in its
    /// paragraph and unstyled, it may embed the page its title names.
    Embed {
        text: String,
        marks: Marks,
    },
}

/// The blocks up to the end of the block they are in, at `depth`. A quote or a list item is
/// a block at its depth, up to [`MAX_DEPTH`], its content one level deeper: one deeper
/// still is left out, its content read at its level, so reading never recurses further.
fn parse_blocks<'a>(
    events: &mut Events<'a>,
    source: &'a str,
    depth: usize,
    nesting: &mut Nesting,
) -> Vec<Md<'a>> {
    let mut blocks = Vec::new();
    // The blocks left out whose content is being read here, not ended yet.
    let mut open = 0usize;
    while let Some((event, _)) = events.peek() {
        if is_inline(event) {
            blocks.push(Md::Paragraph(parse_lines(events, source)));
            continue;
        }
        let Some((event, _)) = events.next() else {
            break;
        };
        match event {
            Event::End(_) if open > 0 => open -= 1,
            Event::End(_) => break,
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::Item) if depth > MAX_DEPTH => {
                nesting.lifted = true;
                open += 1;
            }
            Event::Start(Tag::Paragraph) => {
                let lines = parse_lines(events, source);
                events.next();
                blocks.push(Md::Paragraph(lines));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let lines = parse_lines(events, source);
                events.next();
                blocks.push(Md::Heading(level as u8, lines));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                blocks.push(Md::Quote(parse_blocks(events, source, depth + 1, nesting)))
            }
            Event::Start(Tag::List(start)) => {
                let mut items = Vec::new();
                while let Some((event, _)) = events.next() {
                    match event {
                        Event::Start(Tag::Item) => {
                            items.push(parse_blocks(events, source, depth + 1, nesting));
                        }
                        _ => break,
                    }
                }
                blocks.push(Md::List { start, items });
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or(DEFAULT_LANGUAGE)
                        .to_owned(),
                    CodeBlockKind::Indented => DEFAULT_LANGUAGE.to_owned(),
                };
                let mut code = String::new();
                for (event, _) in events.by_ref() {
                    match event {
                        Event::Text(text) => code.push_str(&text),
                        _ => break,
                    }
                }
                if code.ends_with('\n') {
                    code.pop();
                }
                blocks.push(Md::Code { language, code });
            }
            Event::Start(Tag::HtmlBlock) => {
                let mut html = String::new();
                for (event, _) in events.by_ref() {
                    match event {
                        Event::Html(text) | Event::Text(text) => html.push_str(&text),
                        _ => break,
                    }
                }
                blocks.push(Md::Html(html));
            }
            Event::Start(Tag::Table(alignments)) => {
                blocks.push(parse_table(events, source, alignments));
            }
            Event::Rule => blocks.push(Md::Rule),
            Event::Html(text) => blocks.push(Md::Html(text.to_string())),
            // A block of a kind the options leave off: its content, as blocks.
            Event::Start(_) => open += 1,
            _ => {}
        }
    }
    blocks
}

fn parse_table<'a>(events: &mut Events<'a>, source: &'a str, alignments: Vec<Alignment>) -> Md<'a> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    while let Some((event, _)) = events.next() {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => row = Vec::new(),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => rows.push(std::mem::take(&mut row)),
            Event::Start(Tag::TableCell) => {
                let lines = parse_lines(events, source);
                events.next();
                row.push(lines);
            }
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }
    Md::Table { alignments, rows }
}

/// Whether an event belongs to inline content, as in a tight list item's text.
fn is_inline(event: &Event<'_>) -> bool {
    match event {
        Event::Text(_)
        | Event::Code(_)
        | Event::InlineHtml(_)
        | Event::SoftBreak
        | Event::HardBreak
        | Event::TaskListMarker(_)
        | Event::FootnoteReference(_)
        | Event::InlineMath(_)
        | Event::DisplayMath(_) => true,
        Event::Start(tag) => matches!(
            tag,
            Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Link { .. }
                | Tag::Image { .. }
        ),
        _ => false,
    }
}

/// The marks open at a point of inline content: how many of each style's tags or delimiters
/// are open around it, and the link it is in.
#[derive(Debug, Default)]
struct Open {
    bold: u32,
    italic: u32,
    underline: u32,
    strike: u32,
    highlight: u32,
    links: Vec<String>,
}

impl Open {
    fn marks(&self) -> Marks {
        let mut marks = Marks::default();
        marks.styles.bold = self.bold > 0;
        marks.styles.italic = self.italic > 0;
        marks.styles.underline = self.underline > 0;
        marks.styles.strike = self.strike > 0;
        if self.highlight > 0 {
            marks.styles.background_color = Some(HIGHLIGHT_COLOR.to_owned());
        }
        marks.link = self.links.last().cloned();
        marks
    }

    /// Opens or closes a style for an inline HTML tag of one, and tells whether the tag was
    /// one: the writer's `<u>`, `<strong>`, `<em>`, `<del>` and `<mark>`, and their synonyms.
    fn html(&mut self, tag: &str) -> bool {
        let tag = tag.trim().to_ascii_lowercase();
        let (closing, name) = match tag.strip_prefix("</") {
            Some(rest) => (true, rest),
            None => (false, tag.strip_prefix('<').unwrap_or_default()),
        };
        let Some(name) = name.strip_suffix('>') else {
            return false;
        };
        let counter = match name.trim() {
            "strong" | "b" => &mut self.bold,
            "em" | "i" => &mut self.italic,
            "u" | "ins" => &mut self.underline,
            "del" | "s" | "strike" => &mut self.strike,
            "mark" => &mut self.highlight,
            _ => return false,
        };
        if closing {
            *counter = counter.saturating_sub(1);
        } else {
            *counter += 1;
        }
        true
    }
}

fn is_break_tag(html: &str) -> bool {
    let tag: String = html
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    matches!(tag.as_str(), "<br>" | "<br/>")
}

/// The lines of inline content, up to the end of the block it is in, which it leaves to the
/// caller.
fn parse_lines<'a>(events: &mut Events<'a>, source: &'a str) -> Vec<Line<'a>> {
    let mut lines = Vec::new();
    let mut parts = Vec::new();
    let mut span: Option<Range<usize>> = None;
    let mut joint = Joint::First;
    let mut task = None;
    let mut open = Open::default();
    let finish = |parts: &mut Vec<Part>,
                  span: &mut Option<Range<usize>>,
                  joint: Joint,
                  task: Option<bool>,
                  lines: &mut Vec<Line<'a>>| {
        let source = span.take().map_or("", |span| &source[span]);
        lines.push(Line {
            parts: std::mem::take(parts),
            source,
            joint,
            task,
        });
    };
    while let Some((event, _)) = events.peek() {
        if !is_inline(event) && !matches!(event, Event::End(tag) if is_inline_end(*tag)) {
            break;
        }
        let Some((event, range)) = events.next() else {
            break;
        };
        let marks = open.marks();
        match event {
            Event::SoftBreak | Event::HardBreak => {
                let next = if matches!(event, Event::HardBreak) {
                    Joint::Hard
                } else {
                    Joint::Soft(marks)
                };
                finish(&mut parts, &mut span, joint, task.take(), &mut lines);
                joint = next;
                continue;
            }
            Event::TaskListMarker(checked) => {
                if lines.is_empty() && parts.is_empty() {
                    task = Some(checked);
                }
                continue;
            }
            _ => {}
        }
        span = Some(match span.take() {
            Some(span) => span.start..range.end.max(span.end),
            // The text of an escaped character starts after its backslash, which belongs
            // to the line's source too: `\:::` is text, not the extension.
            None if source[..range.start].ends_with('\\') => range.start - 1..range.end,
            None => range.clone(),
        });
        match event {
            Event::Text(text) => push_text(&mut parts, &text, range, source, marks),
            Event::Code(code) => {
                let mut marks = Marks::default();
                marks.styles.code = true;
                parts.push(text_part(&code, marks));
            }
            // Math is kept as it is written, its delimiters included.
            Event::InlineMath(math) => parts.push(text_part(&format!("${math}$"), marks)),
            Event::DisplayMath(math) => parts.push(text_part(&format!("$${math}$$"), marks)),
            // So is a wikilink, `[[…]]`, or an embed, `![[…]]`.
            Event::Start(Tag::Link {
                link_type: LinkType::WikiLink { .. },
                ..
            }) => {
                skip_to_end(events);
                parts.push(text_part(&verbatim(&source[range]), marks));
            }
            Event::Start(Tag::Image {
                link_type: LinkType::WikiLink { .. },
                ..
            }) => {
                skip_to_end(events);
                parts.push(Part::Embed {
                    text: verbatim(&source[range]),
                    marks,
                });
            }
            Event::InlineHtml(html) => {
                if is_break_tag(&html) {
                    parts.push(Part::Piece(Piece::Break));
                } else if !open.html(&html) {
                    parts.push(text_part(&html, marks));
                }
            }
            Event::FootnoteReference(label) => parts.push(text_part(&format!("[^{label}]"), marks)),
            Event::Start(Tag::Strong) => open.bold += 1,
            Event::End(TagEnd::Strong) => open.bold = open.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => open.italic += 1,
            Event::End(TagEnd::Emphasis) => open.italic = open.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => open.strike += 1,
            Event::End(TagEnd::Strikethrough) => open.strike = open.strike.saturating_sub(1),
            Event::Start(Tag::Link {
                link_type: LinkType::Inline,
                dest_url,
                ..
            }) if mention_target(&dest_url).is_some()
                && at_sign_before(source, range.start)
                && take_at_sign(&mut parts) =>
            {
                let (kind, target) = mention_target(&dest_url).unwrap_or_default();
                let label = link_text(events);
                parts.push(Part::Piece(Piece::Mention(Mention::new(
                    kind, target, label,
                ))));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                let href = if link_type == LinkType::Email && !dest_url.starts_with("mailto:") {
                    format!("mailto:{dest_url}")
                } else {
                    dest_url.to_string()
                };
                open.links.push(href);
            }
            Event::End(TagEnd::Link) => {
                open.links.pop();
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let mut alt = String::new();
                let mut depth = 0;
                for (event, _) in events.by_ref() {
                    match event {
                        Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                        Event::InlineMath(math) => alt.push_str(&format!("${math}$")),
                        Event::DisplayMath(math) => alt.push_str(&format!("$${math}$$")),
                        Event::Start(_) => depth += 1,
                        Event::End(TagEnd::Image) if depth == 0 => break,
                        Event::End(_) => depth -= 1,
                        _ => {}
                    }
                }
                parts.push(Part::Image {
                    url: dest_url.to_string(),
                    alt,
                    title: title.to_string(),
                });
            }
            _ => {}
        }
    }
    if !parts.is_empty() || !lines.is_empty() || task.is_some() {
        finish(&mut parts, &mut span, joint, task, &mut lines);
    }
    lines
}

/// Markdown kept as it is written, on one line: the line breaks in it, with the whitespace
/// around them, are a space.
fn verbatim(markdown: &str) -> String {
    if !markdown.contains('\n') {
        return markdown.to_owned();
    }
    markdown
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Skips the events up to the end of the link or image just started, its own included.
fn skip_to_end(events: &mut Events<'_>) {
    let mut depth = 0;
    for (event, _) in events.by_ref() {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(TagEnd::Link | TagEnd::Image) if depth == 0 => break,
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
}

/// A text's parts: its text, and each `==` in it that could open or close a highlight. A
/// `==` counts when it is two `=` no other `=` but an escaped one is next to, unescaped; a
/// text with escapes or character references is split around them, so each is told by
/// whether its source, at `range`, is the text itself and has a backslash before it.
fn push_text(parts: &mut Vec<Part>, text: &str, range: Range<usize>, source: &str, marks: Marks) {
    if !text.contains("==") || source.get(range.clone()) != Some(text) {
        parts.push(text_part(text, marks));
        return;
    }
    let escaped_first = source[..range.start].ends_with('\\');
    let bytes = text.as_bytes();
    let mut from = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'=' {
            at += 1;
            continue;
        }
        let mut start = at;
        while at < bytes.len() && bytes[at] == b'=' {
            at += 1;
        }
        if start == 0 && escaped_first {
            start = 1;
        }
        if at - start != 2 {
            continue;
        }
        let before = source[..range.start + start].chars().next_back();
        let after = source[range.start + at..].chars().next();
        let opens = after.is_some_and(|c| !c.is_whitespace());
        let closes = before.is_some_and(|c| !c.is_whitespace());
        if !(opens || closes) {
            continue;
        }
        if start > from {
            parts.push(text_part(&text[from..start], marks.clone()));
        }
        parts.push(Part::Highlight {
            opens,
            closes,
            marks: marks.clone(),
        });
        from = at;
    }
    if from < text.len() {
        parts.push(text_part(&text[from..], marks));
    }
}

/// The parts with each `==` that closes a highlight paired with the nearest before it that
/// opens one, the parts between them highlighted, and the `==` that pair with none as text.
fn highlight(parts: Vec<Part>) -> Vec<Part> {
    if !parts
        .iter()
        .any(|part| matches!(part, Part::Highlight { .. }))
    {
        return parts;
    }
    let mut partner: Vec<Option<usize>> = vec![None; parts.len()];
    let mut openers: Vec<usize> = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let Part::Highlight { opens, closes, .. } = part else {
            continue;
        };
        if *closes && let Some(opener) = openers.pop() {
            partner[opener] = Some(index);
            partner[index] = Some(opener);
        } else if *opens {
            openers.push(index);
        }
    }
    let mut depth = 0usize;
    let mut out = Vec::with_capacity(parts.len());
    for (index, part) in parts.into_iter().enumerate() {
        match (part, partner[index]) {
            (Part::Highlight { .. }, Some(other)) if other > index => depth += 1,
            (Part::Highlight { .. }, Some(_)) => depth = depth.saturating_sub(1),
            (Part::Highlight { mut marks, .. }, None) => {
                if depth > 0 {
                    marks.styles.background_color = Some(HIGHLIGHT_COLOR.to_owned());
                }
                out.push(text_part("==", marks));
            }
            (Part::Piece(Piece::Text { text, mut marks }) | Part::Embed { text, mut marks }, _)
                if depth > 0 =>
            {
                marks.styles.background_color = Some(HIGHLIGHT_COLOR.to_owned());
                out.push(Part::Piece(Piece::Text { text, marks }));
            }
            (part, _) => out.push(part),
        }
    }
    out
}

/// What a link's target names when it is a mention's: `user:<id>` or `page:<id>`.
pub(crate) fn mention_target(href: &str) -> Option<(MentionKind, &str)> {
    let (kind, target) = href.split_once(':')?;
    let kind = MentionKind::parse(kind)?;
    (!target.is_empty() && !target.contains(char::is_whitespace)).then_some((kind, target))
}

/// Whether the markdown has an `@` right before `at`, not escaped with a backslash.
fn at_sign_before(source: &str, at: usize) -> bool {
    let Some(before) = source[..at].strip_suffix('@') else {
        return false;
    };
    let backslashes = before.chars().rev().take_while(|c| *c == '\\').count();
    backslashes % 2 == 0
}

/// Takes the `@` that ends the text read last, which a mention after it starts with.
fn take_at_sign(parts: &mut Vec<Part>) -> bool {
    let Some(Part::Piece(Piece::Text { text, .. })) = parts.last_mut() else {
        return false;
    };
    if text.pop() != Some('@') {
        return false;
    }
    if text.is_empty() {
        parts.pop();
    }
    true
}

/// The text of a link, up to its end, without its styles.
fn link_text(events: &mut Events<'_>) -> String {
    let mut text = String::new();
    let mut depth = 0;
    for (event, _) in events.by_ref() {
        match event {
            Event::Text(part) | Event::Code(part) => text.push_str(&part),
            Event::InlineMath(math) => text.push_str(&format!("${math}$")),
            Event::DisplayMath(math) => text.push_str(&format!("$${math}$$")),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            Event::Start(_) => depth += 1,
            Event::End(TagEnd::Link) if depth == 0 => break,
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    text
}

fn is_inline_end(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image
    )
}

fn text_part(text: &str, marks: Marks) -> Part {
    Part::Piece(Piece::Text {
        text: text.to_owned(),
        marks,
    })
}

// From markdown's blocks to the document's.

/// What a line of a paragraph is: text, or one of the extension's lines.
enum Segment<'a> {
    Text(Vec<Line<'a>>),
    Open(&'a str),
    Close(&'a str),
    /// A line that is a whole block: a file's or a database's.
    Block(Block),
}

/// The blocks being built at one level, with the toggles opened in it and not closed yet.
struct Builder {
    /// The level its blocks are at, outside its toggles.
    depth: usize,
    blocks: Vec<Block>,
    toggles: Vec<(Block, Vec<Block>)>,
    /// The toggles opened at the last level, not closed yet: each is a block of its own,
    /// followed by what it would hold.
    flat: usize,
    /// Whether a block was put beside a parent too deep to hold it.
    lifted: bool,
}

impl Builder {
    fn new(depth: usize) -> Self {
        Self {
            depth,
            blocks: Vec::new(),
            toggles: Vec::new(),
            flat: 0,
            lifted: false,
        }
    }

    /// The level a block pushed now is at.
    fn level(&self) -> usize {
        self.depth + self.toggles.len()
    }

    fn push(&mut self, block: Block) {
        self.lifted |= self.flat > 0;
        match self.toggles.last_mut() {
            Some((_, children)) => children.push(block),
            None => self.blocks.push(block),
        }
    }

    /// Pushes a block whose children were read a level below [`level`](Self::level), or,
    /// at the last level, read there: then they follow it instead of nesting.
    fn push_nested(&mut self, mut block: Block) {
        if self.level() < MAX_DEPTH {
            self.push(block);
            return;
        }
        let children = std::mem::take(&mut block.children);
        self.lifted |= !children.is_empty();
        self.push(block);
        for child in children {
            self.push(child);
        }
    }

    fn open(&mut self, toggle: Block) {
        if self.level() < MAX_DEPTH {
            self.toggles.push((toggle, Vec::new()));
        } else {
            self.push(toggle);
            self.flat += 1;
        }
    }

    fn close(&mut self) -> bool {
        if self.flat > 0 {
            self.flat -= 1;
            return true;
        }
        match self.toggles.pop() {
            Some((toggle, children)) => {
                self.push(toggle.with_children(children));
                true
            }
            None => false,
        }
    }

    fn finish(mut self, nesting: &mut Nesting) -> Vec<Block> {
        self.flat = 0;
        while self.close() {}
        nesting.lifted |= self.lifted;
        self.blocks
    }
}

/// The blocks of markdown's blocks at `depth`.
fn convert(blocks: Vec<Md<'_>>, depth: usize, nesting: &mut Nesting) -> Vec<Block> {
    let mut builder = Builder::new(depth);
    // Where the children of a block pushed now are read.
    let below = |builder: &Builder| (builder.level() + 1).min(MAX_DEPTH);
    for block in blocks {
        match block {
            Md::Paragraph(lines) => {
                for segment in segments(lines) {
                    match segment {
                        Segment::Text(lines) => {
                            let parts = join(lines);
                            // Written alone in its paragraph, unstyled, an embed of a wikilink
                            // may embed a page; escaped, or with more, it is text.
                            let embeds = matches!(
                                parts.as_slice(),
                                [Part::Embed { marks, .. }] if *marks == Marks::default()
                            );
                            for mut block in paragraph(parts) {
                                if embeds {
                                    block.id = Some(EMBED_MARK.to_owned());
                                }
                                builder.push(block);
                            }
                        }
                        Segment::Open(title) => builder.open(toggle(title)),
                        Segment::Close(source) => {
                            if !builder.close() {
                                builder.push(Block::paragraph(source));
                            }
                        }
                        Segment::Block(block) => builder.push(block),
                    }
                }
            }
            Md::Heading(level, lines) => {
                let (text, images) = split_images(join(lines));
                builder.push(Block::new(BlockKind::Heading {
                    props: HeadingProps {
                        level: level.clamp(1, 6),
                        ..HeadingProps::default()
                    },
                    content: to_inline(text),
                }));
                for image in images {
                    builder.push(image);
                }
            }
            Md::List { start, items } => {
                for (index, item) in items.into_iter().enumerate() {
                    let item = list_item(start, index, item, below(&builder), nesting);
                    builder.push_nested(item);
                }
            }
            Md::Quote(mut inner) => {
                let block = match callout_header(&mut inner) {
                    Some((props, has_text)) => {
                        callout(props, has_text, convert(inner, below(&builder), nesting))
                    }
                    None => quote(convert(inner, below(&builder), nesting)),
                };
                builder.push_nested(block);
            }
            Md::Code { language, code } => builder.push(Block::new(BlockKind::CodeBlock {
                props: CodeBlockProps { language },
                code,
            })),
            Md::Rule => builder.push(Block::new(BlockKind::Divider { props: NoProps {} })),
            Md::Table { alignments, rows } => builder.push(table(&alignments, rows)),
            // A line naming a block that has no other: an empty paragraph.
            Md::Html(html) if names_block(&html) => builder.push(Block::paragraph("")),
            Md::Html(html) => {
                let text = if is_break_tag(&html) {
                    "\n".to_owned()
                } else {
                    html.trim_end_matches('\n').to_owned()
                };
                builder.push(Block::paragraph(text));
            }
        }
    }
    builder.finish(nesting)
}

/// A paragraph's lines, split where the extension's lines are.
fn segments(lines: Vec<Line<'_>>) -> Vec<Segment<'_>> {
    let mut segments = Vec::new();
    let mut text: Vec<Line<'_>> = Vec::new();
    for line in lines {
        let source = line.source.trim();
        let extension =
            if !source.is_empty() && source.chars().all(|c| c == ':') && source.len() >= 3 {
                Some(Segment::Close(source))
            } else if let Some(rest) = directive(source, "toggle") {
                Some(Segment::Open(rest))
            } else {
                media(source)
                    .or_else(|| database(source))
                    .or_else(|| embed(source))
                    .map(Segment::Block)
            };
        match extension {
            Some(segment) => {
                if !text.is_empty() {
                    segments.push(Segment::Text(std::mem::take(&mut text)));
                }
                segments.push(segment);
            }
            None => {
                let mut line = line;
                if text.is_empty() {
                    line.joint = Joint::First;
                }
                text.push(line);
            }
        }
    }
    if !text.is_empty() {
        segments.push(Segment::Text(text));
    }
    segments
}

/// The rest of a line that opens the directive `name`: three or more colons, the name, and
/// either nothing or whitespace before the rest.
fn directive<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let colons = source.chars().take_while(|c| *c == ':').count();
    if colons < 3 {
        return None;
    }
    let rest = source[colons..].strip_prefix(name)?;
    if rest.is_empty() {
        Some("")
    } else if rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

/// A file block from a `:::video`, `:::audio` or `:::file` line whose rest is one link.
fn media(source: &str) -> Option<Block> {
    let (kind, rest) = ["video", "audio", "file"]
        .into_iter()
        .find_map(|kind| directive(source, kind).map(|rest| (kind, rest)))?;
    let (name, url, caption) = lone_link(rest)?;
    Some(Block::new(match kind {
        "video" => BlockKind::Video {
            props: ImageProps {
                name,
                url,
                caption,
                ..ImageProps::default()
            },
        },
        "audio" => BlockKind::Audio {
            props: AudioProps {
                name,
                url,
                caption,
                ..AudioProps::default()
            },
        },
        _ => BlockKind::File {
            props: FileProps {
                name,
                url,
                caption,
                ..FileProps::default()
            },
        },
    }))
}

/// A database block from a `:::database` line: the database's id, then `view=` and the view's
/// id, each optional, in that order. Anything else on the line makes it text.
fn database(source: &str) -> Option<Block> {
    let rest = directive(source, "database")?;
    let mut words = rest.split_whitespace().peekable();
    let database_id = words
        .next_if(|word| !word.starts_with("view="))
        .map(decode_id)
        .unwrap_or_default();
    let view_id = match words.next() {
        Some(word) => Some(decode_id(word.strip_prefix("view=")?)),
        None => None,
    };
    if words.next().is_some() {
        return None;
    }
    Some(Block::new(BlockKind::Database {
        props: DatabaseProps {
            database_id,
            view_id,
        },
    }))
}

/// An embed from a line `![[Title]]{page:<id>}`: a backslash in the title escapes the
/// character after it, and the id is encoded as a database's.
fn embed(source: &str) -> Option<Block> {
    let rest = source.strip_prefix("![[")?;
    let mut title = String::new();
    let mut chars = rest.char_indices();
    let end = loop {
        match chars.next()? {
            (_, '\\') => title.push(chars.next()?.1),
            (at, ']') if rest[at..].starts_with("]]") => break at + 2,
            (_, c) => title.push(c),
        }
    };
    let id = rest[end..].strip_prefix("{page:")?.strip_suffix('}')?;
    let encoded = id.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'%')
    });
    encoded.then(|| {
        Block::new(BlockKind::Embed {
            props: EmbedProps {
                page_id: decode_id(id),
                title,
            },
        })
    })
}

/// An id as the writer encodes it: each `%` and two hex digits stand for a byte, and anything
/// else is itself.
fn decode_id(word: &str) -> String {
    let hex = |digit: u8| {
        char::from(digit)
            .to_digit(16)
            .and_then(|value| u8::try_from(value).ok())
    };
    let bytes = word.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let escaped = match bytes.get(index..index + 3) {
            Some([b'%', high, low]) => hex(*high).zip(hex(*low)).map(|(h, l)| h << 4 | l),
            _ => None,
        };
        match escaped {
            Some(escaped) => {
                decoded.push(escaped);
                index += 3;
            }
            None => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// The text, target and title of a link that is all of `markdown`.
fn lone_link(markdown: &str) -> Option<(String, String, String)> {
    let mut events = Parser::new_ext(markdown, options());
    if !matches!(events.next(), Some(Event::Start(Tag::Paragraph))) {
        return None;
    }
    let Some(Event::Start(Tag::Link {
        dest_url, title, ..
    })) = events.next()
    else {
        return None;
    };
    let mut text = String::new();
    for event in events.by_ref() {
        match event {
            Event::Text(t) | Event::Code(t) => text.push_str(&t),
            Event::End(TagEnd::Link) => break,
            Event::Start(_) | Event::End(_) => {}
            _ => return None,
        }
    }
    match (events.next(), events.next()) {
        (Some(Event::End(TagEnd::Paragraph)), None) => {
            Some((text, dest_url.to_string(), title.to_string()))
        }
        _ => None,
    }
}

/// The block a `:::toggle` line opens: a toggleable heading when its title is a heading, else
/// a toggle list item. A title that is another kind of block is taken as plain text.
fn toggle(title: &str) -> Block {
    // A title nests nothing it keeps: anything but a heading or a paragraph is plain text.
    let mut parsed = parse(title, &mut Nesting::default());
    let (level, content) = match (parsed.len(), parsed.pop()) {
        (1, Some(Md::Heading(level, lines))) => {
            (Some(level), to_inline(split_images(join(lines)).0))
        }
        (1, Some(Md::Paragraph(lines))) => (None, to_inline(split_images(join(lines)).0)),
        _ => (None, Inline::plain(title)),
    };
    Block::new(match level {
        Some(level) => BlockKind::Heading {
            props: HeadingProps {
                level: level.clamp(1, 6),
                is_toggleable: true,
                ..HeadingProps::default()
            },
            content,
        },
        None => BlockKind::ToggleListItem {
            props: TextProps::default(),
            content,
        },
    })
}

/// The parts of a paragraph's lines, with the line breaks between them: a soft break is a
/// space, with the styles around it.
fn join(lines: Vec<Line<'_>>) -> Vec<Part> {
    let mut parts = Vec::new();
    for line in lines {
        match line.joint {
            Joint::First => {}
            Joint::Soft(marks) => parts.push(text_part(" ", marks)),
            Joint::Hard => parts.push(Part::Piece(Piece::Break)),
        }
        parts.extend(line.parts);
    }
    highlight(parts)
}

/// A paragraph's text, split where its images are: the text between them, and the images as
/// blocks, in order.
fn paragraph(parts: Vec<Part>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut text: Vec<Piece> = Vec::new();
    let has_images = parts.iter().any(|part| matches!(part, Part::Image { .. }));
    let flush = |text: &mut Vec<Piece>, blocks: &mut Vec<Block>| {
        let mut pieces = std::mem::take(text);
        if has_images {
            trim(&mut pieces);
        }
        let content = to_inline(pieces);
        if !content.is_empty() {
            blocks.push(Block::new(BlockKind::Paragraph {
                props: TextProps::default(),
                content,
            }));
        }
    };
    for part in parts {
        match part {
            Part::Image { url, alt, title } => {
                flush(&mut text, &mut blocks);
                blocks.push(image(url, alt, title));
            }
            other => text.extend(other.into_piece()),
        }
    }
    flush(&mut text, &mut blocks);
    blocks
}

fn image(url: String, name: String, caption: String) -> Block {
    Block::new(BlockKind::Image {
        props: ImageProps {
            name,
            url,
            caption,
            ..ImageProps::default()
        },
    })
}

/// Drops the whitespace at the edges of text an image was cut out of.
fn trim(pieces: &mut Vec<Piece>) {
    if let Some(Piece::Text { text, .. }) = pieces.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Piece::Text { text, .. }) = pieces.last_mut() {
        *text = text.trim_end().to_owned();
    }
    pieces.retain(|piece| !matches!(piece, Piece::Text { text, .. } if text.is_empty()));
}

/// The text of the parts without their images, and the images as blocks.
fn split_images(parts: Vec<Part>) -> (Vec<Piece>, Vec<Block>) {
    let mut text = Vec::new();
    let mut images = Vec::new();
    for part in parts {
        match part {
            Part::Image { url, alt, title } => images.push(image(url, alt, title)),
            other => text.extend(other.into_piece()),
        }
    }
    (text, images)
}

/// A list item: its first paragraph is its text, and what follows its children, read at
/// `depth`. `list_start` is its list's first number, for a numbered list, and a task marker
/// makes it a check list item whatever its list.
fn list_item(
    list_start: Option<u64>,
    index: usize,
    blocks: Vec<Md<'_>>,
    depth: usize,
    nesting: &mut Nesting,
) -> Block {
    let task = match blocks.first() {
        Some(Md::Paragraph(lines)) => lines.first().and_then(|line| line.task),
        _ => None,
    };
    // An empty paragraph a line names first is the item's child, not its text.
    let named_first = matches!(blocks.first(), Some(Md::Html(html)) if names_block(html));
    let mut converted = convert(blocks, depth, nesting).into_iter().peekable();
    let content = match converted.next_if(|block| {
        !named_first
            && matches!(block.kind, BlockKind::Paragraph { .. })
            && block.children.is_empty()
    }) {
        Some(Block {
            kind: BlockKind::Paragraph { content, .. },
            ..
        }) => content,
        _ => Vec::new(),
    };
    let kind = match (task, list_start) {
        (Some(checked), _) => BlockKind::CheckListItem {
            props: CheckListItemProps {
                checked,
                ..CheckListItemProps::default()
            },
            content,
        },
        (None, Some(start)) => BlockKind::NumberedListItem {
            props: NumberedListItemProps {
                start: (index == 0 && start != 1).then(|| u32::try_from(start).unwrap_or(u32::MAX)),
                ..NumberedListItemProps::default()
            },
            content,
        },
        (None, None) => BlockKind::BulletListItem {
            props: TextProps::default(),
            content,
        },
    };
    Block::new(kind).with_children(converted.collect())
}

/// The props of the callout a quote's first line opens, as Obsidian writes one: `[!type]`,
/// then `+` or `-` when it folds open or closed, then its title, read as plain text. The type
/// is one of the kinds or another name Obsidian gives one, in any case. The line is taken out
/// of the quote's blocks; says too whether the rest of its paragraph is left, which is the
/// callout's text.
fn callout_header(inner: &mut Vec<Md<'_>>) -> Option<(CalloutProps, bool)> {
    let Some(Md::Paragraph(lines)) = inner.first_mut() else {
        return None;
    };
    let source = lines.first()?.source.trim();
    let rest = source.strip_prefix("[!")?;
    let close = rest.find(']')?;
    let name = &rest[..close];
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let kind = CalloutKind::from_type(name)?;
    let mut after = &rest[close + 1..];
    let fold = match after.chars().next() {
        Some('+') => CalloutFold::Open,
        Some('-') => CalloutFold::Closed,
        _ => CalloutFold::None,
    };
    if fold != CalloutFold::None {
        after = &after[1..];
    }
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    let title = callout_title(after);
    lines.remove(0);
    let has_text = match lines.first_mut() {
        Some(line) => {
            line.joint = Joint::First;
            true
        }
        None => {
            inner.remove(0);
            false
        }
    };
    let props = CalloutProps { kind, title, fold };
    Some((props, has_text))
}

/// The title the rest of a callout's first line gives it, after its type and fold: the plain
/// text of what is left once whitespace around it is cut.
pub(super) fn callout_title(rest: &str) -> String {
    plain_text(&inline_from_markdown(rest.trim()))
}

/// A callout of the blocks after its first line: when `has_text`, the first is its text,
/// when it is a paragraph, and the others are its children.
fn callout(props: CalloutProps, has_text: bool, blocks: Vec<Block>) -> Block {
    let mut blocks = blocks.into_iter().peekable();
    let content = match blocks.next_if(|block| {
        has_text && matches!(block.kind, BlockKind::Paragraph { .. }) && block.children.is_empty()
    }) {
        Some(Block {
            kind: BlockKind::Paragraph { content, .. },
            ..
        }) => content,
        _ => Vec::new(),
    };
    Block::new(BlockKind::Callout { props, content }).with_children(blocks.collect())
}

/// A quote: its leading paragraphs, joined by line breaks, are its text, and what follows
/// them its children.
fn quote(blocks: Vec<Block>) -> Block {
    let mut pieces = Vec::new();
    let mut rest = blocks.into_iter().peekable();
    let mut first = true;
    while let Some(Block {
        kind: BlockKind::Paragraph { content, .. },
        ..
    }) = rest.next_if(|block| matches!(block.kind, BlockKind::Paragraph { .. }))
    {
        if !first {
            pieces.push(Piece::Break);
        }
        first = false;
        pieces.extend(to_pieces(&content));
    }
    Block::new(BlockKind::Quote {
        props: QuoteProps::default(),
        content: to_inline(pieces),
    })
    .with_children(rest.collect())
}

fn table(alignments: &[Alignment], rows: Vec<Vec<Vec<Line<'_>>>>) -> Block {
    let columns = alignments.len();
    let rows: Vec<TableRow> = rows
        .into_iter()
        .map(|cells| TableRow {
            cells: cells
                .into_iter()
                .enumerate()
                .map(|(column, lines)| {
                    let pieces = join(lines).into_iter().filter_map(|part| match part {
                        Part::Image { alt, .. } => Some(Piece::Text {
                            text: alt,
                            marks: Marks::default(),
                        }),
                        other => other.into_piece(),
                    });
                    TableCell {
                        content: to_inline(pieces),
                        props: TableCellProps {
                            text_alignment: match alignments.get(column) {
                                Some(Alignment::Center) => TextAlignment::Center,
                                Some(Alignment::Right) => TextAlignment::Right,
                                _ => TextAlignment::Left,
                            },
                            ..TableCellProps::default()
                        },
                    }
                })
                .collect(),
        })
        .collect();
    Block::new(BlockKind::Table {
        props: TableProps::default(),
        content: TableContent {
            column_widths: vec![None; columns],
            header_rows: Some(1),
            header_cols: None,
            rows,
        },
    })
}
