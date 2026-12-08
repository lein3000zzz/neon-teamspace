//! A block's content element changed in place to hold another kind of the block: its props
//! and content rewritten only where they differ. What of its text stays keeps its Yjs items,
//! and with them the anchors of comments on it and what is typed in it meanwhile; its colours
//! and the other props given as they are stay as they are.

use std::collections::HashMap;
use std::sync::Arc;

use yrs::types::Delta;
use yrs::types::text::YChange;
use yrs::{
    Any, OffsetKind, Out, ReadTxn, Text, TransactionMut, Xml, XmlElementPrelim, XmlElementRef,
    XmlFragment, XmlOut, XmlTextPrelim, XmlTextRef,
};

use super::{
    HARD_BREAK, MENTION, Node, TABLE_CELL, TABLE_HEADER, TABLE_PARAGRAPH, TABLE_ROW, attributes,
    inline_nodes, marks, marks_of, read_mention, write_kind, write_nodes_at, write_table,
};
use crate::inline::Marks;
use crate::model::{BlockKind, Inline, Mention, TableCellProps, TableContent};

/// Makes the content element of `container`, which holds `from`, hold `to`. A block of
/// another type gets a new content element; one of the same type keeps its element, whose
/// attributes and content change where `to` differs.
pub(crate) fn update_kind(
    txn: &mut TransactionMut<'_>,
    container: &XmlElementRef,
    from: &BlockKind,
    to: &BlockKind,
) {
    let element = match container.first_child() {
        Some(XmlOut::Element(element)) if from.name() == to.name() => element,
        _ => {
            if container.len(txn) > 0 {
                container.remove_range(txn, 0, 1);
            }
            let element = container.insert(txn, 0, XmlElementPrelim::empty(to.name()));
            write_kind(txn, &element, to);
            return;
        }
    };
    set_changed(txn, &element, &attributes(from), attributes(to));
    match (from, to) {
        (BlockKind::CodeBlock { code: before, .. }, BlockKind::CodeBlock { code, .. }) => {
            if before != code {
                update_code(txn, &element, code);
            }
        }
        (
            BlockKind::Table {
                content: before, ..
            },
            BlockKind::Table { content, .. },
        ) => {
            if before != content {
                update_table(txn, &element, before, content);
            }
        }
        _ => {
            if let (Some(before), Some(content)) = (from.inline_content(), to.inline_content())
                && before != content
            {
                update_inline(txn, &element, content);
            }
        }
    }
}

/// Sets the attributes of `to` whose values differ from those of `from`, the same names in
/// the same order.
fn set_changed(
    txn: &mut TransactionMut<'_>,
    element: &XmlElementRef,
    from: &[(&'static str, Any)],
    to: Vec<(&'static str, Any)>,
) {
    for (name, value) in to {
        let same = from
            .iter()
            .any(|(was, before)| *was == name && *before == value);
        if !same {
            element.insert_attribute(txn, name, value);
        }
    }
}

/// The marks of text that markdown shows: its styles but its colours, and its link.
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    link: Option<String>,
}

impl Shown {
    fn of(marks: &Marks) -> Self {
        let marks = marks.clone().normalized();
        Self {
            bold: marks.styles.bold,
            italic: marks.styles.italic,
            underline: marks.styles.underline,
            strike: marks.styles.strike,
            code: marks.styles.code,
            link: marks.link,
        }
    }

    /// The formatting of text with these marks and no colour: each shown mark's value, or
    /// `null` for one it lacks, so text inserted with it takes nothing of its neighbours'.
    fn attributes(&self) -> HashMap<Arc<str>, Any> {
        let own = self.marks();
        let colours = [super::TEXT_COLOR, super::BACKGROUND_COLOR];
        marks()
            .into_iter()
            .filter(|(name, _)| !colours.contains(name))
            .map(|(name, value_of)| (Arc::from(name), value_of(&own).unwrap_or(Any::Null)))
            .collect()
    }

    /// The formatting that turns text with these marks into text with `to`'s, colours left
    /// as they are: each shown mark that differs, set or `null`.
    fn change(&self, to: &Self) -> HashMap<Arc<str>, Any> {
        let (before, after) = (self.attributes(), to.attributes());
        after
            .into_iter()
            .filter(|(name, value)| before.get(name) != Some(value))
            .collect()
    }

    fn marks(&self) -> Marks {
        let mut marks = Marks::default();
        marks.styles.bold = self.bold;
        marks.styles.italic = self.italic;
        marks.styles.underline = self.underline;
        marks.styles.strike = self.strike;
        marks.styles.code = self.code;
        marks.link = self.link.clone();
        marks
    }
}

/// A node of an element's inline content as markdown shows it, by which nodes that stay are
/// told.
#[derive(Debug, PartialEq)]
enum Seen {
    /// Text: its runs of one formatting, none empty, neighbours formatted apart.
    Text(Vec<(String, Shown)>),
    Break,
    Mention(Mention),
    /// Anything else, which never stays.
    Other,
}

impl Seen {
    fn text<'a>(runs: impl IntoIterator<Item = (&'a str, Shown)>) -> Self {
        let mut seen: Vec<(String, Shown)> = Vec::new();
        for (text, shown) in runs {
            if text.is_empty() {
                continue;
            }
            match seen.last_mut() {
                Some((last, was)) if *was == shown => last.push_str(text),
                _ => seen.push((text.to_owned(), shown)),
            }
        }
        Self::Text(seen)
    }

    fn of_node(node: &Node) -> Self {
        match node {
            Node::Text(runs) => Self::text(
                runs.iter()
                    .map(|(text, marks)| (text.as_str(), Shown::of(marks))),
            ),
            Node::Break => Self::Break,
            Node::Mention(mention) => Self::Mention(mention.clone()),
        }
    }

    fn of_child<T: ReadTxn>(txn: &T, child: &XmlOut) -> Self {
        match child {
            XmlOut::Text(text) => match runs_of(txn, text) {
                Some(runs) => Self::text(
                    runs.iter()
                        .map(|(text, marks)| (text.as_str(), Shown::of(marks))),
                ),
                None => Self::Other,
            },
            XmlOut::Element(element) if element.tag().as_ref() == HARD_BREAK => Self::Break,
            XmlOut::Element(element) if element.tag().as_ref() == MENTION => {
                read_mention(txn, element).map_or(Self::Other, Self::Mention)
            }
            _ => Self::Other,
        }
    }
}

/// The runs of a text with their marks; `None` when it holds anything but text.
fn runs_of<T: ReadTxn>(txn: &T, text: &XmlTextRef) -> Option<Vec<(String, Marks)>> {
    text.diff(txn, YChange::identity)
        .into_iter()
        .map(|chunk| match chunk.insert {
            Out::Any(Any::String(value)) => Some((
                value.to_string(),
                chunk
                    .attributes
                    .map(|attributes| marks_of(&attributes))
                    .unwrap_or_default(),
            )),
            _ => None,
        })
        .collect()
}

/// Makes an element's inline content `content`: the nodes it starts and ends with as
/// `content` does stay, and what lies between changes. When that is one text on both sides,
/// it is edited in place, from where they start to differ to where they end alike, and its
/// marks changed where they differ; otherwise its nodes are written anew.
fn update_inline(txn: &mut TransactionMut<'_>, element: &XmlElementRef, content: &[Inline]) {
    let children: Vec<XmlOut> = element.children(txn).collect();
    let old: Vec<Seen> = children
        .iter()
        .map(|child| Seen::of_child(txn, child))
        .collect();
    let nodes = inline_nodes(content);
    let new: Vec<Seen> = nodes.iter().map(Seen::of_node).collect();
    let mut head = 0;
    while head < old.len() && head < new.len() && old[head] == new[head] {
        head += 1;
    }
    let mut tail = 0;
    while tail < old.len() - head
        && tail < new.len() - head
        && old[old.len() - 1 - tail] == new[new.len() - 1 - tail]
    {
        tail += 1;
    }
    let (removed, added) = (old.len() - head - tail, new.len() - head - tail);
    if removed == 0 && added == 0 {
        return;
    }
    if removed == 1
        && added == 1
        && let (XmlOut::Text(text), Node::Text(runs)) = (&children[head], &nodes[head])
        && retext(txn, text, runs)
    {
        return;
    }
    let at = u32::try_from(head).unwrap_or(u32::MAX);
    if removed > 0 {
        element.remove_range(txn, at, u32::try_from(removed).unwrap_or(u32::MAX));
    }
    write_nodes_at(txn, element, at, &nodes[head..head + added]);
}

/// The length of a character in the units the document counts offsets in.
fn unit(c: char, kind: OffsetKind) -> u32 {
    let len = match kind {
        OffsetKind::Bytes => c.len_utf8(),
        OffsetKind::Utf16 => c.len_utf16(),
    };
    // A character is at most four bytes.
    len as u32
}

/// Edits a text into `runs`: what it starts and ends with as `runs` do stays, its marks
/// changed where those differ, and what lies between is replaced, the new text going in
/// before the old goes, as typing would. Refused, changing nothing, when the text holds
/// anything but text.
fn retext(txn: &mut TransactionMut<'_>, text: &XmlTextRef, runs: &[(String, Marks)]) -> bool {
    let Some(before) = runs_of(txn, text) else {
        return false;
    };
    let shown_before: Vec<Shown> = before.iter().map(|(_, marks)| Shown::of(marks)).collect();
    let shown_after: Vec<Shown> = runs.iter().map(|(_, marks)| Shown::of(marks)).collect();
    let chars = |runs: &[(String, Marks)]| -> Vec<(char, usize)> {
        runs.iter()
            .enumerate()
            .flat_map(|(run, (text, _))| text.chars().map(move |c| (c, run)))
            .collect()
    };
    let (old, new) = (chars(&before), chars(runs));
    let mut head = 0;
    while head < old.len() && head < new.len() && old[head].0 == new[head].0 {
        head += 1;
    }
    let mut tail = 0;
    while tail < old.len() - head
        && tail < new.len() - head
        && old[old.len() - 1 - tail].0 == new[new.len() - 1 - tail].0
    {
        tail += 1;
    }
    let kind = txn.doc().offset_kind();
    let mut delta: Vec<Delta<Any>> = Vec::new();
    let keep = |delta: &mut Vec<Delta<Any>>, old: &[(char, usize)], new: &[(char, usize)]| {
        let mut at = 0;
        while at < old.len() {
            let pair = (old[at].1, new[at].1);
            let mut len = 0;
            while at < old.len() && (old[at].1, new[at].1) == pair {
                len += unit(old[at].0, kind);
                at += 1;
            }
            let change = shown_before[pair.0].change(&shown_after[pair.1]);
            delta.push(Delta::Retain(
                len,
                (!change.is_empty()).then(|| Box::new(change)),
            ));
        }
    };
    keep(&mut delta, &old[..head], &new[..head]);
    let mut at = head;
    while at < new.len() - tail {
        let run = new[at].1;
        let mut inserted = String::new();
        while at < new.len() - tail && new[at].1 == run {
            inserted.push(new[at].0);
            at += 1;
        }
        delta.push(Delta::Inserted(
            Any::from(inserted),
            Some(Box::new(shown_after[run].attributes())),
        ));
    }
    let deleted: u32 = old[head..old.len() - tail]
        .iter()
        .map(|(c, _)| unit(*c, kind))
        .sum();
    if deleted > 0 {
        delta.push(Delta::Deleted(deleted));
    }
    keep(
        &mut delta,
        &old[old.len() - tail..],
        &new[new.len() - tail..],
    );
    while matches!(delta.last(), Some(Delta::Retain(_, None))) {
        delta.pop();
    }
    if !delta.is_empty() {
        text.apply_delta(txn, delta);
    }
    true
}

/// Makes a code block's text `code`: edited in place when it is one text, else written anew.
fn update_code(txn: &mut TransactionMut<'_>, element: &XmlElementRef, code: &str) {
    let children: Vec<XmlOut> = element.children(txn).collect();
    match children.as_slice() {
        [] => {
            if !code.is_empty() {
                element.push_back(txn, XmlTextPrelim::new(code));
            }
        }
        [XmlOut::Text(_)] if code.is_empty() => element.remove_range(txn, 0, 1),
        [XmlOut::Text(text)] if retext(txn, text, &[(code.to_owned(), Marks::default())]) => {}
        _ => {
            element.remove_range(txn, 0, element.len(txn));
            if !code.is_empty() {
                element.push_back(txn, XmlTextPrelim::new(code));
            }
        }
    }
}

/// Makes a table's rows `to`'s: cell by cell when it has as many rows and cells in each,
/// each cell keeping what of it stays, else written anew.
fn update_table(
    txn: &mut TransactionMut<'_>,
    table: &XmlElementRef,
    from: &TableContent,
    to: &TableContent,
) {
    let elements = |parent: &XmlElementRef, tags: &[&str]| -> Vec<XmlElementRef> {
        parent
            .children(txn)
            .filter_map(|child| match child {
                XmlOut::Element(element) if tags.contains(&element.tag().as_ref()) => Some(element),
                _ => None,
            })
            .collect()
    };
    let rows = elements(table, &[TABLE_ROW]);
    let cells: Vec<Vec<XmlElementRef>> = rows
        .iter()
        .map(|row| elements(row, &[TABLE_CELL, TABLE_HEADER]))
        .collect();
    let same_shape = rows.len() == table.len(txn) as usize
        && cells.len() == from.rows.len()
        && cells.len() == to.rows.len()
        && cells
            .iter()
            .zip(&from.rows)
            .zip(&to.rows)
            .all(|((row, from), to)| row.len() == from.cells.len() && row.len() == to.cells.len())
        && from.column_widths == to.column_widths
        && from.header_rows == to.header_rows
        && from.header_cols == to.header_cols;
    if !same_shape {
        table.remove_range(txn, 0, table.len(txn));
        write_table(txn, table, to);
        return;
    }
    for ((row, from), to) in cells.iter().zip(&from.rows).zip(&to.rows) {
        for ((cell, from), to) in row.iter().zip(&from.cells).zip(&to.cells) {
            if from.props != to.props {
                set_changed(
                    txn,
                    cell,
                    &cell_attributes(&from.props),
                    cell_attributes(&to.props),
                );
            }
            if from.content != to.content {
                match cell.first_child() {
                    Some(XmlOut::Element(paragraph))
                        if paragraph.tag().as_ref() == TABLE_PARAGRAPH =>
                    {
                        update_inline(txn, &paragraph, &to.content);
                    }
                    _ => {
                        cell.remove_range(txn, 0, cell.len(txn));
                        let paragraph =
                            cell.push_back(txn, XmlElementPrelim::empty(TABLE_PARAGRAPH));
                        update_inline(txn, &paragraph, &to.content);
                    }
                }
            }
        }
    }
}

/// The attributes of a cell that its props say, as writing a table writes them.
fn cell_attributes(props: &TableCellProps) -> Vec<(&'static str, Any)> {
    vec![
        ("textColor", props.text_color.as_str().into()),
        ("backgroundColor", props.background_color.as_str().into()),
        ("textAlignment", props.text_alignment.as_str().into()),
        ("colspan", i64::from(props.colspan).into()),
        ("rowspan", i64::from(props.rowspan).into()),
    ]
}

#[cfg(test)]
mod tests {
    use yrs::{Doc, GetString as _, IndexedSequence as _, Transact as _};

    use super::*;
    use crate::ids::SequentialIds;
    use crate::markdown::from_markdown;
    use crate::model::{Block, Document, StyledText, Styles};
    use crate::ydoc::{fragment, read_doc, replace};

    /// A page of one block, and its container.
    fn page(block: Block) -> (Doc, XmlElementRef) {
        let doc = Doc::with_client_id(1);
        let fragment = fragment(&doc);
        replace(
            &mut doc.transact_mut(),
            &fragment,
            &Document::new(vec![block]),
            &mut SequentialIds::new("block"),
        );
        let container = {
            let txn = doc.transact();
            let Some(XmlOut::Element(group)) = fragment.first_child() else {
                panic!("a group");
            };
            let Some(XmlOut::Element(container)) = group.children(&txn).next() else {
                panic!("a block");
            };
            container
        };
        (doc, container)
    }

    /// The first block of markdown, or an empty paragraph for none.
    fn block(markdown: &str) -> Block {
        from_markdown(markdown)
            .blocks
            .into_iter()
            .next()
            .unwrap_or_else(|| Block::paragraph(""))
    }

    /// The page's only block once `from` is updated to `to`.
    fn updated(from: &Block, to: &Block) -> Block {
        let (doc, container) = page(from.clone());
        update_kind(&mut doc.transact_mut(), &container, &from.kind, &to.kind);
        read_doc(&doc).expect("reads").blocks.remove(0)
    }

    #[test]
    fn text_changes_where_it_differs() {
        for (from, to) in [
            ("A plain sentence.", "A plain, longer sentence."),
            ("Bold **words** here", "Bold **words** there"),
            ("Make this bold", "Make **this** bold"),
            ("Drop **the bold**", "Drop the bold"),
            (
                "A [link](https://a.example) here",
                "A [link](https://b.example) here",
            ),
            ("Line one\\\nline two", "Line one\\\nline 2"),
            ("Ask @[Ada](user:u1) now", "Ask @[Ada](user:u1) later"),
            ("Ask @[Ada](user:u1) now", "Ask now"),
            ("Joined", "Split\\\nin two"),
            ("Émoji 🎉 here", "Émoji 🎉🎉 here"),
            ("", "Typed into an empty one"),
            ("Emptied", ""),
        ] {
            let (from, to) = (block(&format!("{from}\n")), block(&format!("{to}\n")));
            assert_eq!(updated(&from, &to).kind, to.kind, "{to:?}");
        }
    }

    #[test]
    fn props_and_type_change_too() {
        for (from, to) in [
            ("# Title", "### Title"),
            ("- [ ] Task", "- [x] Task"),
            ("Paragraph", "# Paragraph"),
            ("```rust\nfn a() {}\n```", "```rust\nfn b() {}\n```"),
            ("```rust\nfn a() {}\n```", "```go\nfn a() {}\n```"),
            ("```\ncode\n```", "```\n```"),
            (
                "| a | b |\n|---|---|\n| 1 | 2 |",
                "| a | b |\n|---|---|\n| 1 | 3 |",
            ),
            (
                "| a | b |\n|---|---|\n| 1 | 2 |",
                "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |",
            ),
            (
                "| a | b |\n|---|---|\n| 1 | 2 |",
                "| a | b |\n|:-:|---|\n| 1 | 2 |",
            ),
            (
                "![a](https://a.example/a.png)",
                "![b](https://a.example/b.png)",
            ),
            (":::database d1", ":::database d1 view=v1"),
        ] {
            let (from, to) = (block(&format!("{from}\n")), block(&format!("{to}\n")));
            assert_eq!(updated(&from, &to).kind, to.kind, "{to:?}");
        }
    }

    #[test]
    fn colours_stay_where_the_text_does() {
        let colored = |text: &str| Block {
            id: None,
            kind: BlockKind::Paragraph {
                props: crate::model::TextProps {
                    background_color: "yellow".into(),
                    ..crate::model::TextProps::default()
                },
                content: vec![
                    Inline::Text(StyledText {
                        text: "Red words".into(),
                        styles: Styles {
                            text_color: Some("red".into()),
                            ..Styles::default()
                        },
                    }),
                    Inline::Text(StyledText {
                        text: text.into(),
                        styles: Styles::default(),
                    }),
                ],
            },
            children: Vec::new(),
        };
        let from = colored(" and more");
        // What the client sends: the same block as markdown shows it, its end edited.
        let edited = block("Red words and much more\n");
        let to_kind = match (&from.kind, &edited.kind) {
            (BlockKind::Paragraph { props, .. }, BlockKind::Paragraph { content, .. }) => {
                BlockKind::Paragraph {
                    props: props.clone(),
                    content: content.clone(),
                }
            }
            _ => unreachable!(),
        };
        let (doc, container) = page(from.clone());
        update_kind(&mut doc.transact_mut(), &container, &from.kind, &to_kind);
        let read = read_doc(&doc).expect("reads").blocks.remove(0);
        assert_eq!(read.kind, colored(" and much more").kind);
    }

    #[test]
    fn text_kept_keeps_its_items() {
        // A sticky index in the text the edit keeps still points into it after.
        let from = block("Keep this, change that\n");
        let to = block("Keep this, change it\n");
        let (doc, container) = page(from.clone());
        let anchor = {
            let txn = doc.transact();
            let Some(XmlOut::Element(content)) = container.first_child() else {
                panic!("content");
            };
            let Some(XmlOut::Text(text)) = content.first_child() else {
                panic!("text");
            };
            text.sticky_index(&txn, 5, yrs::Assoc::After)
                .expect("an index")
        };
        update_kind(&mut doc.transact_mut(), &container, &from.kind, &to.kind);
        let txn = doc.transact();
        let offset = anchor.get_offset(&txn).expect("still there");
        assert_eq!(offset.index, 5);
        let Some(XmlOut::Element(content)) = container.first_child() else {
            panic!("content");
        };
        let Some(XmlOut::Text(text)) = content.first_child() else {
            panic!("text");
        };
        assert_eq!(text.get_string(&txn), "Keep this, change it");
    }

    #[test]
    fn nothing_changes_when_nothing_differs() {
        let from = block("**Same** as it was\n");
        let (doc, container) = page(from.clone());
        let before = doc.transact().state_vector();
        update_kind(&mut doc.transact_mut(), &container, &from.kind, &from.kind);
        let update = doc.transact().encode_state_as_update_v1(&before);
        assert_eq!(update, yrs::Update::EMPTY_V1);
    }
}
