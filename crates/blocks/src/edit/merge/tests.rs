//! The merge against the faults a copy of a page meets: each case of the fault-injection
//! list, the BlockNote fixtures, and random edits on both sides.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use yrs::updates::decoder::Decode as _;
use yrs::{Doc, Transact as _, Update};

use super::super::{Applied, Edit, EditError, apply};
use super::{ConflictKind, Merge};
use crate::ids::SequentialIds;
use crate::markdown::{to_markdown, to_markdown_with_ids, try_from_markdown_with_ids};
use crate::model::{
    Block, BlockKind, Document, ImageProps, Inline, NumberedListItemProps, StyledText, Styles,
    TextProps,
};
use crate::ydoc::{Deadline, fragment, read_doc, replace};

/// A page in a live document, its blocks given ids `block-1` and on.
struct Page {
    doc: Doc,
    /// The ids of the blocks others add meanwhile: `page-1` and on.
    added: std::cell::RefCell<SequentialIds>,
    /// The ids of the blocks merges add: `merged-1` and on.
    merged: std::cell::RefCell<SequentialIds>,
}

impl Page {
    fn new(markdown: &str) -> Self {
        Self::of(&try_from_markdown_with_ids(markdown).expect("reads").blocks)
    }

    fn of(blocks: &[Block]) -> Self {
        Self::named(blocks, "block")
    }

    /// A page whose blocks' ids start with `prefix`.
    fn named(blocks: &[Block], prefix: &str) -> Self {
        let doc = Doc::with_client_id(1);
        let fragment = fragment(&doc);
        replace(
            &mut doc.transact_mut(),
            &fragment,
            &Document::new(blocks.to_vec()),
            &mut SequentialIds::new(prefix),
        );
        Self::from(doc)
    }

    fn from(doc: Doc) -> Self {
        Self {
            doc,
            added: std::cell::RefCell::new(SequentialIds::new("page")),
            merged: std::cell::RefCell::new(SequentialIds::new("merged")),
        }
    }

    fn read(&self) -> Document {
        read_doc(&self.doc).expect("the page reads")
    }

    /// What reading the page gives: its markdown with ids.
    fn base(&self) -> String {
        to_markdown_with_ids(&self.read())
    }

    fn markdown(&self) -> String {
        to_markdown(&self.read())
    }

    fn ids(&self) -> Vec<String> {
        self.read()
            .walk()
            .filter_map(|block| block.id.clone())
            .collect()
    }

    /// The id of the first block whose markdown holds `text`.
    fn id_of(&self, text: &str) -> String {
        self.read()
            .walk()
            .find(|block| super::own_markdown(&block.kind).contains(text))
            .and_then(|block| block.id.clone())
            .unwrap_or_else(|| panic!("no block holds {text:?}"))
    }

    fn block(&self, id: &str) -> Block {
        self.read()
            .walk()
            .find(|block| block.id.as_deref() == Some(id))
            .cloned()
            .unwrap_or_else(|| panic!("no block {id}"))
    }

    /// A change someone else makes meanwhile.
    fn change(&self, edit: &Edit) {
        self.try_change(edit).expect("changed");
    }

    fn try_change(&self, edit: &Edit) -> Result<Applied, EditError> {
        let fragment = fragment(&self.doc);
        apply(
            &mut self.doc.transact_mut(),
            &fragment,
            edit,
            &mut *self.added.borrow_mut(),
            usize::MAX,
            Deadline::NONE,
        )
    }

    fn retype(&self, find: &str, replace: &str) {
        self.change(&Edit::FindReplace {
            find: find.to_owned(),
            replace: replace.to_owned(),
            all: false,
        });
    }

    fn try_merge(&self, base: &str, copy: &str) -> Result<Applied, EditError> {
        self.merge_update(base, copy, false)
            .map(|(applied, _)| applied)
    }

    /// Merges, and gives the update the merge made. `related` says the base is the page's.
    fn merge_update(
        &self,
        base: &str,
        copy: &str,
        related: bool,
    ) -> Result<(Applied, Vec<u8>), EditError> {
        let merge = Merge {
            base: try_from_markdown_with_ids(base).expect("base").blocks,
            blocks: try_from_markdown_with_ids(copy).expect("copy").blocks,
            related,
        };
        let fragment = fragment(&self.doc);
        let mut txn = self.doc.transact_mut();
        let applied = apply(
            &mut txn,
            &fragment,
            &Edit::Merge(merge),
            &mut *self.merged.borrow_mut(),
            usize::MAX,
            Deadline::NONE,
        )?;
        Ok((applied, txn.encode_update_v1()))
    }

    fn merge(&self, base: &str, copy: &str) -> Applied {
        self.try_merge(base, copy).expect("merged")
    }

    /// Merges, and says whether the document changed at all.
    fn merge_changes(&self, base: &str, copy: &str) -> (Applied, bool) {
        let (applied, update) = self.merge_update(base, copy, false).expect("merged");
        (applied, update != Update::EMPTY_V1)
    }

    fn unique_ids(&self) {
        let ids = self.ids();
        let unique: HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "ids are unique: {ids:?}");
    }
}

/// Markdown without its lines naming blocks, as a copy kept in a file has it.
fn strip(markdown: &str) -> String {
    markdown
        .lines()
        .filter(|line| {
            !line
                .trim_start_matches(|c: char| c == '>' || c.is_whitespace())
                .starts_with("<!-- block ")
        })
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Runs a case twice: with the copy keeping its id lines, and without them.
fn with_and_without_ids(copy: &str, case: impl Fn(&str)) {
    case(copy);
    case(&strip(copy));
}

const PLAN: &str = "# Plan\n\nFirst paragraph.\n\nSecond paragraph.\n\nThird paragraph.\n";

#[test]
fn the_copy_as_read_changes_nothing() {
    let page = Page::new(PLAN);
    let base = page.base();
    with_and_without_ids(&base, |copy| {
        let (applied, changed) = page.merge_changes(&base, copy);
        assert!(!changed, "{copy}");
        assert_eq!(applied, Applied::default());
    });
}

#[test]
fn formatting_alone_is_no_change() {
    let page = Page::new("- One __bold__ item\n- Two _it_\n\n  - Nested\n\nText\n");
    let base = page.base();
    let copy = "* One **bold** item\n* Two *it*\n\n\t* Nested\n\nText   \n";
    let (applied, changed) = page.merge_changes(&base, copy);
    assert!(!changed);
    assert_eq!(applied, Applied::default());
}

#[test]
fn an_edit_the_page_did_not_make_applies_in_place() {
    with_and_without_ids(&Page::new(PLAN).base(), |base| {
        let page = Page::new(PLAN);
        let id = page.id_of("Second");
        let copy = base.replace("Second paragraph.", "Second paragraph, edited.");
        let applied = page.merge(&page.base(), &copy);
        assert_eq!(applied.changed, std::slice::from_ref(&id));
        assert!(applied.added.is_empty() && applied.removed == 0);
        assert!(applied.conflicts.is_empty());
        assert_eq!(page.id_of("edited"), id, "it keeps its id");
    });
}

#[test]
fn edits_of_different_blocks_both_apply() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.retype("First paragraph.", "First, typed in the page.");
    let copy = strip(&base.replace("Third paragraph.", "Third, edited in the copy."));
    let applied = page.merge(&base, &copy);
    assert!(applied.conflicts.is_empty());
    assert_eq!(
        page.markdown(),
        "# Plan\n\nFirst, typed in the page.\n\nSecond paragraph.\n\nThird, edited in the copy.\n"
    );
}

#[test]
fn the_same_edit_on_both_sides_counts_once() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.retype("Second paragraph.", "Second, the same.");
    let copy = strip(&base.replace("Second paragraph.", "Second, the same."));
    let (applied, changed) = page.merge_changes(&base, &copy);
    assert!(!changed);
    assert_eq!(applied, Applied::default());
}

#[test]
fn a_block_both_changed_apart_keeps_the_page_s_with_the_copy_s_after_it() {
    with_and_without_ids(&Page::new(PLAN).base(), |base| {
        let page = Page::new(PLAN);
        let id = page.id_of("Second");
        page.retype("Second paragraph.", "Second, as the page has it.");
        let copy = base.replace("Second paragraph.", "Second, as the copy has it.");
        let applied = page.merge(&Page::new(PLAN).base(), &copy);
        assert_eq!(
            page.markdown(),
            "# Plan\n\nFirst paragraph.\n\nSecond, as the page has it.\n\nSecond, as the copy has \
             it.\n\nThird paragraph.\n"
        );
        let [conflict] = applied.conflicts.as_slice() else {
            panic!("one conflict: {applied:?}");
        };
        assert_eq!(conflict.kind, ConflictKind::Changed);
        assert_eq!(conflict.block_id, id);
        assert_eq!(
            conflict.copy_id.as_deref(),
            Some(page.id_of("copy").as_str())
        );
        assert!(conflict.text);
        assert_eq!(applied.added, [page.id_of("copy")]);
    });
}

#[test]
fn a_block_the_copy_deleted_and_the_page_changed_stays() {
    let page = Page::new(PLAN);
    let base = page.base();
    let id = page.id_of("Second");
    page.retype("Second paragraph.", "Second, changed in the page.");
    let copy = strip(&base).replace("Second paragraph.\n\n", "");
    let applied = page.merge(&base, &copy);
    assert!(page.markdown().contains("Second, changed in the page."));
    assert_eq!(applied.removed, 0);
    let [conflict] = applied.conflicts.as_slice() else {
        panic!("one conflict: {applied:?}");
    };
    assert_eq!(
        (
            conflict.kind,
            conflict.block_id.as_str(),
            conflict.copy_id.as_deref()
        ),
        (ConflictKind::DeletedInCopy, id.as_str(), None)
    );
}

#[test]
fn a_block_the_page_deleted_and_the_copy_changed_comes_back() {
    let page = Page::new(PLAN);
    let base = page.base();
    let id = page.id_of("Second");
    page.change(&Edit::ReplaceRange {
        from: id.clone(),
        to: id.clone(),
        blocks: Vec::new(),
    });
    let copy = strip(&base.replace("Second paragraph.", "Second, changed in the copy."));
    let applied = page.merge(&base, &copy);
    assert_eq!(
        page.markdown(),
        "# Plan\n\nFirst paragraph.\n\nSecond, changed in the copy.\n\nThird paragraph.\n"
    );
    let [conflict] = applied.conflicts.as_slice() else {
        panic!("one conflict: {applied:?}");
    };
    assert_eq!(conflict.kind, ConflictKind::DeletedInPage);
    assert_eq!(conflict.block_id, page.id_of("changed in the copy"));

    // Unchanged, the page's delete stands.
    let page = Page::new(PLAN);
    let base = page.base();
    let id = page.id_of("Second");
    page.change(&Edit::ReplaceRange {
        from: id.clone(),
        to: id,
        blocks: Vec::new(),
    });
    let (applied, changed) = page.merge_changes(&base, &strip(&base));
    assert!(!changed);
    assert!(applied.conflicts.is_empty());
}

#[test]
fn a_block_the_copy_deleted_goes() {
    with_and_without_ids(&Page::new(PLAN).base(), |base| {
        let page = Page::new(PLAN);
        let id = page.id_of("Second");
        let mut lines: Vec<&str> = base.lines().collect();
        let at = lines
            .iter()
            .position(|line| *line == "Second paragraph.")
            .expect("there");
        // The block's line, and its id line before it when there is one.
        let from = if at > 0 && lines[at - 1].starts_with("<!--") {
            at - 1
        } else {
            at
        };
        lines.drain(from..=at);
        let copy = lines.join("\n");
        let applied = page.merge(&Page::new(PLAN).base(), &copy);
        assert_eq!(applied.removed_ids, [id]);
        assert_eq!(
            page.markdown(),
            "# Plan\n\nFirst paragraph.\n\nThird paragraph.\n"
        );
    });
}

#[test]
fn both_adding_at_one_place_keeps_both_the_page_s_first() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.change(&Edit::InsertAfter {
        block_id: page.id_of("First"),
        blocks: try_from_markdown_with_ids("Added in the page.\n")
            .expect("reads")
            .blocks,
    });
    let copy = strip(&base).replace(
        "First paragraph.\n",
        "First paragraph.\n\nAdded in the copy.\n",
    );
    let applied = page.merge(&base, &copy);
    assert!(applied.conflicts.is_empty());
    assert_eq!(
        page.markdown(),
        "# Plan\n\nFirst paragraph.\n\nAdded in the page.\n\nAdded in the copy.\n\nSecond \
         paragraph.\n\nThird paragraph.\n"
    );
    assert_eq!(applied.added, [page.id_of("in the copy")]);
}

#[test]
fn a_block_both_added_alike_at_one_place_counts_once() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.change(&Edit::InsertAfter {
        block_id: page.id_of("First"),
        blocks: try_from_markdown_with_ids("- [ ] Both added this\n")
            .expect("reads")
            .blocks,
    });
    let copy = strip(&base).replace(
        "First paragraph.\n",
        "First paragraph.\n\n- [ ] Both added this\n",
    );
    let (applied, changed) = page.merge_changes(&base, &copy);
    assert!(!changed);
    assert!(applied.added.is_empty());
}

#[test]
fn merging_the_same_copy_again_changes_nothing() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.retype("First paragraph.", "First, in the page.");
    page.retype("Third paragraph.", "Third, in the page.");
    let copy = strip(&base)
        .replace("# Plan", "# The plan")
        .replace(
            "Second paragraph.",
            "Second paragraph.\n\n- A new item\n  - Under it",
        )
        .replace("Third paragraph.", "Third, in the copy.");
    let first = page.merge(&base, &copy);
    assert_eq!(first.conflicts.len(), 1);
    let after = page.markdown();
    // As when the answer was lost and the copy is sent again.
    let (again, changed) = page.merge_changes(&base, &copy);
    assert!(!changed, "{}", page.markdown());
    assert!(again.conflicts.is_empty(), "{again:?}");
    assert_eq!(page.markdown(), after);
}

#[test]
fn a_copy_holding_the_merge_s_result_merges_again_as_no_change() {
    // As when the copy took the merge's markdown but not its new base, and is sent again
    // with the old one.
    let page = Page::new(PLAN);
    let base = page.base();
    page.retype(
        "Third paragraph.",
        "Third, rewritten in the page at much greater length than the copy's small edit.",
    );
    let first = page.merge(
        &base,
        &strip(&base).replace("Third paragraph.", "Third paragraph!"),
    );
    assert_eq!(first.conflicts.len(), 1, "{first:?}");
    let after = page.markdown();
    for copy in [page.base(), strip(&page.base())] {
        let (again, changed) = page.merge_changes(&base, &copy);
        assert!(!changed, "{}", page.markdown());
        assert_eq!(again, Applied::default());
        assert_eq!(page.markdown(), after);
    }
}

#[test]
fn a_typo_fixed_deep_in_a_list_changes_that_item_alone() {
    let outline =
        "- Top\n  - Middle\n    - Deep, with a tpyo\n    - Beside it\n  - Other\n- Next\n";
    with_and_without_ids(&Page::new(outline).base(), |copy| {
        let page = Page::new(outline);
        let ids = page.ids();
        let copy = copy.replace("tpyo", "typo");
        let (applied, _) = page.merge_changes(&page.base(), &copy);
        assert_eq!(applied.changed, [page.id_of("typo")]);
        assert_eq!(page.ids(), ids, "every block keeps its id");
        assert_eq!(page.markdown(), outline.replace("tpyo", "typo"));
    });
}

#[test]
fn indenting_and_outdenting_list_items_moves_them_with_their_ids() {
    let list = "- One\n- Two\n  - Under two\n- Three\n";
    let page = Page::new(list);
    let base = page.base();
    let (two, under) = (page.id_of("Two"), page.id_of("Under two"));
    let copy = "- One\n  - Two\n- Under two\n- Three\n";
    let applied = page.merge(&base, copy);
    assert_eq!(page.markdown(), copy);
    assert_eq!(page.id_of("Two"), two);
    assert_eq!(page.id_of("Under two"), under);
    assert!(applied.moved.contains(&two) && applied.moved.contains(&under));
    page.unique_ids();
}

#[test]
fn a_moved_subtree_keeps_its_ids_and_colours() {
    let list = "- Alpha\n  - Alpha's child\n- Beta\n- Gamma\n";
    let page = Page::new(list);
    // A colour markdown does not show.
    let alpha = page.id_of("Alpha");
    let mut blocks = page.read().blocks;
    if let BlockKind::BulletListItem { props, .. } = &mut blocks[0].kind {
        props.background_color = "blue".into();
    }
    let page = Page::of(&blocks);
    let base = page.base();
    let ids: HashSet<String> = page.ids().into_iter().collect();
    let copy = "- Beta\n- Gamma\n- Alpha\n  - Alpha's child\n";
    page.merge(&base, copy);
    assert_eq!(page.markdown(), copy);
    assert_eq!(page.ids().into_iter().collect::<HashSet<_>>(), ids);
    let BlockKind::BulletListItem { props, .. } = page.block(&alpha).kind else {
        panic!("a bullet");
    };
    assert_eq!(props.background_color, "blue");
}

#[test]
fn a_moved_block_the_page_moved_too_stays_where_the_page_has_it() {
    let page = Page::new("One\n\nTwo\n\nThree\n");
    let base = page.base();
    let three = page.id_of("Three");
    // The page moves Three first.
    let mut blocks = page.read().blocks;
    let moved = blocks.remove(2);
    blocks.insert(0, moved);
    page.change(&Edit::Restore { blocks });
    // The copy moves it between One and Two.
    page.merge(&base, "One\n\nThree\n\nTwo\n");
    assert_eq!(page.markdown(), "Three\n\nOne\n\nTwo\n");
    assert_eq!(page.id_of("Three"), three);
}

#[test]
fn tables_change_cell_by_cell() {
    let table = "| Name | Count |\n| --- | --- |\n| Apples | 3 |\n| Pears | 4 |\n";
    let page = Page::new(table);
    let id = page.id_of("Apples");
    let base = page.base();
    page.merge(&base, &strip(&base).replace("| 3 |", "| 5 |"));
    assert_eq!(page.markdown(), table.replace("| 3 |", "| 5 |"));
    assert_eq!(page.id_of("Apples"), id);
    // A row added.
    let base = page.base();
    page.merge(&base, &format!("{}| Plums | 1 |\n", strip(&base)));
    assert!(page.markdown().contains("| Plums | 1 |"));
    assert_eq!(page.id_of("Apples"), id);
}

#[test]
fn code_checklists_and_mentions_edit_in_place() {
    let markdown = "```rust\nfn main() {}\n```\n\n- [ ] A task\n- [ ] Another\n\nAsk \
                    @[Ada](user:u1) about it\n";
    let page = Page::new(markdown);
    let ids = page.ids();
    let base = page.base();
    let copy = strip(&base)
        .replace("fn main() {}", "fn main() {\n    run();\n}")
        .replace("- [ ] A task", "- [x] A task")
        .replace("about it", "about it today");
    let applied = page.merge(&base, &copy);
    assert_eq!(applied.changed.len(), 3, "{applied:?}");
    assert_eq!(page.ids(), ids);
    assert_eq!(
        page.markdown(),
        to_markdown(&try_from_markdown_with_ids(&copy).expect("reads"))
    );
}

#[test]
fn empty_spacer_paragraphs_are_left_alone() {
    let page = Page::of(&[
        Block::paragraph("Before"),
        Block::paragraph(""),
        Block::paragraph(""),
        Block::paragraph("After"),
        Block::paragraph(""),
    ]);
    let base = page.base();
    let ids = page.ids();
    // A copy kept without ids has no empty paragraphs at all.
    let copy = "Before\n\nAfter, edited\n";
    page.merge(&base, copy);
    assert_eq!(page.ids(), ids);
    let blocks = page.read().blocks;
    assert_eq!(blocks.len(), 5);
    assert_eq!(page.markdown(), "Before\n\nAfter, edited\n");
}

#[test]
fn blocks_nested_under_a_paragraph_stay_nested() {
    let page = Page::of(&[
        Block::paragraph("Parent").with_children(vec![
            Block::paragraph("First child"),
            Block::paragraph("Second child"),
        ]),
        Block::paragraph("After"),
    ]);
    let base = page.base();
    let copy = "Parent\n\nFirst child, edited\n\nBetween the children\n\nSecond child\n\nAfter\n\nAt the end\n";
    page.merge(&base, copy);
    let blocks = page.read().blocks;
    let texts = |blocks: &[Block]| -> Vec<String> {
        blocks
            .iter()
            .map(|block| Document::new(vec![Block::new(block.kind.clone())]).plain_text())
            .collect()
    };
    assert_eq!(texts(&blocks), ["Parent", "After", "At the end"]);
    assert_eq!(
        texts(&blocks[0].children),
        [
            "First child, edited",
            "Between the children",
            "Second child"
        ]
    );
}

#[test]
fn colours_stay_on_an_edited_block() {
    let colored = Block::new(BlockKind::Paragraph {
        props: TextProps {
            text_color: "red".into(),
            ..TextProps::default()
        },
        content: vec![
            Inline::Text(StyledText {
                text: "Highlighted".into(),
                styles: Styles {
                    background_color: Some("yellow".into()),
                    ..Styles::default()
                },
            }),
            Inline::Text(StyledText {
                text: " and plain".into(),
                styles: Styles::default(),
            }),
        ],
    });
    let page = Page::of(&[colored]);
    let base = page.base();
    page.merge(&base, "Highlighted and plain, edited\n");
    let BlockKind::Paragraph { props, content } = page.read().blocks.remove(0).kind else {
        panic!("a paragraph");
    };
    assert_eq!(props.text_color, "red");
    let Inline::Text(first) = &content[0] else {
        panic!("text");
    };
    assert_eq!(
        (
            first.text.as_str(),
            first.styles.background_color.as_deref()
        ),
        ("Highlighted", Some("yellow"))
    );
}

#[test]
fn what_markdown_does_not_show_stays_on_an_edited_block() {
    // An image resized in the page, whose caption the copy changes.
    let page = Page::of(&[Block::new(BlockKind::Image {
        props: ImageProps {
            name: "Diagram".into(),
            url: "https://example.com/diagram.png".into(),
            caption: "The old caption".into(),
            preview_width: Some(300.0),
            ..ImageProps::default()
        },
    })]);
    let base = page.base();
    let applied = page.merge(
        &base,
        &strip(&base).replace("The old caption", "A new caption"),
    );
    assert_eq!(applied.changed.len(), 1, "{applied:?}");
    let BlockKind::Image { props } = page.read().blocks.remove(0).kind else {
        panic!("an image");
    };
    assert_eq!(
        (props.caption.as_str(), props.preview_width),
        ("A new caption", Some(300.0))
    );

    // A numbered list that starts again at 1 right after another, whose first item the copy
    // edits.
    let item = |text: &str, start| {
        Block::new(BlockKind::NumberedListItem {
            props: NumberedListItemProps {
                start,
                ..NumberedListItemProps::default()
            },
            content: vec![Inline::Text(StyledText {
                text: text.into(),
                styles: Styles::default(),
            })],
        })
    };
    let page = Page::of(&[
        item("Alpha", None),
        item("Beta", None),
        item("Gamma", Some(1)),
    ]);
    let base = page.base();
    page.merge(&base, &strip(&base).replace("Gamma", "Gamma, edited"));
    let BlockKind::NumberedListItem { props, .. } = page.read().blocks.remove(2).kind else {
        panic!("a numbered item");
    };
    assert_eq!(props.start, Some(1));
    assert!(page.markdown().contains("Gamma, edited"));
}

#[test]
fn a_comment_anchored_in_an_edited_block_stays_on_its_text() {
    let page = Page::new("Keep this sentence, and change its end.\n");
    let base = page.base();
    let id = page.id_of("Keep");
    // An inline comment over "this sentence": where its range starts and ends.
    let (start, end) = {
        let fragment = fragment(&page.doc);
        let txn = page.doc.transact();
        use yrs::{IndexedSequence as _, XmlFragment as _, XmlOut};
        let Some(XmlOut::Element(group)) = fragment.first_child() else {
            panic!("a group");
        };
        let Some(XmlOut::Element(container)) = group.first_child() else {
            panic!("a block");
        };
        let Some(XmlOut::Element(content)) = container.first_child() else {
            panic!("its content");
        };
        let Some(XmlOut::Text(text)) = content.first_child() else {
            panic!("its text");
        };
        (
            text.sticky_index(&txn, 5, yrs::Assoc::After)
                .expect("a start"),
            text.sticky_index(&txn, 18, yrs::Assoc::After)
                .expect("an end"),
        )
    };
    page.merge(&base, "Keep this sentence, and change its ending here.\n");
    let txn = page.doc.transact();
    let (from, to) = (
        start.get_offset(&txn).expect("there").index,
        end.get_offset(&txn).expect("there").index,
    );
    assert_eq!(
        (from, to),
        (5, 18),
        "the range still covers \"this sentence\""
    );
    drop(txn);
    assert_eq!(page.id_of("ending"), id);
}

#[test]
fn a_base_from_another_page_is_refused() {
    let page = Page::new(PLAN);
    let other = Page::named(
        &try_from_markdown_with_ids("Something else entirely\n\n- with a list\n")
            .expect("reads")
            .blocks,
        "other",
    );
    let base = other.base();
    let before = page.markdown();
    assert_eq!(
        page.try_merge(&base, &format!("{base}\nMore\n")),
        Err(EditError::Unrelated)
    );
    assert_eq!(page.markdown(), before);
    // A base that shares text is taken: it is this page's, read without ids.
    assert!(
        page.try_merge(&strip(&page.base()), &strip(&page.base()))
            .is_ok()
    );
    // So is one without blocks.
    assert!(page.try_merge("", "New\n").is_ok());
}

#[test]
fn a_base_sharing_only_blocks_without_text_is_refused() {
    let page = Page::new("# Plan\n\n---\n\n- [ ] \n\nFirst paragraph.\n");
    let other = Page::named(
        &try_from_markdown_with_ids("Something else\n\n---\n\n- [ ] \n")
            .expect("reads")
            .blocks,
        "other",
    );
    let base = other.base();
    let before = page.markdown();
    assert_eq!(
        page.try_merge(&base, &format!("{base}\nMore\n")),
        Err(EditError::Unrelated)
    );
    assert_eq!(page.markdown(), before);
}

#[test]
fn a_base_known_to_be_the_page_s_merges_whatever_the_page_holds_now() {
    let page = Page::new(PLAN);
    let base = page.base();
    page.change(&Edit::ReplaceBody {
        blocks: try_from_markdown_with_ids("Everything new\n")
            .expect("reads")
            .blocks,
    });
    assert_eq!(
        page.try_merge(&base, &strip(&base)),
        Err(EditError::Unrelated)
    );
    let merge = Merge {
        base: try_from_markdown_with_ids(&base).expect("base").blocks,
        blocks: try_from_markdown_with_ids(&base.replace("Second paragraph.", "Second, kept"))
            .expect("copy")
            .blocks,
        related: true,
    };
    let fragment = fragment(&page.doc);
    let applied = apply(
        &mut page.doc.transact_mut(),
        &fragment,
        &Edit::Merge(merge),
        &mut SequentialIds::new("merged"),
        usize::MAX,
        Deadline::NONE,
    )
    .expect("merged");
    assert!(page.markdown().contains("Everything new"));
    assert!(page.markdown().contains("Second, kept"));
    assert_eq!(applied.conflicts.len(), 1);
    assert_eq!(applied.conflicts[0].kind, ConflictKind::DeletedInPage);
}

#[test]
fn a_base_of_an_older_version_merges() {
    let page = Page::new(PLAN);
    let old = page.base();
    // The page moves on: a block replaced, which gives it a new id, and one added.
    page.change(&Edit::ReplaceRange {
        from: page.id_of("First"),
        to: page.id_of("First"),
        blocks: try_from_markdown_with_ids("First, rewritten.\n")
            .expect("reads")
            .blocks,
    });
    page.change(&Edit::Append {
        blocks: try_from_markdown_with_ids("Appended.\n")
            .expect("reads")
            .blocks,
    });
    let copy = strip(&old).replace("Third paragraph.", "Third, from the old copy.");
    let applied = page.merge(&old, &copy);
    assert!(applied.conflicts.is_empty(), "{applied:?}");
    assert_eq!(
        page.markdown(),
        "# Plan\n\nFirst, rewritten.\n\nSecond paragraph.\n\nThird, from the old \
         copy.\n\nAppended.\n"
    );
}

#[test]
fn a_huge_page_merges() {
    let markdown: String = (0..5_000)
        .map(|n| {
            if n % 10 == 0 {
                format!("## Section {n}\n\n")
            } else {
                format!("- Item {n} of the list\n\n")
            }
        })
        .collect();
    let page = Page::new(&markdown);
    let base = page.base();
    let copy = strip(&base)
        .replace("Item 1234 of", "Item 1234, edited, of")
        .replace("## Section 2000\n", "## Section 2000\n\nA new paragraph\n")
        .replace("- Item 4999 of the list\n", "");
    let started = std::time::Instant::now();
    let applied = page.merge(&base, &copy);
    assert!(started.elapsed().as_secs() < 30);
    assert_eq!(applied.changed.len(), 1);
    assert_eq!(applied.added.len(), 1);
    assert_eq!(applied.removed, 1);
    // A copy holding every block in the other order moves them all.
    let mut parts: Vec<&str> = copy.split("\n\n").collect();
    parts.reverse();
    let reversed = parts.join("\n\n");
    let base = page.base();
    page.merge(&base, &reversed);
    page.unique_ids();
    assert_eq!(page.ids().len(), 5_000);
}

#[test]
fn blocks_that_do_not_read_stay() {
    use yrs::{Xml as _, XmlElementPrelim, XmlFragment as _, XmlOut};

    let page = Page::new(PLAN);
    // A block of a type the schema does not know, as a later editor might write.
    {
        let fragment = fragment(&page.doc);
        let mut txn = page.doc.transact_mut();
        let Some(XmlOut::Element(group)) = fragment.first_child() else {
            panic!("a group");
        };
        let container = group.insert(&mut txn, 2, XmlElementPrelim::empty("blockContainer"));
        container.insert_attribute(&mut txn, "id", "unknown");
        container.push_back(&mut txn, XmlElementPrelim::empty("callout"));
    }
    let lenient = |page: &Page| {
        let fragment = fragment(&page.doc);
        let txn = page.doc.transact();
        crate::ydoc::read_lenient(&txn, &fragment)
    };
    let base = to_markdown_with_ids(&lenient(&page).document);
    let copy = strip(&base)
        .replace("Second paragraph.\n\n", "")
        .replace("Third", "3rd");
    page.merge(&base, &copy);
    let read = lenient(&page);
    assert_eq!(
        read.dropped, 1,
        "the block that does not read is still there"
    );
    assert_eq!(
        to_markdown(&read.document),
        "# Plan\n\nFirst paragraph.\n\n3rd paragraph.\n"
    );
}

#[test]
fn a_block_holding_one_that_does_not_read_keeps_its_children_when_its_type_changes() {
    use yrs::{Xml as _, XmlElementPrelim, XmlFragment as _, XmlOut};

    let page = Page::of(&[
        Block::paragraph("Parent").with_children(vec![
            Block::paragraph("Child").with_children(vec![Block::paragraph("Grandchild")]),
        ]),
        Block::paragraph("After"),
    ]);
    let child = page.id_of("Child");
    // Under the child, beside the grandchild, a block of a type the schema does not know.
    {
        let fragment = fragment(&page.doc);
        let mut txn = page.doc.transact_mut();
        let element = |out: Option<XmlOut>| match out {
            Some(XmlOut::Element(element)) => element,
            _ => panic!("an element"),
        };
        let top = element(fragment.first_child());
        let parent = element(top.first_child());
        let child = element(element(parent.get(&txn, 1)).first_child());
        let under_child = element(child.get(&txn, 1));
        let container = under_child.insert(&mut txn, 1, XmlElementPrelim::empty("blockContainer"));
        container.insert_attribute(&mut txn, "id", "unknown");
        container.push_back(&mut txn, XmlElementPrelim::empty("callout"));
    }
    let lenient = |page: &Page| {
        let fragment = fragment(&page.doc);
        let txn = page.doc.transact();
        crate::ydoc::read_lenient(&txn, &fragment)
    };
    let base = to_markdown_with_ids(&lenient(&page).document);
    // The copy makes the paragraph a list item, which holds the blocks after it.
    page.merge(&base, &strip(&base).replace("Parent", "- Parent"));
    let read = lenient(&page);
    assert_eq!(
        read.dropped, 1,
        "the block that does not read is still there"
    );
    let ids: Vec<String> = read
        .document
        .walk()
        .filter_map(|block| block.id.clone())
        .collect();
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "ids are unique: {ids:?}");
    let parent = &read.document.blocks[0];
    assert!(matches!(parent.kind, BlockKind::BulletListItem { .. }));
    assert_eq!(parent.children[0].id.as_deref(), Some(child.as_str()));
}

/// The BlockNote fixtures: what BlockNote wrote, read as a page.
fn fixtures() -> Vec<(String, Doc)> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/blocknote");
    let mut found: Vec<(String, Doc)> = fs::read_dir(&directory)
        .expect("the fixtures")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?.strip_suffix(".yjs")?.to_owned();
            let update = fs::read(&path).ok()?;
            let doc = Doc::new();
            doc.transact_mut()
                .apply_update(Update::decode_v1(&update).ok()?)
                .ok()?;
            Some((name, doc))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!found.is_empty());
    found
}

#[test]
fn blocknote_s_pages_merge_their_own_markdown_as_no_change() {
    for (name, doc) in fixtures() {
        let page = Page::from(doc);
        let base = page.base();
        for copy in [base.clone(), strip(&base)] {
            let (applied, changed) = page.merge_changes(&base, &copy);
            assert!(!changed, "{name}: {applied:?}");
        }
    }
}

#[test]
fn blocknote_s_pages_take_edits_and_keep_the_rest() {
    for (name, doc) in fixtures() {
        let page = Page::from(doc);
        let before = page.read();
        let base = page.base();
        // The copy adds a paragraph at the end, and edits the first text it finds.
        let copy = format!("{}\nAdded at the end of {name}\n", strip(&base));
        page.merge(&base, &copy);
        let after = page.read();
        let ids = |document: &Document| -> Vec<String> {
            document
                .walk()
                .filter_map(|block| block.id.clone())
                .collect()
        };
        let (before_ids, after_ids) = (ids(&before), ids(&after));
        assert!(
            before_ids.iter().all(|id| after_ids.contains(id)),
            "{name}: every block stays"
        );
        assert!(
            to_markdown(&after).contains(&format!("Added at the end of {name}")),
            "{name}"
        );
        page.unique_ids();
        // Every block but the new one as it was, props and all.
        let kept: Vec<&Block> = after
            .walk()
            .filter(|block| before_ids.contains(block.id.as_ref().expect("an id")))
            .collect();
        let was: Vec<&Block> = before.walk().collect();
        for (kept, was) in kept.iter().zip(&was) {
            assert_eq!(kept.kind, was.kind, "{name}");
        }
    }
}

// Random edits on both sides.

/// How many random cases each random test runs.
const SEEDS: u64 = 1_000;

/// A small deterministic generator, so a failing case can be run again by its seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A random page's blocks, as markdown: headings, paragraphs, nested lists, checklists,
/// quotes and code.
fn random_page(random: &mut Random) -> String {
    let mut markdown = String::new();
    for n in 0..(5 + random.below(20)) {
        let block = match random.below(9) {
            0 => format!("## Heading b{n}\n"),
            1 => format!("- Item b{n}\n  - Under b{n}\n    - Deeper b{n}\n"),
            2 => format!("- [ ] Task b{n}\n"),
            3 => format!("> Quoted b{n}\n"),
            4 => format!("```\ncode b{n}\n```\n"),
            5 => format!("| Cell b{n} | Other b{n} |\n| --- | --- |\n| Row b{n} | More b{n} |\n"),
            6 => format!("1. First b{n}\n2. Second b{n}\n"),
            _ => format!("Paragraph b{n}.\n"),
        };
        markdown.push_str(&block);
        markdown.push('\n');
    }
    markdown
}

/// Every token of the form `<letter><digits>` that tags a piece of text the random edits
/// wrote: `b` for the base, `s` for the page, `c` for the copy.
fn tokens(markdown: &str, tag: char) -> HashSet<String> {
    markdown
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| {
            word.len() > 1 && word.starts_with(tag) && word[1..].chars().all(|c| c.is_ascii_digit())
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn random_edits_on_both_sides_lose_nothing_and_merge_again_as_no_change() {
    for seed in 1..=SEEDS {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let page = Page::new(&random_page(&mut random));
        let base = page.base();

        // The page: texts edited, blocks added and deleted.
        let mut deleted_in_page = HashSet::new();
        for n in 0..random.below(4) {
            let ids = page.ids();
            let id = ids[random.below(ids.len())].clone();
            match random.below(4) {
                3 => {
                    // The page moves a block at the top elsewhere.
                    let mut blocks = page.read().blocks;
                    let from = random.below(blocks.len());
                    let block = blocks.remove(from);
                    let to = random.below(blocks.len() + 1);
                    blocks.insert(to, block);
                    page.change(&Edit::Restore { blocks });
                }
                0 => {
                    let block = page.block(&id);
                    let Some(text) = block
                        .kind
                        .inline_content()
                        .map(Inline::plain_text)
                        .filter(|text| !text.is_empty())
                    else {
                        continue;
                    };
                    let _ = page.try_change(&Edit::FindReplace {
                        find: text.clone(),
                        replace: format!("{text} s{n}"),
                        all: false,
                    });
                }
                1 => page.change(&Edit::InsertAfter {
                    block_id: id,
                    blocks: vec![Block::paragraph(format!("Added s{n}"))],
                }),
                _ => {
                    let edited = page.block(&id);
                    if tokens(&super::own_markdown(&edited.kind), 's').is_empty() {
                        let subtree = Document::new(vec![edited]);
                        deleted_in_page.extend(subtree.walk().filter_map(|block| block.id.clone()));
                        page.change(&Edit::ReplaceRange {
                            from: id.clone(),
                            to: id,
                            blocks: Vec::new(),
                        });
                    }
                }
            }
        }
        let page_markdown = page.markdown();

        // The copy: lines edited, added, deleted and moved, with or without its id lines.
        let kept = if random.below(2) == 0 {
            base.clone()
        } else {
            strip(&base)
        };
        let mut lines: Vec<String> = kept.lines().map(str::to_owned).collect();
        for n in 0..(1 + random.below(5)) {
            let at = random.below(lines.len());
            match random.below(4) {
                0 if !lines[at].trim().is_empty() && !lines[at].starts_with("```") => {
                    lines[at] = format!("{} c{n}", lines[at]);
                }
                1 => lines.insert(at, format!("\nAdded c{n}\n")),
                2 if !lines[at].starts_with("```") => {
                    lines.remove(at);
                }
                _ => {
                    let line = lines.remove(at);
                    let to = random.below(lines.len() + 1);
                    lines.insert(to, line);
                }
            }
        }
        let copy = lines.join("\n");
        let Ok(copy_blocks) = try_from_markdown_with_ids(&copy) else {
            continue;
        };
        let copy_markdown = to_markdown(&copy_blocks);

        if let Err(error) = page.try_merge(&base, &copy) {
            panic!(
                "seed {seed}: {error}\nbase:\n{base}\npage:\n{}\ncopy:\n{copy}",
                page.base()
            );
        }
        let merged = page.markdown();
        page.unique_ids();
        // Nothing either side wrote is lost.
        for token in tokens(&page_markdown, 's') {
            assert!(
                merged.contains(&token),
                "seed {seed}: the page's {token} is lost"
            );
        }
        for token in tokens(&copy_markdown, 'c') {
            assert!(
                merged.contains(&token),
                "seed {seed}: the copy's {token} is lost"
            );
        }
        // A block of the base goes only when the page deleted it, or the copy did: by its
        // id, for a copy whose ids name its blocks, else by what it holds.
        let ids: HashSet<String> = page.ids().into_iter().collect();
        let base_document = try_from_markdown_with_ids(&base).expect("reads");
        let named = copy_blocks.walk().any(|block| block.id.is_some());
        let copy_blocks: HashSet<String> = copy_blocks
            .walk()
            .filter(|block| !super::is_empty_paragraph(block))
            .map(|block| {
                if named {
                    block.id.clone().unwrap_or_default()
                } else {
                    super::own_markdown(&block.kind)
                }
            })
            .collect();
        for block in base_document.walk() {
            let id = block.id.clone().expect("an id");
            if ids.contains(&id) || deleted_in_page.contains(&id) {
                continue;
            }
            let own = if named {
                id.clone()
            } else {
                super::own_markdown(&block.kind)
            };
            assert!(
                !copy_blocks.contains(&own),
                "seed {seed}: {id} went though nobody deleted it\nbase:\n{base}\npage:\n{page_markdown}\ncopy:\n{copy}\nmerged:\n{merged}"
            );
        }
        // Merging the same copy again changes nothing.
        // The copy may have left nothing of the base: the page's history then tells it is
        // the page's.
        let first_base = page.base();
        let (again, update) = page.merge_update(&base, &copy, true).expect("merged");
        let changed = update != Update::EMPTY_V1;
        assert!(
            !changed,
            "seed {seed}: {again:?}\nbase:\n{base}\npage:\n{page_markdown}\ncopy:\n{copy}\nafter one:\n{first_base}\nafter two:\n{}",
            page.base()
        );
        assert!(
            again
                .conflicts
                .iter()
                .all(|conflict| conflict.kind == ConflictKind::DeletedInCopy),
            "seed {seed}: {again:?}"
        );
        // So does the copy once it took the merge's markdown, sent with the old base, while
        // what its blocks hold tells them apart.
        let mut held = HashSet::new();
        let apart = page
            .read()
            .walk()
            .filter(|block| !super::is_empty_paragraph(block))
            .all(|block| held.insert(super::own_markdown(&block.kind)));
        if apart {
            let (again, update) = page.merge_update(&base, &merged, true).expect("merged");
            assert!(
                update == Update::EMPTY_V1 && again.conflicts.is_empty(),
                "seed {seed}: {again:?}\nbase:\n{base}\npage:\n{page_markdown}\ncopy:\n{copy}\nafter one:\n{first_base}\nafter two:\n{}",
                page.base()
            );
        }
        // The result reads strictly.
        assert!(read_doc(&page.doc).is_ok());
    }
}

#[test]
fn with_no_change_in_the_page_the_result_is_the_copy() {
    for seed in 1..=SEEDS {
        let mut random = Random(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
        let page = Page::new(&random_page(&mut random));
        let base = page.base();
        let mut lines: Vec<String> = strip(&base).lines().map(str::to_owned).collect();
        for n in 0..(1 + random.below(6)) {
            let at = random.below(lines.len());
            match random.below(3) {
                0 if !lines[at].trim().is_empty() && !lines[at].starts_with("```") => {
                    lines[at] = format!("{} c{n}", lines[at]);
                }
                1 => lines.insert(at, format!("\nAdded c{n}\n")),
                _ => {
                    let line = lines.remove(at);
                    let to = random.below(lines.len() + 1);
                    lines.insert(to, line);
                }
            }
        }
        let copy = lines.join("\n");
        let Ok(expected) = try_from_markdown_with_ids(&copy) else {
            continue;
        };
        page.merge(&base, &copy);
        assert_eq!(
            page.markdown(),
            to_markdown(&expected),
            "seed {seed}:\n{copy}"
        );
        page.unique_ids();
    }
}

#[test]
fn reading_markdown_with_ids_names_its_blocks() {
    let page =
        Page::new("# Title\n\n- One\n  - Two\n\n> Quote\n\n```\n<!-- block not-one -->\n```\n");
    let document = try_from_markdown_with_ids(&page.base()).expect("reads");
    assert_eq!(document, page.read());
    // Lines that no longer pair with the blocks name none.
    let moved = page.base().replacen("<!-- block block-1 -->\n", "", 1);
    let document = try_from_markdown_with_ids(&moved).expect("reads");
    assert!(document.walk().all(|block| block.id.is_none()));
    // An id named twice names its first block alone.
    let twice = page.base().replace("block-2 ", "block-1 ");
    let document = try_from_markdown_with_ids(&twice).expect("reads");
    let ids: Vec<Option<String>> = document.walk().map(|block| block.id.clone()).collect();
    assert_eq!(ids[0].as_deref(), Some("block-1"));
    assert_eq!(ids[1], None);
}
