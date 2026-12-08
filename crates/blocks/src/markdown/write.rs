//! Document to markdown.

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag};

use super::parse::{options, read_line};
use crate::inline::{Marks, Piece, to_inline, to_pieces};
use crate::model::{
    Block, BlockKind, CalloutFold, CalloutKind, CalloutProps, DEFAULT_LANGUAGE, DatabaseProps,
    Document, EmbedProps, HIGHLIGHT_COLOR, Inline, Mention, TableContent, TextAlignment,
};

/// The document as markdown, ending with a line break unless it is empty.
pub fn to_markdown(document: &Document) -> String {
    write(document, false)
}

/// The document as markdown with each block's id on a line of its own before the block, as
/// [the module docs](super#block-ids) set out. Reading it gives the same blocks as reading
/// [`to_markdown`]'s.
pub fn to_markdown_with_ids(document: &Document) -> String {
    write(document, true)
}

/// The line that names the block after it: `<!-- block <id> -->`.
pub(super) fn id_line(id: &str) -> String {
    format!("{ID_OPEN}{} {ID_CLOSE}", encode_id(id))
}

/// What starts and ends a line naming a block.
pub(super) const ID_OPEN: &str = "<!-- block ";
pub(super) const ID_CLOSE: &str = "-->";

fn write(document: &Document, ids: bool) -> String {
    let lines = blocks(&document.blocks, ids);
    if lines.is_empty() {
        return String::new();
    }
    let mut markdown = lines.join("\n");
    markdown.push('\n');
    markdown
}

/// Which list a block's lines continue: items of the same list are written without a blank
/// line between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Bullet,
    Numbered(char),
}

/// The largest number CommonMark reads as a list item's.
const MAX_NUMBER: u64 = 999_999_999;

/// The lines of a sequence of sibling blocks, each after the line naming it when `ids`.
fn blocks(blocks: &[Block], ids: bool) -> Vec<String> {
    let mut flat = Vec::new();
    flatten(blocks, ids, &mut flat);
    let mut lines: Vec<String> = Vec::new();
    let mut previous: Option<List> = None;
    let mut number: u64 = 0;
    let mut delimiter = '.';
    for block in flat {
        let (rendered, list) = match &block.kind {
            BlockKind::BulletListItem { content, .. } => (
                list_item("- ", "", content, &block.children, ids),
                Some(List::Bullet),
            ),
            BlockKind::CheckListItem { props, content } => {
                let check = if props.checked { "[x] " } else { "[ ] " };
                (
                    list_item("- ", check, content, &block.children, ids),
                    Some(List::Bullet),
                )
            }
            BlockKind::NumberedListItem { props, content } => {
                match (previous, props.start) {
                    (Some(List::Numbered(_)), None) => number += 1,
                    (Some(List::Numbered(_)), Some(start)) => {
                        delimiter = if delimiter == '.' { ')' } else { '.' };
                        number = u64::from(start);
                    }
                    (_, start) => {
                        delimiter = '.';
                        number = u64::from(start.unwrap_or(1));
                    }
                }
                // CommonMark reads at most nine digits as a list item's number.
                let marker = format!("{}{delimiter} ", number.min(MAX_NUMBER));
                (
                    list_item(&marker, "", content, &block.children, ids),
                    Some(List::Numbered(delimiter)),
                )
            }
            _ => (block_lines(block, ids), None),
        };
        if !lines.is_empty() && (list.is_none() || list != previous) {
            lines.push(String::new());
        }
        if ids && let Some(id) = &block.id {
            lines.push(id_line(id));
        }
        lines.extend(rendered);
        previous = list;
    }
    lines
}

/// The blocks to write at one level: children of blocks that cannot hold them in markdown
/// come after their parent, and empty paragraphs are left out, unless their ids are written.
fn flatten<'a>(blocks: &'a [Block], ids: bool, flat: &mut Vec<&'a Block>) {
    for block in blocks {
        if holds_children(block) {
            flat.push(block);
            continue;
        }
        let empty_paragraph =
            matches!(&block.kind, BlockKind::Paragraph { content, .. } if content.is_empty());
        if ids || !empty_paragraph {
            flat.push(block);
        }
        flatten(&block.children, ids, flat);
    }
}

/// Whether a block's children are written in it, rather than after it.
pub(crate) fn holds_children(block: &Block) -> bool {
    match &block.kind {
        BlockKind::BulletListItem { .. }
        | BlockKind::NumberedListItem { .. }
        | BlockKind::CheckListItem { .. }
        | BlockKind::ToggleListItem { .. } => true,
        BlockKind::Heading { props, .. } => props.is_toggleable,
        // A callout's children follow its text inside it, after a line of `>` alone.
        BlockKind::Callout { .. } => true,
        // A quote holds its children, as a quote of `> - a` reads, unless they start with a
        // paragraph, which would read as more of the quote's own text.
        BlockKind::Quote { .. } => block
            .children
            .first()
            .is_some_and(|child| !matches!(child.kind, BlockKind::Paragraph { .. })),
        _ => false,
    }
}

fn list_item(
    marker: &str,
    check: &str,
    content: &[Inline],
    children: &[Block],
    ids: bool,
) -> Vec<String> {
    let indent = " ".repeat(marker.len());
    let text = inline(content, Context::lines());
    let mut lines = Vec::new();
    for (index, line) in text.iter().enumerate() {
        if index == 0 {
            lines.push(format!("{marker}{check}{line}").trim_end().to_owned());
        } else {
            lines.push(indented(&indent, line));
        }
    }
    if lines.is_empty() {
        lines.push(format!("{marker}{check}").trim_end().to_owned());
    }
    let nested = blocks(children, ids);
    let starts_with_list = children.first().is_some_and(|child| {
        matches!(
            child.kind,
            BlockKind::BulletListItem { .. }
                | BlockKind::NumberedListItem { .. }
                | BlockKind::CheckListItem { .. }
        )
    });
    if !nested.is_empty() && !starts_with_list && !(content.is_empty() && check.is_empty()) {
        lines.push(String::new());
    }
    lines.extend(nested.iter().map(|line| indented(&indent, line)));
    lines
}

fn indented(indent: &str, line: &str) -> String {
    if line.is_empty() {
        String::new()
    } else {
        format!("{indent}{line}")
    }
}

/// The lines of one block that is not a list item.
fn block_lines(block: &Block, ids: bool) -> Vec<String> {
    match &block.kind {
        BlockKind::Paragraph { content, .. } => inline(content, Context::lines()),
        BlockKind::Heading { props, content } => {
            let hashes = "#".repeat(usize::from(props.level.clamp(1, 6)));
            let title = heading_line(&hashes, content);
            if props.is_toggleable {
                toggle(&title, &block.children, ids)
            } else {
                vec![title]
            }
        }
        BlockKind::ToggleListItem { content, .. } => {
            let title = single_line(content, Context::title());
            toggle(&title, &block.children, ids)
        }
        BlockKind::Quote { content, .. } => {
            let mut lines: Vec<String> = inline(content, Context::lines())
                .iter()
                .map(quoted)
                .collect();
            if holds_children(block) {
                if !lines.is_empty() {
                    lines.push(">".to_owned());
                }
                lines.extend(blocks(&block.children, ids).iter().map(quoted));
            }
            if lines.is_empty() {
                lines.push(">".to_owned());
            }
            lines
        }
        BlockKind::CodeBlock { props, code } => code_block(&props.language, code),
        BlockKind::Divider { .. } => vec!["---".to_owned()],
        BlockKind::Table { content, .. } => table(content),
        BlockKind::Image { props } => vec![format!(
            "![{}]({})",
            escape_text(&props.name, Edges::default(), Context::inline()),
            target(&props.url, &props.caption)
        )],
        BlockKind::Video { props } => vec![media("video", &props.name, &props.url, &props.caption)],
        BlockKind::Audio { props } => vec![media("audio", &props.name, &props.url, &props.caption)],
        BlockKind::File { props } => vec![media("file", &props.name, &props.url, &props.caption)],
        BlockKind::Database { props } => vec![database(props)],
        BlockKind::Callout { props, content } => callout(props, content, &block.children, ids),
        BlockKind::Embed { props } => vec![embed(props)],
        BlockKind::BulletListItem { .. }
        | BlockKind::NumberedListItem { .. }
        | BlockKind::CheckListItem { .. } => Vec::new(),
    }
}

/// A line of a quote or a callout: `> ` before it, or `>` alone for an empty one.
fn quoted(line: &String) -> String {
    if line.is_empty() {
        ">".to_owned()
    } else {
        format!("> {line}")
    }
}

/// A callout as Obsidian writes one: `> [!kind]`, `+` or `-` when it folds open or closed,
/// and its title; then its text, and after a line of `>` alone its children, each line
/// quoted.
fn callout(props: &CalloutProps, content: &[Inline], children: &[Block], ids: bool) -> Vec<String> {
    let fold = match props.fold {
        CalloutFold::None => "",
        CalloutFold::Open => "+",
        CalloutFold::Closed => "-",
    };
    let mut header = format!("[!{}]{fold}", props.kind.as_str());
    let title: String = props
        .title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if !title.is_empty() {
        header.push(' ');
        header.push_str(&callout_title(&title));
    }
    let mut lines = vec![header];
    lines.extend(inline(content, Context::lines()));
    let nested = blocks(children, ids);
    if !nested.is_empty() {
        lines.push(String::new());
        lines.extend(nested);
    }
    lines.iter().map(quoted).collect()
}

/// A callout's title, plain text, as other text on one line is written, so that Obsidian's
/// wikilinks and math in it stay as they are; where that would not read back as the title,
/// with every character markdown would read as syntax escaped.
fn callout_title(title: &str) -> String {
    let written = single_line(&Inline::plain(title), Context::inline());
    if super::parse::callout_title(&written) == title {
        return written;
    }
    let edges = Edges {
        first: true,
        last: true,
        ..Edges::default()
    };
    escape_text(title, edges, Context::inline())
}

/// An embed: `![[Title]]{page:<id>}`, the title with `\`, `[`, `]` and `|` escaped by a
/// backslash and the id encoded as a database's is.
fn embed(props: &EmbedProps) -> String {
    let mut title = String::with_capacity(props.title.len());
    for c in props.title.chars() {
        if matches!(c, '\\' | '[' | ']' | '|') {
            title.push('\\');
        }
        title.push(if c.is_control() { ' ' } else { c });
    }
    format!("![[{title}]]{{page:{}}}", encode_id(&props.page_id))
}

fn heading_line(hashes: &str, content: &[Inline]) -> String {
    let text = single_line(content, Context::heading());
    if text.is_empty() {
        hashes.to_owned()
    } else {
        format!("{hashes} {text}")
    }
}

fn toggle(title: &str, children: &[Block], ids: bool) -> Vec<String> {
    let mut lines = vec![if title.is_empty() {
        ":::toggle".to_owned()
    } else {
        format!(":::toggle {title}")
    }];
    let nested = blocks(children, ids);
    if !nested.is_empty() {
        lines.push(String::new());
        lines.extend(nested);
        lines.push(String::new());
    }
    lines.push(":::".to_owned());
    lines
}

fn media(name: &str, file: &str, url: &str, caption: &str) -> String {
    format!(
        ":::{name} [{}]({})",
        escape_text(file, Edges::default(), Context::inline()),
        target(url, caption)
    )
}

/// `:::database`, the database's id unless it is empty, and `view=` with the view's id when
/// there is one.
fn database(props: &DatabaseProps) -> String {
    let mut line = ":::database".to_owned();
    if !props.database_id.is_empty() {
        line.push(' ');
        line.push_str(&encode_id(&props.database_id));
    }
    if let Some(view) = &props.view_id {
        line.push_str(" view=");
        line.push_str(&encode_id(view));
    }
    line
}

/// An id as one word that markdown leaves as it is: every byte but ASCII letters, digits,
/// `-`, `_`, `.` and `~` percent-encoded, so a UUID is written unchanged.
pub(crate) fn encode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A link's or image's destination, with its title when there is one.
fn target(url: &str, title: &str) -> String {
    let needs_brackets = url.chars().any(|c| c.is_whitespace() || c.is_control());
    let mut out = String::new();
    if needs_brackets {
        out.push('<');
        for c in url.chars() {
            if matches!(c, '<' | '>' | '\\') {
                out.push('\\');
            }
            out.push(if c.is_control() { ' ' } else { c });
        }
        out.push('>');
    } else {
        for c in url.chars() {
            if matches!(c, '(' | ')' | '<' | '>' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
    }
    if !title.is_empty() {
        out.push_str(" \"");
        for c in title.chars() {
            match c {
                '"' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '\n' | '\r' => out.push(' '),
                _ => out.push(c),
            }
        }
        out.push('"');
    }
    out
}

fn code_block(language: &str, code: &str) -> Vec<String> {
    let longest = |fence: char| {
        code.lines()
            .map(|line| {
                let trimmed = line.trim_start();
                trimmed.chars().take_while(|c| *c == fence).count()
            })
            .max()
            .unwrap_or(0)
    };
    let info = if language == DEFAULT_LANGUAGE {
        ""
    } else {
        language
    };
    let fence_char = if info.contains('`') { '~' } else { '`' };
    let fence = fence_char
        .to_string()
        .repeat(longest(fence_char).max(2) + 1);
    let mut lines = vec![format!("{fence}{}", info.replace(['\n', '\r'], " "))];
    if !code.is_empty() {
        lines.extend(code.split('\n').map(str::to_owned));
    }
    lines.push(fence);
    lines
}

fn table(content: &TableContent) -> Vec<String> {
    let columns = content
        .rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0)
        .max(1);
    let alignments: Vec<TextAlignment> = (0..columns)
        .map(|column| {
            let mut cells = content.rows.iter().filter_map(|row| row.cells.get(column));
            let first = cells
                .next()
                .map_or(TextAlignment::Left, |cell| cell.props.text_alignment);
            if cells.all(|cell| cell.props.text_alignment == first) {
                first
            } else {
                TextAlignment::Left
            }
        })
        .collect();
    let row_line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let rendered_row = |index: usize| -> Vec<String> {
        (0..columns)
            .map(|column| {
                content
                    .rows
                    .get(index)
                    .and_then(|row| row.cells.get(column))
                    .map(|cell| single_line(&cell.content, Context::cell()))
                    .unwrap_or_default()
            })
            .collect()
    };
    let mut lines = vec![row_line(rendered_row(0))];
    lines.push(row_line(
        alignments
            .iter()
            .map(|alignment| match alignment {
                TextAlignment::Center => ":---:".to_owned(),
                TextAlignment::Right => "---:".to_owned(),
                TextAlignment::Left | TextAlignment::Justify => "---".to_owned(),
            })
            .collect(),
    ));
    for index in 1..content.rows.len() {
        lines.push(row_line(rendered_row(index)));
    }
    lines
}

// Inline content.

/// Where inline content is written, which decides what must be escaped and how line breaks
/// are written.
#[derive(Debug, Clone, Copy)]
struct Context {
    /// Line breaks as `<br>` on one line, rather than lines ending in `\`.
    one_line: bool,
    /// Whether each line starts a block, so a leading `#`, `-` or `1.` must be escaped.
    starts_lines: bool,
    /// In a heading, where a `#` after a space could close it.
    heading: bool,
    /// In a table cell, where `|` ends the cell.
    cell: bool,
    /// Whether a `$` could delimit math.
    dollars: Dollars,
}

impl Context {
    fn lines() -> Self {
        Self {
            one_line: false,
            starts_lines: true,
            heading: false,
            cell: false,
            dollars: Dollars::Guard,
        }
    }

    fn title() -> Self {
        Self {
            one_line: true,
            ..Self::lines()
        }
    }

    fn heading() -> Self {
        Self {
            one_line: true,
            starts_lines: false,
            heading: true,
            ..Self::lines()
        }
    }

    fn cell() -> Self {
        Self {
            one_line: true,
            starts_lines: false,
            cell: true,
            ..Self::lines()
        }
    }

    fn inline() -> Self {
        Self {
            one_line: true,
            starts_lines: false,
            ..Self::lines()
        }
    }
}

/// Whether the `$` of a block's text could delimit math, which markdown keeps as it is
/// written: `$…$` and `$$…$$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dollars {
    /// None could: each is written as it is.
    Inert,
    /// Some could: each is escaped, but for those of the math the text holds, which is
    /// written as it is.
    Guard,
}

fn single_line(content: &[Inline], context: Context) -> String {
    inline(content, context).join("")
}

/// A piece of a line: text with its marks, or a mention, which has none.
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    Text(String, Marks),
    Mention(Mention),
}

/// A mention as markdown: `@[label](kind:target)`, the label escaped as text is.
fn mention_markdown(mention: &Mention) -> String {
    let props = &mention.props;
    let label: String = props
        .label
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!(
        "@[{}]({})",
        escape_text(&label, Edges::default(), Context::inline()),
        target(&format!("{}:{}", props.kind.as_str(), props.target), "")
    )
}

/// The lines of a block's inline content. A line break becomes `\` at the end of the line,
/// or `<br>` where a backslash would not make one: at the start or end of the content, and
/// where the context is one line. A break inside math, as Obsidian writes display math on
/// lines of its own, is the end of the line alone, where the math reads back so.
fn inline(content: &[Inline], context: Context) -> Vec<String> {
    let mut lines: Vec<Vec<Segment>> = vec![Vec::new()];
    for piece in to_pieces(content) {
        match piece {
            Piece::Text { text, marks } => {
                if let Some(line) = lines.last_mut() {
                    line.push(Segment::Text(text, marks));
                }
            }
            Piece::Mention(mention) => {
                if let Some(line) = lines.last_mut() {
                    line.push(Segment::Mention(mention));
                }
            }
            Piece::Break => lines.push(Vec::new()),
        }
    }
    if lines.len() == 1 && lines[0].is_empty() {
        return Vec::new();
    }
    let lines: Vec<Vec<Segment>> = lines.iter().map(|line| expel_whitespace(line)).collect();
    let context = Context {
        dollars: dollars(&lines),
        ..context
    };
    // Whether the break after each line is inside math, and written as a line ending alone.
    let mut in_math = vec![false; lines.len()];
    let mut rendered: Vec<String> = Vec::with_capacity(lines.len());
    let mut groups = math_groups(&lines, context).into_iter().peekable();
    let mut index = 0;
    while index < lines.len() {
        let Some(group) = groups.next_if(|group| group.start == index) else {
            rendered.push(render_line(&lines[index], context));
            index += 1;
            continue;
        };
        match render_math_lines(&lines[group.clone()], context) {
            Some(written) => {
                in_math[group.start..group.end - 1].fill(true);
                rendered.extend(written);
            }
            None => rendered.extend(
                lines[group.clone()]
                    .iter()
                    .map(|line| render_line(line, context)),
            ),
        }
        index = group.end;
    }
    let last = rendered.len() - 1;
    let mut out: Vec<String> = Vec::new();
    let mut current = rendered[0].clone();
    for (index, line) in rendered.iter().enumerate().skip(1) {
        let edge = (index == last && line.is_empty()) || (index == 1 && rendered[0].is_empty());
        if in_math[index - 1] {
            out.push(std::mem::take(&mut current));
            current.clone_from(line);
        } else if context.one_line || edge {
            current.push_str("<br>");
            current.push_str(line);
        } else {
            current.push('\\');
            out.push(std::mem::take(&mut current));
            current.clone_from(line);
        }
    }
    out.push(current);
    out
}

/// The lines math joins, where a block's text holds math across its line breaks: each group
/// from the line a span of math starts in to the line it ends in, spans that share a line in
/// one group. Each is a guess, which [`render_math_lines`] confirms.
fn math_groups(lines: &[Vec<Segment>], context: Context) -> Vec<Range<usize>> {
    if context.one_line || context.dollars != Dollars::Guard || lines.len() < 2 {
        return Vec::new();
    }
    // The lines' text, a break between each two, and the line each character is on.
    let mut chars: Vec<char> = Vec::new();
    let mut line_of: Vec<usize> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            chars.push('\n');
            line_of.push(index - 1);
        }
        for segment in line {
            match segment {
                Segment::Text(text, _) => chars.extend(text.chars()),
                Segment::Mention(_) => chars.push('@'),
            }
        }
        line_of.resize(chars.len(), index);
    }
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let span = match chars[at] {
            '$' => math(&chars[at..], context),
            _ => None,
        };
        let Some(len) = span else {
            at += 1;
            continue;
        };
        let (first, last) = (line_of[at], line_of[at + len - 1]);
        if first < last {
            match groups.last_mut() {
                Some(group) if group.end > first => group.end = last + 1,
                _ => groups.push(first..last + 1),
            }
        }
        at += len;
    }
    groups
}

/// The lines math joins written as one line with that math as it is, the breaks in it line
/// endings alone, then cut at them; `None` where that does not read back as the same lines.
fn render_math_lines(lines: &[Vec<Segment>], context: Context) -> Option<Vec<String>> {
    let mut joined: Vec<Segment> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            joined.push(Segment::Text("\n".to_owned(), Marks::default()));
        }
        joined.extend(line.iter().cloned());
    }
    let written = render_line(&joined, context);
    if !reads_back(&written, &joined, context.starts_lines) {
        return None;
    }
    let cut: Vec<String> = written.split('\n').map(str::to_owned).collect();
    (cut.len() == lines.len()).then_some(cut)
}

/// Whether markdown could read math in a block's lines if their `$` were written as they are:
/// whether one that could open math comes before one that could close it. A `$` opens math
/// before anything but whitespace, and closes it after anything but whitespace, as
/// pulldown-cmark's math extension has it. What the text is written with around its runs,
/// between its lines and at their edges, delimiters, breaks and character references, is
/// taken for something other than whitespace.
fn dollars(lines: &[Vec<Segment>]) -> Dollars {
    let mut chars: Vec<char> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            chars.push('x');
        }
        let start = chars.len();
        for (at, segment) in line.iter().enumerate() {
            if at > 0 {
                chars.push('x');
            }
            match segment {
                Segment::Text(text, _) => {
                    chars.extend(text.chars().map(|c| if c == '\r' { 'x' } else { c }));
                }
                Segment::Mention(_) => chars.push('x'),
            }
        }
        if chars.len() > start {
            let end = chars.len() - 1;
            for edge in [start, end] {
                if matches!(chars[edge], ' ' | '\t') {
                    chars[edge] = 'x';
                }
            }
        }
    }
    let mut opened = false;
    for (at, &c) in chars.iter().enumerate() {
        if c != '$' {
            continue;
        }
        let before = at.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(at + 1);
        if opened && before.is_some_and(|b| !b.is_ascii_whitespace()) {
            return Dollars::Guard;
        }
        opened |= after.is_some_and(|a| !a.is_ascii_whitespace());
    }
    Dollars::Inert
}

/// A style written with delimiters or tags around its text.
#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Link(String),
    Underline,
    Bold,
    Italic,
    Strike,
    Highlight,
}

impl Kind {
    /// The styles of `marks`, in the order they open when they start together.
    fn of(marks: &Marks) -> Vec<Kind> {
        let mut kinds = Vec::new();
        if let Some(href) = &marks.link {
            kinds.push(Kind::Link(href.clone()));
        }
        if marks.styles.underline {
            kinds.push(Kind::Underline);
        }
        if marks.styles.bold {
            kinds.push(Kind::Bold);
        }
        if marks.styles.italic {
            kinds.push(Kind::Italic);
        }
        if marks.styles.strike {
            kinds.push(Kind::Strike);
        }
        if highlighted(marks) {
            kinds.push(Kind::Highlight);
        }
        kinds
    }

    fn delimiter(&self) -> Option<&'static str> {
        match self {
            Kind::Bold => Some("**"),
            Kind::Italic => Some("*"),
            Kind::Strike => Some("~~"),
            Kind::Highlight => Some("=="),
            Kind::Link(_) | Kind::Underline => None,
        }
    }

    fn open(&self, html: bool) -> String {
        match (self, html) {
            (Kind::Link(_), _) => "[".to_owned(),
            (Kind::Underline, _) => "<u>".to_owned(),
            (Kind::Bold, true) => "<strong>".to_owned(),
            (Kind::Italic, true) => "<em>".to_owned(),
            (Kind::Strike, true) => "<del>".to_owned(),
            (Kind::Highlight, true) => "<mark>".to_owned(),
            (kind, false) => kind.delimiter().unwrap_or_default().to_owned(),
        }
    }

    fn close(&self, html: bool) -> String {
        match (self, html) {
            (Kind::Link(href), _) => format!("]({})", target(href, "")),
            (Kind::Underline, _) => "</u>".to_owned(),
            (Kind::Bold, true) => "</strong>".to_owned(),
            (Kind::Italic, true) => "</em>".to_owned(),
            (Kind::Strike, true) => "</del>".to_owned(),
            (Kind::Highlight, true) => "</mark>".to_owned(),
            (kind, false) => kind.delimiter().unwrap_or_default().to_owned(),
        }
    }
}

/// Whether text with these marks is highlighted: its background is the highlight's colour.
fn highlighted(marks: &Marks) -> bool {
    marks.styles.background_color.as_deref() == Some(HIGHLIGHT_COLOR)
}

#[derive(Debug, Clone)]
enum Token {
    Text(String),
    Code(String),
    /// A mention's markdown, written as it is, outside every style.
    Mention(String),
    /// A style opening, with the index of the token that closes it.
    Open(Kind, usize),
    Close(Kind),
}

/// One line of inline content, its runs' whitespace moved out of their styles already. It
/// is written first with the math, wikilinks and pairs of brackets its text holds as they
/// are, so that markdown written in Obsidian comes back as it was. Where that would not read
/// back as the same content, the line is written with all of them escaped, and where its
/// highlights' `==` would not either, with `<mark>` tags for them.
fn render_line(runs: &[Segment], context: Context) -> String {
    let tokens = tokenize(runs);
    let first = render(&tokens, context, true, false);
    let confirmed = |line: &str| reads_back(line, runs, context.starts_lines);
    if !(first.relaxed || first.delimits_highlights) || confirmed(&first.line) {
        return first.line;
    }
    if first.relaxed {
        let strict = render(&tokens, context, false, false);
        if !strict.delimits_highlights || confirmed(&strict.line) {
            return strict.line;
        }
    }
    render(&tokens, context, false, true).line
}

/// A line as [`assemble`] writes it, once every style whose delimiters would not parse is
/// written as tags.
fn render(tokens: &[Token], context: Context, relax: bool, mark_tags: bool) -> Assembled {
    // Styles start as delimiters. Where CommonMark would read a style's delimiters otherwise,
    // as the characters around them can make it, that style is written as HTML tags.
    let mut html: Vec<bool> = tokens
        .iter()
        .map(|token| mark_tags && matches!(token, Token::Open(Kind::Highlight, _)))
        .collect();
    loop {
        let assembled = assemble(tokens, &html, context, relax);
        let misread = misread(&assembled.line, tokens, &assembled.delimiters);
        if misread.is_empty() {
            return assembled;
        }
        for token in misread {
            html[token] = true;
        }
    }
}

/// Whether a line reads back as the runs it was written from, as far as markdown keeps
/// them: their text, styles but colours, links and mentions, and their highlights.
/// Unless `starts_block`, the line is read as it is where nothing it starts with starts a
/// block, as in a heading or a table cell.
fn reads_back(line: &str, runs: &[Segment], starts_block: bool) -> bool {
    let pieces = runs.iter().map(|segment| match segment {
        Segment::Text(text, marks) => {
            let mut marks = marks.clone();
            marks.styles.text_color = None;
            if !highlighted(&marks) {
                marks.styles.background_color = None;
            }
            Piece::Text {
                text: text.clone(),
                marks,
            }
        }
        Segment::Mention(mention) => Piece::Mention(mention.clone()),
    });
    read_line(line, starts_block).is_some_and(|content| content == to_inline(pieces))
}

/// Moves whitespace at the edges of bold, italic, strikethrough and highlighted text outside
/// the style, as delimiters next to whitespace do not parse, in each stretch of text between
/// mentions.
fn expel_whitespace(segments: &[Segment]) -> Vec<Segment> {
    let mut out = Vec::with_capacity(segments.len());
    let mut texts: Vec<(String, Marks)> = Vec::new();
    let flush = |texts: &mut Vec<(String, Marks)>, out: &mut Vec<Segment>| {
        out.extend(
            expel(&std::mem::take(texts))
                .into_iter()
                .map(|(text, marks)| Segment::Text(text, marks)),
        );
    };
    for segment in segments {
        match segment {
            Segment::Text(text, marks) => texts.push((text.clone(), marks.clone())),
            Segment::Mention(mention) => {
                flush(&mut texts, &mut out);
                out.push(Segment::Mention(mention.clone()));
            }
        }
    }
    flush(&mut texts, &mut out);
    out
}

fn expel(runs: &[(String, Marks)]) -> Vec<(String, Marks)> {
    let mut chars: Vec<(char, Marks)> = runs
        .iter()
        .flat_map(|(text, marks)| text.chars().map(move |c| (c, marks.clone())))
        .collect();
    type Has = fn(&Marks) -> bool;
    type Clear = fn(&mut Marks);
    let styles: [(Has, Clear); 4] = [
        (|m| m.styles.bold, |m| m.styles.bold = false),
        (|m| m.styles.italic, |m| m.styles.italic = false),
        (|m| m.styles.strike, |m| m.styles.strike = false),
        (highlighted, |m| m.styles.background_color = None),
    ];
    for (has, clear) in styles {
        let mut index = 0;
        while index < chars.len() {
            if !has(&chars[index].1) {
                index += 1;
                continue;
            }
            let start = index;
            while index < chars.len() && has(&chars[index].1) {
                index += 1;
            }
            let end = index;
            let mut from = start;
            while from < end && chars[from].0.is_whitespace() {
                clear(&mut chars[from].1);
                from += 1;
            }
            let mut to = end;
            while to > from && chars[to - 1].0.is_whitespace() {
                clear(&mut chars[to - 1].1);
                to -= 1;
            }
        }
    }
    let mut merged: Vec<(String, Marks)> = Vec::new();
    for (c, marks) in chars {
        match merged.last_mut() {
            Some((text, last)) if *last == marks => text.push(c),
            _ => merged.push((c.to_string(), marks)),
        }
    }
    merged
}

/// The runs as tokens, styles opening and closing as a stack: a style that ends while one
/// opened after it goes on closes that one too, which then opens again. A mention closes
/// every style, which opens again after it. Runs that differ only in what markdown does not
/// write, such as their colours, are one text.
fn tokenize(runs: &[Segment]) -> Vec<Token> {
    let kinds: Vec<Vec<Kind>> = runs
        .iter()
        .map(|segment| match segment {
            Segment::Text(_, marks) => Kind::of(marks),
            Segment::Mention(_) => Vec::new(),
        })
        .collect();
    let mut tokens = Vec::new();
    let mut stack: Vec<(Kind, usize)> = Vec::new();
    for (index, segment) in runs.iter().enumerate() {
        let wanted = &kinds[index];
        let keep = stack
            .iter()
            .take_while(|(kind, _)| wanted.contains(kind))
            .count();
        while stack.len() > keep {
            close(&mut tokens, &mut stack);
        }
        let mut opening: Vec<&Kind> = wanted
            .iter()
            .filter(|kind| !stack.iter().any(|(open, _)| open == *kind))
            .collect();
        // The style that goes on longest opens first, so it closes last.
        let reach = |kind: &Kind| {
            kinds[index..]
                .iter()
                .take_while(|later| later.contains(kind))
                .count()
        };
        opening.sort_by_key(|kind| std::cmp::Reverse(reach(kind)));
        for kind in opening {
            stack.push((kind.clone(), tokens.len()));
            tokens.push(Token::Open(kind.clone(), 0));
        }
        match segment {
            Segment::Text(text, marks) if marks.styles.code => {
                tokens.push(Token::Code(text.clone()));
            }
            Segment::Text(text, _) => match tokens.last_mut() {
                Some(Token::Text(last)) => last.push_str(text),
                _ => tokens.push(Token::Text(text.clone())),
            },
            Segment::Mention(mention) => tokens.push(Token::Mention(mention_markdown(mention))),
        }
    }
    while !stack.is_empty() {
        close(&mut tokens, &mut stack);
    }
    tokens
}

fn close(tokens: &mut Vec<Token>, stack: &mut Vec<(Kind, usize)>) {
    if let Some((kind, open)) = stack.pop() {
        let at = tokens.len();
        if let Some(Token::Open(_, closing)) = tokens.get_mut(open) {
            *closing = at;
        }
        tokens.push(Token::Close(kind));
    }
}

/// A delimiter written for a style, where it is in the line.
#[derive(Debug)]
struct Delimiter {
    /// The opening token of its style.
    open_token: usize,
    opens: bool,
    range: Range<usize>,
    symbol: char,
}

/// The styles, by their opening token, whose delimiters CommonMark does not read as the
/// style they were written for. The line is parsed as markdown, and each style it finds is
/// compared with the ones written. CommonMark takes delimiters from the inner end of a run
/// of them, so a style's extent is taken to the edges of the delimiter runs it starts and
/// ends in: `***x***` is bold and italic over `x` whichever of the two it reads as outer.
/// Highlights are not among them: their delimiters, which CommonMark does not know, are
/// checked as the whole line is.
fn misread(line: &str, tokens: &[Token], delimiters: &[Delimiter]) -> Vec<usize> {
    if delimiters.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<&Delimiter> = delimiters.iter().collect();
    sorted.sort_by_key(|delimiter| delimiter.range.start);
    let mut runs: Vec<(Range<usize>, char)> = Vec::new();
    for delimiter in sorted {
        match runs.last_mut() {
            Some((run, symbol))
                if run.end == delimiter.range.start && *symbol == delimiter.symbol =>
            {
                run.end = delimiter.range.end;
            }
            _ => runs.push((delimiter.range.clone(), delimiter.symbol)),
        }
    }
    let widen = |range: Range<usize>| {
        let start = runs
            .iter()
            .find(|(run, _)| run.start <= range.start && range.start < run.end)
            .map_or(range.start, |(run, _)| run.start);
        let end = runs
            .iter()
            .find(|(run, _)| run.start < range.end && range.end <= run.end)
            .map_or(range.end, |(run, _)| run.end);
        start..end
    };
    let mut read: Vec<(&'static str, Range<usize>)> = Parser::new_ext(line, options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Strong) => Some(("bold", widen(range))),
            Event::Start(Tag::Emphasis) => Some(("italic", widen(range))),
            Event::Start(Tag::Strikethrough) => Some(("strike", widen(range))),
            _ => None,
        })
        .collect();
    let mut misread = Vec::new();
    for opener in delimiters.iter().filter(|delimiter| delimiter.opens) {
        let Some(closer) = delimiters
            .iter()
            .find(|delimiter| !delimiter.opens && delimiter.open_token == opener.open_token)
        else {
            continue;
        };
        let style = match &tokens[opener.open_token] {
            Token::Open(Kind::Bold, _) => "bold",
            Token::Open(Kind::Italic, _) => "italic",
            _ => "strike",
        };
        let written = (style, widen(opener.range.start..closer.range.end));
        match read.iter().position(|found| *found == written) {
            Some(found) => {
                read.swap_remove(found);
            }
            None => misread.push(opener.open_token),
        }
    }
    misread
}

/// A line as markdown, with where each style's delimiters are in it, whether any of its text
/// was written as it is where it is otherwise escaped, and whether any highlight was written
/// with `==`.
struct Assembled {
    line: String,
    delimiters: Vec<Delimiter>,
    relaxed: bool,
    delimits_highlights: bool,
}

/// The line's markdown, its text written as it is where `relax` lets [`escape`] do so.
fn assemble(tokens: &[Token], html: &[bool], context: Context, relax: bool) -> Assembled {
    let mut out = String::new();
    let mut delimiters = Vec::new();
    let mut relaxed = false;
    let mut delimits_highlights = false;
    let mut open_of: Vec<usize> = vec![0; tokens.len()];
    for (index, token) in tokens.iter().enumerate() {
        if let Token::Open(_, closing) = token
            && let Some(slot) = open_of.get_mut(*closing)
        {
            *slot = index;
        }
    }
    // Whether the token at an index is a highlight's `==`.
    let highlight_delimiter = |index: usize| match tokens.get(index) {
        Some(Token::Open(Kind::Highlight, _)) => !html[index],
        Some(Token::Close(Kind::Highlight)) => !html[open_of[index]],
        _ => false,
    };
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Text(text) => {
                let at_start = out.is_empty();
                let edges = Edges {
                    line_start: context.starts_lines && at_start,
                    first: at_start,
                    last: index + 1 == tokens.len(),
                    eq_before: index > 0 && highlight_delimiter(index - 1),
                    eq_after: highlight_delimiter(index + 1),
                };
                let (escaped, kept) = escape(text, edges, context, relax);
                relaxed |= kept;
                out.push_str(&escaped);
            }
            Token::Code(code) => out.push_str(&code_span(code, context.cell)),
            Token::Mention(markdown) => out.push_str(markdown),
            Token::Open(kind, _) => {
                let as_html = html[index];
                if matches!(kind, Kind::Link(_)) && out.ends_with('!') {
                    // `![` would open an image.
                    out.pop();
                    out.push_str("\\!");
                }
                if let Kind::Link(href) = kind
                    && super::parse::mention_target(href).is_some()
                    && out.ends_with('@')
                {
                    // `@[` before such a link would read as a mention.
                    out.pop();
                    out.push_str("\\@");
                }
                let start = out.len();
                out.push_str(&kind.open(as_html));
                match (kind, kind.delimiter(), as_html) {
                    (Kind::Highlight, _, false) => delimits_highlights = true,
                    (_, Some(symbol), false) => delimiters.push(Delimiter {
                        open_token: index,
                        opens: true,
                        range: start..out.len(),
                        symbol: symbol.chars().next().unwrap_or('*'),
                    }),
                    _ => {}
                }
            }
            Token::Close(kind) => {
                let open = open_of[index];
                let as_html = html[open];
                let start = out.len();
                out.push_str(&kind.close(as_html));
                if let (false, Some(symbol), false) =
                    (*kind == Kind::Highlight, kind.delimiter(), as_html)
                {
                    delimiters.push(Delimiter {
                        open_token: open,
                        opens: false,
                        range: start..out.len(),
                        symbol: symbol.chars().next().unwrap_or('*'),
                    });
                }
            }
        }
    }
    Assembled {
        line: out,
        delimiters,
        relaxed,
        delimits_highlights,
    }
}

fn code_span(code: &str, cell: bool) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in code.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    let pad = code.starts_with('`')
        || code.ends_with('`')
        || (code.starts_with(' ') && code.ends_with(' ') && !code.chars().all(|c| c == ' '));
    let code = if cell {
        code.replace('|', "\\|")
    } else {
        code.to_owned()
    };
    if pad {
        format!("{fence} {code} {fence}")
    } else {
        format!("{fence}{code}{fence}")
    }
}

/// Where a text is in its line.
#[derive(Debug, Clone, Copy, Default)]
struct Edges {
    /// It starts the line, and the line starts a block.
    line_start: bool,
    /// It starts the line.
    first: bool,
    /// It ends the line.
    last: bool,
    /// A highlight's `==` comes right before it.
    eq_before: bool,
    /// A highlight's `==` comes right after it.
    eq_after: bool,
}

/// Text with every character that markdown would read as syntax escaped. Whitespace that
/// starts or ends the line, which markdown would strip, becomes a character reference.
fn escape_text(text: &str, edges: Edges, context: Context) -> String {
    escape(text, edges, context, false).0
}

/// [`escape_text`], but for the characters [`verbatim`] finds when `relax`, which are written
/// as they are; and whether there were any.
fn escape(text: &str, edges: Edges, context: Context, relax: bool) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    let kept = if relax {
        verbatim(&chars, edges, context)
    } else {
        Vec::new()
    };
    let equals = EqualsRuns::of(&chars);
    let mut out = String::with_capacity(text.len());
    for (index, &c) in chars.iter().enumerate() {
        if kept.get(index).copied().unwrap_or(false) {
            out.push(c);
            continue;
        }
        let before = index.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(index + 1).copied();
        let at_edge = (edges.first && index == 0) || (edges.last && index + 1 == chars.len());
        // A carriage return would end the line, and markdown strips whitespace at its edges.
        if c == '\r' || (at_edge && (c == ' ' || c == '\t')) {
            out.push_str(&format!("&#{};", u32::from(c)));
            continue;
        }
        let escape = match c {
            '\\' | '*' | '`' | '[' | ']' | '<' | '~' => true,
            '_' => {
                !(before.is_some_and(char::is_alphanumeric)
                    && after.is_some_and(char::is_alphanumeric))
            }
            '&' => after.is_some_and(|a| a.is_alphanumeric() || a == '#'),
            '|' => context.cell,
            '#' => {
                context.heading
                    && before.is_none_or(char::is_whitespace)
                    && closes_heading(&chars[index..], edges.last)
            }
            '$' => context.dollars == Dollars::Guard,
            '=' => delimits_highlight(&chars, equals.run(index), index, edges),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
    let relaxed = kept.contains(&true);
    if edges.line_start {
        (escape_line_start(&out, edges), relaxed)
    } else {
        (out, relaxed)
    }
}

/// Whether a `#` that starts `rest`, after whitespace in a heading, could close it: it and
/// the `#` after it are followed by nothing but whitespace to the end of the line.
fn closes_heading(rest: &[char], last: bool) -> bool {
    last && rest
        .iter()
        .skip_while(|c| **c == '#')
        .all(|c| c.is_whitespace())
}

/// The runs of `=` in a text: for each index of one, where its run starts and ends, found in
/// one pass over the text, so that telling them costs no more than the text's length.
struct EqualsRuns(Vec<Range<usize>>);

impl EqualsRuns {
    fn of(chars: &[char]) -> Self {
        let mut runs = Vec::new();
        if chars.contains(&'=') {
            runs.resize(chars.len(), 0..0);
            let mut start = 0;
            while start < chars.len() {
                if chars[start] != '=' {
                    start += 1;
                    continue;
                }
                let end = start + chars[start..].iter().take_while(|c| **c == '=').count();
                runs[start..end].fill(start..end);
                start = end;
            }
        }
        Self(runs)
    }

    /// The run of `=` the one at `index` is in.
    fn run(&self, index: usize) -> Range<usize> {
        self.0.get(index).cloned().unwrap_or(index..index + 1)
    }
}

/// Whether the `=` at `index`, in the run of them `run`, must be escaped, so that the only
/// `==` markdown reads as a highlight's delimiter are those written for one. Only a run of
/// exactly two `=` can be one, and not between whitespace: the first of such a run is
/// escaped. A run next to a highlight's delimiter would make a longer run of it, and is
/// escaped whole.
fn delimits_highlight(chars: &[char], run: Range<usize>, index: usize, edges: Edges) -> bool {
    let Range { start, end } = run;
    if (start == 0 && edges.eq_before) || (end == chars.len() && edges.eq_after) {
        return true;
    }
    let between_whitespace = start
        .checked_sub(1)
        .is_some_and(|before| chars[before].is_whitespace())
        && chars.get(end).is_some_and(|c| c.is_whitespace());
    end - start == 2 && index == start && !between_whitespace
}

/// Which characters of a text markdown would read as they are without the escapes
/// [`escape_text`] gives them: math, `$…$` and `$$…$$` where a `$` could delimit math;
/// wikilinks, `[[…]]`; and the brackets of a pair, `[…]`, that neither a link's target nor
/// another pair follows. Each is a guess, which the line it is written in is read back to
/// confirm.
fn verbatim(chars: &[char], edges: Edges, context: Context) -> Vec<bool> {
    let mut kept = vec![false; chars.len()];
    let mut at = 0;
    while at < chars.len() {
        let span = match chars[at] {
            '$' if context.dollars == Dollars::Guard => math(&chars[at..], context),
            '[' if chars.get(at + 1) == Some(&'[') => wikilink(&chars[at..], context),
            '[' => {
                if let Some(close) = bracket_pair(chars, at, edges) {
                    kept[at] = true;
                    kept[close] = true;
                }
                None
            }
            _ => None,
        };
        match span {
            Some(len) => {
                kept[at..at + len].fill(true);
                at += len;
            }
            None => at += 1,
        }
    }
    kept
}

/// The length of the math that starts `rest`, `$…$` or `$$…$$`, as pulldown-cmark's math
/// extension reads it: no other `$` between its delimiters, and the braces between them
/// balanced; for inline math, `$…$`, an opening `$` before something other than whitespace
/// and a closing one after something other than whitespace. Display math, `$$…$$`, may hold
/// whitespace at its edges, line breaks included. Not in a table cell where it holds a `|`.
fn math(rest: &[char], context: Context) -> Option<usize> {
    let display = rest.get(1) == Some(&'$');
    let open = if display { 2 } else { 1 };
    if rest
        .get(open)
        .is_none_or(|c| !display && c.is_ascii_whitespace())
    {
        return None;
    }
    let close = (open..rest.len()).find(|&i| rest[i] == '$')?;
    if display && rest.get(close + 1) != Some(&'$') {
        return None;
    }
    if !display && rest[close - 1].is_ascii_whitespace() {
        return None;
    }
    let content = &rest[open..close];
    let mut depth: i32 = 0;
    let mut escaped = false;
    for &c in content {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            '|' if context.cell => return None,
            _ => {}
        }
    }
    (depth == 0).then_some(close + open)
}

/// The length of the wikilink that starts `rest`, `[[…]]`: what is between its brackets, on
/// one line, with no other `[` before them; a `]` alone may be among it. Not where it holds a
/// `|` in a table cell, nor a `$` where one could delimit math. The text is read up to the
/// first `[` or line break at most, so finding the wikilinks of a text reads each of its
/// characters a bounded number of times.
fn wikilink(rest: &[char], context: Context) -> Option<usize> {
    let mut end = 2;
    loop {
        match rest.get(end)? {
            '[' | '\n' => return None,
            ']' if rest.get(end + 1) == Some(&']') => break,
            _ => end += 1,
        }
    }
    let content = &rest[2..end];
    let fits = !content.is_empty()
        && !content.iter().any(|&c| {
            (context.cell && c == '|') || (context.dollars == Dollars::Guard && c == '$')
        });
    fits.then_some(end + 2)
}

/// The index of the `]` that closes the `[` at `at`, when the two are a pair markdown reads
/// as text: no bracket between them, and neither `(` nor `[` after, nor the end of the text
/// unless the line ends there. At the start of a line, not a task list item's `[ ]` or `[x]`
/// before whitespace, nor a callout's `[!type]`.
fn bracket_pair(chars: &[char], at: usize, edges: Edges) -> Option<usize> {
    let close = (at + 1..chars.len()).find(|&i| matches!(chars[i], '[' | ']'))?;
    if chars[close] != ']' {
        return None;
    }
    match chars.get(close + 1) {
        Some('(' | '[') => return None,
        None if !edges.last => return None,
        _ => {}
    }
    if edges.line_start && at == 0 {
        let inside = &chars[1..close];
        let task = matches!(inside, [' ' | 'x' | 'X'])
            && chars.get(close + 1).is_none_or(|c| c.is_whitespace());
        let callout = inside.first() == Some(&'!')
            && CalloutKind::from_type(&inside[1..].iter().collect::<String>()).is_some();
        if task || callout {
            return None;
        }
    }
    Some(close)
}

/// Escapes what would start a block at the start of a line: a heading, a quote, a list item,
/// a thematic break, a setext underline or a directive.
fn escape_line_start(text: &str, edges: Edges) -> String {
    let first = text.chars().next();
    match first {
        Some('>' | '-' | '+') => return format!("\\{text}"),
        Some('#') => {
            // `#` to `######` before whitespace or the end of the line, not before a word.
            let rest = text.trim_start_matches('#');
            if (rest.is_empty() && edges.last) || rest.starts_with([' ', '\t']) {
                return format!("\\{text}");
            }
        }
        // A line of `=` alone would underline a heading.
        Some('=') if edges.last && text.chars().all(|c| c == '=') => return format!("\\{text}"),
        Some(':') if text.starts_with(":::") => return format!("\\{text}"),
        _ => {}
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(punctuation @ ('.' | ')')) = text[digits..].chars().next()
    {
        return format!("{}\\{punctuation}{}", &text[..digits], &text[digits + 1..]);
    }
    text.to_owned()
}
