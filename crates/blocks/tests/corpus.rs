//! The markdown round-trip corpus in `tests/corpus`, which `manifest.json` lists:
//!
//! - each case's `markdown` is in the dialect's own form: reading it and writing what was
//!   read gives it back exactly, with block ids and without;
//! - its `input`, when it has one, is markdown written another way that reads as the same
//!   blocks, and so writes as `markdown`;
//! - what it reads as goes into a Yjs document and comes back the same; `tests/blocknote.rs`
//!   writes it to `fixtures/rust-out`, where `tools/blocknote-fixtures` checks that BlockNote
//!   loads it;
//! - together the cases hold every block type and every style markdown keeps.
//!
//! The files are plain markdown and the manifest plain JSON, so another project, such as a
//! client that converts the dialect itself, can copy the directory and run the same checks.

#[path = "support/corpus.rs"]
mod corpus;

use std::collections::BTreeSet;
use std::fs;

use neon_blocks::markdown::{MARKDOWN_DIALECT, from_markdown, to_markdown, to_markdown_with_ids};
use neon_blocks::{
    Block, BlockKind, Document, HIGHLIGHT_COLOR, Inline, SequentialIds, fragment, read_doc, replace,
};
use yrs::{Doc, Transact};

fn without_ids(mut document: Document) -> Document {
    fn strip(blocks: &mut [Block]) {
        for block in blocks {
            block.id = None;
            strip(&mut block.children);
        }
    }
    strip(&mut document.blocks);
    document
}

#[test]
fn the_corpus_is_in_this_dialect_and_lists_every_file() {
    let manifest = corpus::manifest();
    assert_eq!(manifest.dialect, MARKDOWN_DIALECT);
    let mut listed = BTreeSet::new();
    for case in &manifest.cases {
        assert!(!case.about.is_empty(), "{}: say what it covers", case.name);
        assert!(listed.insert(case.markdown.clone()), "{}", case.markdown);
        if let Some(input) = &case.input {
            assert!(listed.insert(input.clone()), "{input}");
        }
    }
    let present: BTreeSet<String> = fs::read_dir(corpus::directory())
        .expect("the corpus")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("UTF-8")
        })
        .filter(|name| name.ends_with(".md") && name != "README.md")
        .collect();
    assert_eq!(present, listed);
}

#[test]
fn markdown_in_the_dialects_form_comes_back_exactly() {
    for case in corpus::manifest().cases {
        let markdown = corpus::read(&case.markdown);
        let read = from_markdown(&markdown);
        assert_eq!(to_markdown(&read), markdown, "{}", case.name);

        // With ids, as the API gives it, it reads as the same blocks.
        let mut named = read.clone();
        named.fill_ids(&mut SequentialIds::new("corpus"));
        let with_ids = to_markdown_with_ids(&named);
        assert_eq!(from_markdown(&with_ids), read, "{}: with ids", case.name);
    }
}

#[test]
fn other_markdown_comes_back_in_the_dialects_form() {
    for case in corpus::manifest().cases {
        let Some(input) = &case.input else {
            continue;
        };
        let read = from_markdown(&corpus::read(input));
        assert_eq!(
            to_markdown(&read),
            corpus::read(&case.markdown),
            "{}",
            case.name
        );
    }
}

#[test]
fn the_corpus_comes_back_from_yrs_exactly() {
    for case in corpus::manifest().cases {
        let mut document = from_markdown(&corpus::read(&case.markdown));
        document.fill_ids(&mut SequentialIds::new("corpus"));
        let doc = Doc::with_client_id(1);
        {
            let fragment = fragment(&doc);
            let mut txn = doc.transact_mut();
            replace(
                &mut txn,
                &fragment,
                &document,
                &mut SequentialIds::new("new"),
            );
        }
        assert_eq!(read_doc(&doc).expect("reads"), document, "{}", case.name);
        assert_eq!(
            to_markdown(&without_ids(document)),
            corpus::read(&case.markdown),
            "{}",
            case.name
        );
    }
}

#[test]
fn the_corpus_holds_every_block_type_and_every_style_markdown_keeps() {
    let mut types = BTreeSet::new();
    let mut styles = BTreeSet::new();
    for case in corpus::manifest().cases {
        let document = from_markdown(&corpus::read(&case.markdown));
        for block in document.walk() {
            types.insert(block.kind.name());
            let mut content: Vec<&Inline> = block
                .kind
                .inline_content()
                .unwrap_or_default()
                .iter()
                .collect();
            if let BlockKind::Table { content: table, .. } = &block.kind {
                content.extend(
                    table
                        .rows
                        .iter()
                        .flat_map(|row| &row.cells)
                        .flat_map(|cell| &cell.content),
                );
            }
            for run in content {
                let texts = match run {
                    Inline::Text(text) => vec![text],
                    Inline::Link(link) => {
                        styles.insert("link");
                        link.content.iter().collect()
                    }
                    Inline::Mention(_) => {
                        styles.insert("mention");
                        Vec::new()
                    }
                };
                for text in texts {
                    let s = &text.styles;
                    for (on, style) in [
                        (s.bold, "bold"),
                        (s.italic, "italic"),
                        (s.underline, "underline"),
                        (s.strike, "strike"),
                        (s.code, "code"),
                        (
                            s.background_color.as_deref() == Some(HIGHLIGHT_COLOR),
                            "highlight",
                        ),
                    ] {
                        if on {
                            styles.insert(style);
                        }
                    }
                }
            }
        }
    }
    let all_types = BTreeSet::from([
        "paragraph",
        "heading",
        "bulletListItem",
        "numberedListItem",
        "checkListItem",
        "toggleListItem",
        "quote",
        "codeBlock",
        "divider",
        "table",
        "image",
        "video",
        "audio",
        "file",
        "database",
        "callout",
        "embed",
    ]);
    let all_styles = BTreeSet::from([
        "bold",
        "italic",
        "underline",
        "strike",
        "code",
        "highlight",
        "link",
        "mention",
    ]);
    assert_eq!(types, all_types);
    assert_eq!(styles, all_styles);
}
