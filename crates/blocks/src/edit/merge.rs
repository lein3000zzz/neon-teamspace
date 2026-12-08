//! Merging a copy of a page back into it: [`Edit::Merge`](super::Edit::Merge).
//!
//! A copy is the page's markdown as it was read once, its **base**, then edited elsewhere,
//! in a file or by a program, while the page went on changing. The merge finds what the
//! copy changed since its base and makes those changes to the page as it is now, keeping
//! what changed in the page meanwhile: a three-way merge, block by block.
//!
//! **Which blocks are which.** The three are compared as markdown shows them: each block by
//! its own markdown, without the blocks under it, a block whose children markdown writes
//! after it, such as a paragraph's, followed by them. The base's blocks are the page's by
//! their ids, which its lines naming blocks give. The copy's are the base's by id when it
//! kept those lines, else by what they hold: a longest common sequence of the two, then
//! blocks the copy holds the same elsewhere, which it moved, then, between the blocks that
//! pair, blocks of the same type or alike, which it edited. A block the copy holds as the
//! page changed one, as when it took the markdown a merge left, is that one, wherever it is,
//! when no other block of the page or the copy holds the same. A block the copy holds that
//! the base does not is one it added; one the base holds that the copy does not, one it
//! deleted. Formatting markdown writes another way, such as `*` bullets or `__bold__`, is the
//! same markdown once read, so it is no change.
//!
//! **What applies.** Each change of the copy's to a block the page left alone applies: text
//! edited in place, keeping the block's id, its colours and whatever markdown does not show,
//! and its text's items where the text stays, so comments on it stay anchored; blocks added
//! after the block the copy has them after, beside or under what is there; blocks deleted;
//! blocks moved, which are written anew where they go, with their ids and colours. A change
//! both made alike counts once: the same edit, or a block added the same at the same place,
//! as when a copy is merged again. Empty paragraphs, which markdown shows by their id lines
//! alone, are never added or deleted.
//!
//! **Conflicts.** A block the copy and the page both changed, each another way, stays as the
//! page has it, with the copy's version written right after it, and after the blocks
//! markdown writes after it: a [`ConflictKind::Changed`]. A block the copy deleted that the
//! page changed stays: [`ConflictKind::DeletedInCopy`]. A block the page deleted that the
//! copy changed comes back as the copy has it, where the copy has it:
//! [`ConflictKind::DeletedInPage`]. Each is told, for whoever merges to flag it. When both
//! moved a block, it stays where the page has it.
//!
//! **A base that is not the page's.** Merged into the wrong page, a base would delete and
//! place blocks at random. One none of whose blocks is in the page, and that shares no text
//! with it, is refused with [`EditError::Unrelated`], unless the caller knows it is the
//! page's, as when its blocks are in the page's history. Blocks without text, such as a
//! divider, are no text shared.
//!
//! **Writing.** The merge works out the blocks the page is to hold, then makes the page hold
//! them level by level, as restoring a version does: a block that stays where it is keeps its
//! Yjs element, changed in place where it differs; the page's other blocks go, and the new
//! ones and those moved are written. Blocks that do not read, and the blocks holding them,
//! are left where they are.

use std::collections::{HashMap, HashSet, VecDeque};
use std::iter;

use yrs::branch::BranchID;
use yrs::{
    ReadTxn, TransactionMut, XmlElementPrelim, XmlElementRef, XmlFragment as _, XmlFragmentRef,
    XmlOut,
};

use super::{
    Applied, EditError, Placed, branch, children_of, common, containers, group_or_new, id_of,
    make_placed, tidy, top_group,
};
use crate::ids::IdSource;
use crate::markdown::{holds_children, to_markdown};
use crate::model::{Block, BlockKind, Document, Inline, TableContent};
use crate::ydoc::{
    BLOCK_GROUP, Deadline, TooFar, read_kind, update_kind, write_blocks_at, write_blocks_first,
};

/// A copy of a page to merge into it, as [the module docs](self) set out.
#[derive(Debug, Clone, PartialEq)]
pub struct Merge {
    /// The page's blocks as the copy was made from them, with their ids.
    pub base: Vec<Block>,
    /// The copy's blocks now. Those with an id the base has are those blocks.
    pub blocks: Vec<Block>,
    /// The base is known to be the page's, though none of its blocks is in the page now nor
    /// any of its text: the page's history holds them.
    pub related: bool,
}

/// How the page and the copy changed a block apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    /// Both changed it, each another way: the page's stays, the copy's right after it.
    Changed,
    /// The copy deleted it and the page changed it: it stays.
    DeletedInCopy,
    /// The page deleted it and the copy changed it: the copy's version is back.
    DeletedInPage,
}

impl ConflictKind {
    /// Its name, as the API gives it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::DeletedInCopy => "deleted_in_copy",
            Self::DeletedInPage => "deleted_in_page",
        }
    }
}

/// A block the page and the copy changed apart, as the merge left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub kind: ConflictKind,
    /// The block to flag: the page's own, which stays, or for
    /// [`ConflictKind::DeletedInPage`] the copy's version, back.
    pub block_id: String,
    /// For [`ConflictKind::Changed`], the copy's version, written right after it.
    pub copy_id: Option<String>,
    /// Whether the block holds text, which a thread of comments may be anchored to.
    pub text: bool,
}

/// The most cells the pairing of the edited blocks between two that stay weighs; past them,
/// blocks of the same type pair in order.
const MAX_GAP: usize = 40_000;

/// The most characters from each end of two blocks' markdown their likeness compares.
const MAX_LIKENESS: usize = 4_096;

pub(super) fn merge(
    txn: &mut TransactionMut<'_>,
    fragment: &XmlFragmentRef,
    merge: &Merge,
    ids: &mut dyn IdSource,
    deadline: Deadline,
) -> Result<Applied, EditError> {
    let group = top_group(fragment)?;
    let live = Live::scan(txn, group.as_ref());
    let base = Side::of(&merge.base);
    let copy = Side::of(&merge.blocks);
    if !merge.related && unrelated(&base, &live) {
        return Err(EditError::Unrelated);
    }
    let mut plan = Plan::new(&base, &copy, &live);
    plan.place_copy();
    plan.delete();
    plan.edit();
    plan.tree.settle_chains();
    plan.copy_conflicts();
    let nests = plan.tree.renest(ROOT);
    let target = plan.tree.blocks(&nests, ids);
    let applied = plan.applied(&nests);
    match group {
        None => {
            if !target.is_empty() {
                let group = group_or_new(txn, fragment)?;
                write_blocks_first(txn, &group, &target, ids);
            }
        }
        Some(group) => {
            reconcile_group(txn, &group, &target, &live, ids, deadline)?;
            tidy(txn, &group, ids);
        }
    }
    Ok(applied)
}

/// A block's own markdown: as markdown writes it alone, without the blocks under it.
fn own_markdown(kind: &BlockKind) -> String {
    to_markdown(&Document::new(vec![Block::new(kind.clone())]))
}

fn is_empty_paragraph(block: &Block) -> bool {
    block.children.is_empty()
        && matches!(&block.kind, BlockKind::Paragraph { content, .. } if content.is_empty())
}

/// Whether a block holds text: a thread of comments anchored to a block needs some.
fn has_text(kind: &BlockKind) -> bool {
    let inline = |content: &[Inline]| {
        content.iter().any(|node| match node {
            Inline::Text(run) => run.text.chars().any(|c| c != '\n'),
            Inline::Link(link) => link
                .content
                .iter()
                .any(|run| run.text.chars().any(|c| c != '\n')),
            Inline::Mention(_) => false,
        })
    };
    match kind {
        BlockKind::CodeBlock { code, .. } => !code.is_empty(),
        BlockKind::Table { content, .. } => content
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .any(|cell| inline(&cell.content)),
        kind => kind.inline_content().is_some_and(inline),
    }
}

// The base and the copy.

/// The blocks of markdown, base or copy, parents before their children, as markdown nests
/// them.
struct Side<'a> {
    nodes: Vec<SideNode<'a>>,
    roots: Vec<usize>,
}

struct SideNode<'a> {
    block: &'a Block,
    key: String,
    /// How many characters `key` has.
    length: usize,
    parent: Option<usize>,
    children: Vec<usize>,
    empty: bool,
}

impl<'a> Side<'a> {
    fn of(blocks: &'a [Block]) -> Self {
        let mut side = Self {
            nodes: Vec::new(),
            roots: Vec::new(),
        };
        side.add(blocks, None);
        side
    }

    fn add(&mut self, blocks: &'a [Block], parent: Option<usize>) {
        for block in blocks {
            let index = self.nodes.len();
            let key = own_markdown(&block.kind);
            self.nodes.push(SideNode {
                block,
                length: key.chars().count(),
                key,
                parent,
                children: Vec::new(),
                empty: is_empty_paragraph(block),
            });
            match parent {
                Some(parent) => self.nodes[parent].children.push(index),
                None => self.roots.push(index),
            }
            self.add(&block.children, Some(index));
        }
    }

    fn siblings(&self, parent: Option<usize>) -> &[usize] {
        parent.map_or(&self.roots, |parent| &self.nodes[parent].children)
    }

    fn id(&self, index: usize) -> Option<&'a str> {
        self.nodes[index].block.id.as_deref()
    }
}

// The page.

/// The page's blocks that read, as markdown shows them: parents before their children,
/// each holding the blocks markdown nests in it, and each followed by those it writes after
/// it, which name it in their chains.
#[derive(Default)]
struct Live {
    nodes: Vec<LiveNode>,
    roots: Vec<usize>,
    by_id: HashMap<String, usize>,
    /// Every id of the page's blocks, those that do not read included.
    ids: HashSet<String>,
}

struct LiveNode {
    id: String,
    branch: BranchID,
    kind: BlockKind,
    key: String,
    holds: bool,
    parent: Option<usize>,
    children: Vec<usize>,
    /// The blocks, before it among its siblings as markdown shows them, it is under, the
    /// outermost first.
    chain: Vec<usize>,
    /// The block it is under in the page.
    real_parent: Option<usize>,
    /// A block that does not read is under it: it never moves or goes.
    pinned: bool,
}

impl Live {
    fn scan<T: ReadTxn>(txn: &T, group: Option<&XmlElementRef>) -> Self {
        let mut live = Self::default();
        if let Some(group) = group {
            live.group(txn, group, None, &[], None);
        }
        live
    }

    /// Reads the blocks of a group, and says whether any under it did not read.
    fn group<T: ReadTxn>(
        &mut self,
        txn: &T,
        group: &XmlElementRef,
        parent: Option<usize>,
        chain: &[usize],
        real_parent: Option<usize>,
    ) -> bool {
        let mut unread = false;
        for (_, container) in containers(txn, group) {
            let id = id_of(txn, &container);
            if let Some(id) = &id {
                self.ids.insert(id.clone());
            }
            let kind = match container.first_child() {
                Some(XmlOut::Element(content)) => read_kind(txn, &content).ok(),
                _ => None,
            };
            let (Some(id), Some(kind)) = (id, kind) else {
                unread = true;
                continue;
            };
            if self.by_id.contains_key(&id) {
                unread = true;
                continue;
            }
            let nested = children_of(txn, &container);
            let holds = holds(txn, &kind, nested.as_ref());
            let index = self.nodes.len();
            self.nodes.push(LiveNode {
                id: id.clone(),
                branch: branch(&container),
                key: own_markdown(&kind),
                kind,
                holds,
                parent,
                children: Vec::new(),
                chain: chain.to_vec(),
                real_parent,
                pinned: false,
            });
            self.by_id.insert(id, index);
            match parent {
                Some(parent) => self.nodes[parent].children.push(index),
                None => self.roots.push(index),
            }
            if let Some(nested) = nested {
                let under = if holds {
                    self.group(txn, &nested, Some(index), &[], Some(index))
                } else {
                    let mut chain = chain.to_vec();
                    chain.push(index);
                    self.group(txn, &nested, parent, &chain, Some(index))
                };
                if under {
                    self.nodes[index].pinned = true;
                    unread = true;
                }
            }
        }
        unread
    }

    fn siblings(&self, parent: Option<usize>) -> &[usize] {
        parent.map_or(&self.roots, |parent| &self.nodes[parent].children)
    }
}

/// Whether markdown writes a block's children in it, as [`holds_children`] tells, for a
/// block of the page: a quote's by the first of them that reads.
fn holds<T: ReadTxn>(txn: &T, kind: &BlockKind, children: Option<&XmlElementRef>) -> bool {
    match kind {
        BlockKind::Quote { .. } => children.is_some_and(|group| {
            containers(txn, group)
                .into_iter()
                .find_map(|(_, container)| match container.first_child() {
                    Some(XmlOut::Element(content)) => read_kind(txn, &content).ok(),
                    _ => None,
                })
                .is_some_and(|first| !matches!(first, BlockKind::Paragraph { .. }))
        }),
        kind => holds_children(&Block::new(kind.clone())),
    }
}

/// Whether the base cannot be the page's: none of its blocks' ids is in the page, and none
/// of its blocks holds text one of the page's holds. Blocks without text, such as dividers
/// or empty checklist items, are on any page. A base without blocks is anyone's.
fn unrelated(base: &Side<'_>, live: &Live) -> bool {
    if base.nodes.is_empty() {
        return false;
    }
    if (0..base.nodes.len()).any(|b| base.id(b).is_some_and(|id| live.ids.contains(id))) {
        return false;
    }
    let held: HashSet<&str> = live
        .nodes
        .iter()
        .filter(|node| has_text(&node.kind))
        .map(|node| node.key.as_str())
        .collect();
    !base
        .nodes
        .iter()
        .any(|node| has_text(&node.block.kind) && held.contains(node.key.as_str()))
}

// Telling which blocks are which.

/// The page's block each of the base's is, by its id or, for a base without ids, by what it
/// holds, in order.
fn match_live(base: &Side<'_>, live: &Live) -> Vec<Option<usize>> {
    let mut paired = vec![None; base.nodes.len()];
    let mut taken = vec![false; live.nodes.len()];
    for (b, pair) in paired.iter_mut().enumerate() {
        if let Some(&l) = base.id(b).and_then(|id| live.by_id.get(id)) {
            *pair = Some(l);
            taken[l] = true;
        }
    }
    let old: Vec<usize> = (0..base.nodes.len())
        .filter(|&b| base.id(b).is_none())
        .collect();
    if !old.is_empty() {
        let new: Vec<usize> = (0..live.nodes.len()).filter(|&l| !taken[l]).collect();
        let old_keys: Vec<Option<&str>> = old
            .iter()
            .map(|&b| Some(base.nodes[b].key.as_str()))
            .collect();
        let new_keys: Vec<&str> = new.iter().map(|&l| live.nodes[l].key.as_str()).collect();
        for (i, j) in common(&old_keys, &new_keys) {
            paired[old[i]] = Some(new[j]);
        }
    }
    paired
}

/// What a block of the base or the copy is matched by: its id, when both have it, else its
/// markdown, or, for a block of the copy that took the page's edit of one of the base's, that
/// one, by its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key<'a> {
    Id(&'a str),
    Text(&'a str),
    Took(usize),
}

/// The base's block each of the copy's is: see [the module docs](self). `base_live` and
/// `live_base` pair the base's blocks with the page's, so a block the copy holds as the page
/// changed one is that one.
fn match_copy(
    base: &Side<'_>,
    copy: &Side<'_>,
    live: &Live,
    base_live: &[Option<usize>],
    live_base: &[Option<usize>],
) -> Vec<Option<usize>> {
    let base_ids: HashSet<&str> = (0..base.nodes.len()).filter_map(|b| base.id(b)).collect();
    let copy_ids: HashSet<&str> = (0..copy.nodes.len()).filter_map(|n| copy.id(n)).collect();
    let base_named = |b: usize| base.id(b).is_some_and(|id| copy_ids.contains(id));
    let copy_named = |n: usize| copy.id(n).is_some_and(|id| base_ids.contains(id));
    let old: Vec<usize> = (0..base.nodes.len())
        .filter(|&b| !base.nodes[b].empty)
        .collect();
    let new: Vec<usize> = (0..copy.nodes.len())
        .filter(|&n| !copy.nodes[n].empty)
        .collect();

    // As the page changed them: a block the copy holds as the page changed one took that
    // edit, as when the copy took the markdown a merge left, and is that one, when no other
    // block of the page or the copy holds the same.
    let changed_into = |b: usize| -> Option<&str> {
        base_live[b]
            .map(|l| live.nodes[l].key.as_str())
            .filter(|key| !base.nodes[b].empty && !base_named(b) && *key != base.nodes[b].key)
    };
    let changed: HashSet<&str> = old.iter().filter_map(|&b| changed_into(b)).collect();
    let mut in_page: HashMap<&str, Vec<usize>> = HashMap::new();
    for (l, node) in live.nodes.iter().enumerate() {
        if changed.contains(node.key.as_str()) {
            in_page.entry(node.key.as_str()).or_default().push(l);
        }
    }
    let mut in_copy: HashMap<&str, Vec<usize>> = HashMap::new();
    for &n in &new {
        let key = copy.nodes[n].key.as_str();
        if !copy_named(n) && changed.contains(key) {
            in_copy.entry(key).or_default().push(n);
        }
    }
    let mut took: Vec<Option<usize>> = vec![None; copy.nodes.len()];
    let mut taker: Vec<Option<usize>> = vec![None; base.nodes.len()];
    for (key, page) in &in_page {
        if let ([l], Some([n])) = (page.as_slice(), in_copy.get(key).map(Vec::as_slice))
            && let Some(b) = live_base[*l]
            && changed_into(b).is_some()
        {
            took[*n] = Some(b);
            taker[b] = Some(*n);
        }
    }
    let base_key = |b: usize| match (taker[b], base.id(b)) {
        (Some(_), _) => Key::Took(b),
        (None, Some(id)) if copy_ids.contains(id) => Key::Id(id),
        _ => Key::Text(&base.nodes[b].key),
    };
    let copy_key = |n: usize| match (took[n], copy.id(n)) {
        (Some(b), _) => Key::Took(b),
        (None, Some(id)) if base_ids.contains(id) => Key::Id(id),
        _ => Key::Text(&copy.nodes[n].key),
    };
    let mut copy_base: Vec<Option<usize>> = vec![None; copy.nodes.len()];
    let mut base_copy: Vec<Option<usize>> = vec![None; base.nodes.len()];
    fn pair(base_copy: &mut [Option<usize>], copy_base: &mut [Option<usize>], b: usize, n: usize) {
        base_copy[b] = Some(n);
        copy_base[n] = Some(b);
    }

    // In order.
    let old_keys: Vec<Option<Key<'_>>> = old.iter().map(|&b| Some(base_key(b))).collect();
    let new_keys: Vec<Key<'_>> = new.iter().map(|&n| copy_key(n)).collect();
    let in_order = common(&old_keys, &new_keys);
    for &(i, j) in &in_order {
        pair(&mut base_copy, &mut copy_base, old[i], new[j]);
    }
    // The same elsewhere: moved.
    let mut waiting: HashMap<Key<'_>, VecDeque<usize>> = HashMap::new();
    for &b in &old {
        if base_copy[b].is_none() {
            waiting.entry(base_key(b)).or_default().push_back(b);
        }
    }
    for &n in &new {
        if copy_base[n].is_none()
            && let Some(b) = waiting.get_mut(&copy_key(n)).and_then(VecDeque::pop_front)
        {
            pair(&mut base_copy, &mut copy_base, b, n);
        }
    }
    // Alike between those in order: edited.
    let mut from = (0, 0);
    for (i, j) in in_order
        .iter()
        .copied()
        .chain(iter::once((old.len(), new.len())))
    {
        let gap_old: Vec<usize> = old[from.0..i]
            .iter()
            .copied()
            .filter(|&b| base_copy[b].is_none())
            .collect();
        let gap_new: Vec<usize> = new[from.1..j]
            .iter()
            .copied()
            .filter(|&n| copy_base[n].is_none())
            .collect();
        for (b, n) in pair_gap(base, copy, &gap_old, &gap_new) {
            pair(&mut base_copy, &mut copy_base, b, n);
        }
        from = (i + 1, j + 1);
    }
    copy_base
}

/// How alike two blocks are, for pairing an edited block with its base, in thousandths:
/// from 1001 to 2000 for blocks of one type, by how much of their markdown they start and
/// end with alike; that alone for blocks of two types, when it is at least half. `None` for
/// blocks that do not pair.
fn likeness(old: &SideNode<'_>, new: &SideNode<'_>) -> Option<u32> {
    let longest = old.length.max(new.length);
    let shortest = old.length.min(new.length);
    let head = old
        .key
        .chars()
        .zip(new.key.chars())
        .take(MAX_LIKENESS)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = old
        .key
        .chars()
        .rev()
        .zip(new.key.chars().rev())
        .take(MAX_LIKENESS)
        .take_while(|(a, b)| a == b)
        .count();
    let shared = ((head + tail).min(shortest) * 1000)
        .checked_div(longest)
        .unwrap_or_default();
    let shared = u32::try_from(shared).unwrap_or(1000);
    if old.block.kind.name() == new.block.kind.name() {
        Some(1001 + shared)
    } else {
        (shared >= 500).then_some(shared)
    }
}

/// The edited blocks between two that stay: pairs of the base's and the copy's, in order,
/// as alike as can be.
fn pair_gap(base: &Side<'_>, copy: &Side<'_>, old: &[usize], new: &[usize]) -> Vec<(usize, usize)> {
    let (k, m) = (old.len(), new.len());
    if k == 0 || m == 0 {
        return Vec::new();
    }
    if k.saturating_mul(m) > MAX_GAP {
        let mut pairs = Vec::new();
        let mut j = 0;
        for &b in old {
            let name = base.nodes[b].block.kind.name();
            while j < m && copy.nodes[new[j]].block.kind.name() != name {
                j += 1;
            }
            if j < m {
                pairs.push((b, new[j]));
                j += 1;
            }
        }
        return pairs;
    }
    let score = |i: usize, j: usize| likeness(&base.nodes[old[i]], &copy.nodes[new[j]]);
    // best[i][j]: the most likeness the pairs of old[i..] and new[j..] add up to.
    let cell = |i: usize, j: usize| i * (m + 1) + j;
    let mut best = vec![0u64; (k + 1) * (m + 1)];
    let mut scores = vec![None; k * m];
    for i in (0..k).rev() {
        for j in (0..m).rev() {
            let paired = score(i, j);
            scores[i * m + j] = paired;
            let mut most = best[cell(i + 1, j)].max(best[cell(i, j + 1)]);
            if let Some(paired) = paired {
                most = most.max(best[cell(i + 1, j + 1)] + u64::from(paired));
            }
            best[cell(i, j)] = most;
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < k && j < m {
        match scores[i * m + j] {
            Some(paired) if best[cell(i, j)] == best[cell(i + 1, j + 1)] + u64::from(paired) => {
                pairs.push((old[i], new[j]));
                i += 1;
                j += 1;
            }
            _ if best[cell(i, j)] == best[cell(i + 1, j)] => i += 1,
            _ => j += 1,
        }
    }
    pairs
}

/// Marks the members of a longest strictly increasing subsequence of `values`.
fn increasing(values: &[usize]) -> Vec<bool> {
    // tails[k]: the index of the smallest last value of an increasing run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; values.len()];
    for (index, &value) in values.iter().enumerate() {
        let at = tails.partition_point(|&tail| values[tail] < value);
        before[index] = at.checked_sub(1).map(|at| tails[at]);
        if at == tails.len() {
            tails.push(index);
        } else {
            tails[at] = index;
        }
    }
    let mut members = vec![false; values.len()];
    let mut at = tails.last().copied();
    while let Some(index) = at {
        members[index] = true;
        at = before[index];
    }
    members
}

/// Which of the copy's blocks it moved: put under another block than the base has them
/// under, or out of order among the siblings both have that the page still holds.
fn moved_in_copy(
    base: &Side<'_>,
    copy: &Side<'_>,
    copy_base: &[Option<usize>],
    base_live: &[Option<usize>],
) -> Vec<bool> {
    let mut moved = vec![false; copy.nodes.len()];
    for parent in iter::once(None).chain((0..copy.nodes.len()).map(Some)) {
        // The base's block the copy's siblings are under, when the base has it.
        let under = match parent {
            None => Some(None),
            Some(parent) => copy_base[parent].map(Some),
        };
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for &n in copy.siblings(parent) {
            let Some(b) = copy_base[n] else {
                continue;
            };
            if under != Some(base.nodes[b].parent) {
                moved[n] = true;
            } else if base_live[b].is_some() {
                kept.push((n, b));
            }
        }
        let order: Vec<usize> = kept.iter().map(|&(_, b)| b).collect();
        for (&(n, _), stays) in kept.iter().zip(increasing(&order)) {
            moved[n] |= !stays;
        }
    }
    moved
}

/// Which of the page's blocks it moved since the base, as [`moved_in_copy`] tells for the
/// copy's: among the siblings both have that the copy still holds, so both sides are judged
/// against the same blocks, which a merge of the copy leaves where they are.
fn moved_in_page(
    base: &Side<'_>,
    live: &Live,
    live_base: &[Option<usize>],
    base_copy: &[Option<usize>],
) -> Vec<bool> {
    let mut moved = vec![false; live.nodes.len()];
    for parent in iter::once(None).chain((0..live.nodes.len()).map(Some)) {
        let under = match parent {
            None => Some(None),
            Some(parent) => live_base[parent].map(Some),
        };
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for &l in live.siblings(parent) {
            let Some(b) = live_base[l] else {
                continue;
            };
            if under != Some(base.nodes[b].parent) {
                moved[l] = true;
            } else if base_copy[b].is_some() {
                kept.push((l, b));
            }
        }
        let order: Vec<usize> = kept.iter().map(|&(_, b)| b).collect();
        for (&(l, _), stays) in kept.iter().zip(increasing(&order)) {
            moved[l] |= !stays;
        }
    }
    moved
}

// The blocks the page is to hold.

/// The page itself, which the blocks at the top are under.
const ROOT: usize = 0;

/// Where a block of the result comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Root,
    /// One of the page's, which the base has or not.
    Page {
        in_base: bool,
    },
    /// One the copy added.
    Added,
    /// The copy's version of one both changed.
    Copy,
    /// The copy's version of one the page deleted.
    PutBack,
}

/// A block of the result, among its siblings as markdown shows them.
struct Node {
    id: Option<String>,
    kind: BlockKind,
    key: String,
    holds: bool,
    origin: Origin,
    parent: usize,
    first: Option<usize>,
    last: Option<usize>,
    prev: Option<usize>,
    next: Option<usize>,
    /// The blocks before it among its siblings it is under, as for the page's; `None` for
    /// one placed by the merge, until worked out from where it is.
    chain: Option<Vec<usize>>,
    removed: bool,
    pinned: bool,
    /// One the page added that a block the copy added turned out to be.
    claimed: bool,
}

/// The result as markdown shows it, its blocks linked to their siblings. The page's blocks
/// are at their index in [`Live`] plus one, after [`ROOT`].
struct Tree {
    nodes: Vec<Node>,
}

/// A block of the result as it nests in the page, by its index in the [`Tree`].
struct Nest {
    node: usize,
    children: Vec<Nest>,
}

impl Tree {
    fn new(live: &Live, live_base: &[Option<usize>]) -> Self {
        let mut tree = Self {
            nodes: Vec::with_capacity(live.nodes.len() + 1),
        };
        tree.nodes.push(Node {
            id: None,
            kind: BlockKind::Divider {
                props: crate::model::NoProps {},
            },
            key: String::new(),
            holds: true,
            origin: Origin::Root,
            parent: ROOT,
            first: None,
            last: None,
            prev: None,
            next: None,
            chain: Some(Vec::new()),
            removed: false,
            pinned: false,
            claimed: false,
        });
        for (l, node) in live.nodes.iter().enumerate() {
            let index = tree.nodes.len();
            tree.nodes.push(Node {
                id: Some(node.id.clone()),
                kind: node.kind.clone(),
                key: node.key.clone(),
                holds: node.holds,
                origin: Origin::Page {
                    in_base: live_base[l].is_some(),
                },
                parent: ROOT,
                first: None,
                last: None,
                prev: None,
                next: None,
                chain: Some(node.chain.iter().map(|&c| c + 1).collect()),
                removed: false,
                pinned: node.pinned,
                claimed: false,
            });
            let parent = node.parent.map_or(ROOT, |p| p + 1);
            let last = tree.nodes[parent].last;
            tree.insert_after(parent, last, index);
        }
        tree
    }

    fn push(&mut self, kind: BlockKind, key: String, holds: bool, origin: Origin) -> usize {
        self.nodes.push(Node {
            id: None,
            kind,
            key,
            holds,
            origin,
            parent: ROOT,
            first: None,
            last: None,
            prev: None,
            next: None,
            chain: None,
            removed: false,
            pinned: false,
            claimed: false,
        });
        self.nodes.len() - 1
    }

    fn children(&self, parent: usize) -> Vec<usize> {
        let mut children = Vec::new();
        let mut at = self.nodes[parent].first;
        while let Some(child) = at {
            children.push(child);
            at = self.nodes[child].next;
        }
        children
    }

    fn detach(&mut self, x: usize) {
        let Node {
            parent, prev, next, ..
        } = self.nodes[x];
        match prev {
            Some(prev) => self.nodes[prev].next = next,
            None => self.nodes[parent].first = next,
        }
        match next {
            Some(next) => self.nodes[next].prev = prev,
            None => self.nodes[parent].last = prev,
        }
        self.nodes[x].prev = None;
        self.nodes[x].next = None;
    }

    /// Puts `x`, detached, under `parent` right after `after`, or first.
    fn insert_after(&mut self, parent: usize, after: Option<usize>, x: usize) {
        let next = match after {
            Some(after) => self.nodes[after].next,
            None => self.nodes[parent].first,
        };
        self.nodes[x].parent = parent;
        self.nodes[x].prev = after;
        self.nodes[x].next = next;
        match after {
            Some(after) => self.nodes[after].next = Some(x),
            None => self.nodes[parent].first = Some(x),
        }
        match next {
            Some(next) => self.nodes[next].prev = Some(x),
            None => self.nodes[parent].last = Some(x),
        }
    }

    /// Whether `x` is `ancestor` or under it.
    fn within(&self, mut x: usize, ancestor: usize) -> bool {
        loop {
            if x == ancestor {
                return true;
            }
            if x == ROOT {
                return false;
            }
            x = self.nodes[x].parent;
        }
    }

    /// A block the merge steps past when it places one after another: one the page added,
    /// or a conflict's copy, so what the page added at a place comes before what the copy
    /// added there.
    fn passed(&self, x: usize) -> bool {
        matches!(
            self.nodes[x].origin,
            Origin::Page { in_base: false } | Origin::Copy
        )
    }

    /// Whether `x` stands where a block placed under `parent` after `after` would go: right
    /// after it, or after blocks [`passed`](Self::passed) there.
    fn stands(&self, x: usize, parent: usize, after: Option<usize>) -> bool {
        if self.nodes[x].parent != parent {
            return false;
        }
        let mut before = self.nodes[x].prev;
        while let Some(at) = before
            && Some(at) != after
            && self.passed(at)
        {
            before = self.nodes[at].prev;
        }
        before == after
    }

    /// Where a block goes under `parent` after `after`: past the blocks [`passed`](Self::passed)
    /// there. `Err` names the first of those that holds `key`, which it is, given one.
    fn spot(
        &self,
        parent: usize,
        after: Option<usize>,
        key: Option<&str>,
    ) -> Result<Option<usize>, usize> {
        let mut at = after;
        loop {
            let next = match at {
                Some(at) => self.nodes[at].next,
                None => self.nodes[parent].first,
            };
            let Some(next) = next else {
                return Ok(at);
            };
            if !self.passed(next) {
                return Ok(at);
            }
            if let Some(key) = key
                && !self.nodes[next].claimed
                && self.nodes[next].key == key
            {
                return Err(next);
            }
            at = Some(next);
        }
    }

    /// Removes a block of the page, the blocks markdown nests in it taking its place.
    fn remove(&mut self, x: usize) {
        let parent = self.nodes[x].parent;
        let mut after = self.nodes[x].prev;
        let chain = self.nodes[x].chain.clone();
        let children = self.children(x);
        self.detach(x);
        self.nodes[x].removed = true;
        for child in children {
            self.detach(child);
            self.insert_after(parent, after, child);
            self.nodes[child].chain = match (&chain, &self.nodes[child].chain) {
                (Some(outer), Some(own)) => Some(outer.iter().chain(own).copied().collect()),
                _ => None,
            };
            after = Some(child);
        }
    }

    /// Puts the blocks markdown nests in `x` right after it, for a block that no longer
    /// holds them, under it in the page still.
    fn flatten(&mut self, x: usize) {
        let parent = self.nodes[x].parent;
        let mut chain = self.nodes[x].chain.clone();
        if let Some(chain) = &mut chain {
            chain.push(x);
        }
        let mut after = Some(x);
        for child in self.children(x) {
            self.detach(child);
            self.insert_after(parent, after, child);
            self.nodes[child].chain = match (&chain, &self.nodes[child].chain) {
                (Some(outer), Some(own)) => Some(outer.iter().chain(own).copied().collect()),
                _ => None,
            };
            after = Some(child);
        }
    }

    /// Works out the chain of every block: of the page's that stayed in place, the blocks of
    /// it still before it; of one placed by the merge, the blocks both its neighbours are
    /// under, so it goes beside them in the page.
    fn settle_chains(&mut self) {
        let parents: Vec<usize> = (0..self.nodes.len())
            .filter(|&x| !self.nodes[x].removed && self.nodes[x].first.is_some())
            .collect();
        for parent in parents {
            let list = self.children(parent);
            let place: HashMap<usize, usize> =
                list.iter().enumerate().map(|(at, &x)| (x, at)).collect();
            let fixed: Vec<Option<Vec<usize>>> = list
                .iter()
                .enumerate()
                .map(|(at, &x)| {
                    self.nodes[x].chain.as_ref().map(|chain| {
                        chain
                            .iter()
                            .copied()
                            .filter(|c| place.get(c).is_some_and(|&p| p < at))
                            .collect()
                    })
                })
                .collect();
            let mut next_fixed: Vec<Option<usize>> = vec![None; list.len()];
            let mut seen = None;
            for at in (0..list.len()).rev() {
                next_fixed[at] = seen;
                if fixed[at].is_some() {
                    seen = Some(at);
                }
            }
            let mut settled: Vec<Vec<usize>> = Vec::with_capacity(list.len());
            for at in 0..list.len() {
                let chain = match &fixed[at] {
                    Some(chain) => chain.clone(),
                    None => {
                        let before = match at.checked_sub(1) {
                            Some(prev) => {
                                let mut chain = settled[prev].clone();
                                if !self.nodes[list[prev]].holds {
                                    chain.push(list[prev]);
                                }
                                chain
                            }
                            None => Vec::new(),
                        };
                        let after = next_fixed[at]
                            .and_then(|next| fixed[next].clone())
                            .unwrap_or_default();
                        before
                            .iter()
                            .zip(&after)
                            .take_while(|(a, b)| a == b)
                            .map(|(a, _)| *a)
                            .collect()
                    }
                };
                settled.push(chain);
            }
            for (x, chain) in list.into_iter().zip(settled) {
                self.nodes[x].chain = Some(chain);
            }
        }
    }

    /// The blocks under `parent` as they nest in the page: each under the last block of its
    /// chain still open before it, or beside them when none is.
    fn renest(&self, parent: usize) -> Vec<Nest> {
        fn attach(stack: &mut [Nest], out: &mut Vec<Nest>, nest: Nest) {
            match stack.last_mut() {
                Some(top) => top.children.push(nest),
                None => out.push(nest),
            }
        }
        let mut out = Vec::new();
        let mut stack: Vec<Nest> = Vec::new();
        for x in self.children(parent) {
            let chain = self.nodes[x].chain.as_deref().unwrap_or_default();
            while !stack.is_empty() {
                let open = stack.len() <= chain.len()
                    && stack.iter().zip(chain).all(|(nest, &c)| nest.node == c);
                if open {
                    break;
                }
                if let Some(done) = stack.pop() {
                    attach(&mut stack, &mut out, done);
                }
            }
            let nest = Nest {
                node: x,
                children: self.renest(x),
            };
            if self.nodes[x].holds {
                attach(&mut stack, &mut out, nest);
            } else {
                stack.push(nest);
            }
        }
        while let Some(done) = stack.pop() {
            attach(&mut stack, &mut out, done);
        }
        out
    }

    /// The blocks of the nests, those without an id getting one, parents before their
    /// children, in document order.
    fn blocks(&mut self, nests: &[Nest], ids: &mut dyn IdSource) -> Vec<Block> {
        nests
            .iter()
            .map(|nest| {
                let id = match &self.nodes[nest.node].id {
                    Some(id) => id.clone(),
                    None => {
                        let id = ids.next_id();
                        self.nodes[nest.node].id = Some(id.clone());
                        id
                    }
                };
                Block {
                    id: Some(id),
                    kind: self.nodes[nest.node].kind.clone(),
                    children: self.blocks(&nest.children, ids),
                }
            })
            .collect()
    }
}

/// The merge worked out: the three sides, which blocks are which, and the result.
struct Plan<'p, 'a> {
    base: &'p Side<'a>,
    copy: &'p Side<'a>,
    live: &'p Live,
    base_live: Vec<Option<usize>>,
    copy_base: Vec<Option<usize>>,
    base_copy: Vec<Option<usize>>,
    moved_copy: Vec<bool>,
    moved_page: Vec<bool>,
    /// The block of the result each of the copy's is.
    copy_tree: Vec<Option<usize>>,
    tree: Tree,
    changed: Vec<usize>,
    moved: Vec<usize>,
    removed: Vec<usize>,
    /// Conflicts by the blocks of the result: the one to flag, and the copy's version.
    conflicts: Vec<(ConflictKind, usize, Option<usize>)>,
    /// The copy's versions of blocks both changed, to write once the rest is placed.
    pending: Vec<(usize, BlockKind, String)>,
}

impl<'p, 'a> Plan<'p, 'a> {
    fn new(base: &'p Side<'a>, copy: &'p Side<'a>, live: &'p Live) -> Self {
        let base_live = match_live(base, live);
        let mut live_base = vec![None; live.nodes.len()];
        for (b, l) in base_live.iter().enumerate() {
            if let Some(l) = l {
                live_base[*l] = Some(b);
            }
        }
        let copy_base = match_copy(base, copy, live, &base_live, &live_base);
        let mut base_copy = vec![None; base.nodes.len()];
        for (n, b) in copy_base.iter().enumerate() {
            if let Some(b) = b {
                base_copy[*b] = Some(n);
            }
        }
        Self {
            moved_copy: moved_in_copy(base, copy, &copy_base, &base_live),
            moved_page: moved_in_page(base, live, &live_base, &base_copy),
            tree: Tree::new(live, &live_base),
            copy_tree: vec![None; copy.nodes.len()],
            base,
            copy,
            live,
            base_live,
            copy_base,
            base_copy,
            changed: Vec::new(),
            moved: Vec::new(),
            removed: Vec::new(),
            conflicts: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// The block of the result a block of the base is, while the result holds it.
    fn kept(&self, b: usize) -> Option<usize> {
        self.base_live[b]
            .map(|l| l + 1)
            .filter(|&x| !self.tree.nodes[x].removed)
    }

    /// Where the copy's block `n` goes in the result: under the block of the result the
    /// nearest block it is under in the copy is, right after the block there holding the
    /// nearest block before it in the copy, or first. `None` when that would put `moving`
    /// under itself.
    fn position(&self, n: usize, moving: Option<usize>) -> Option<(usize, Option<usize>)> {
        let mut above = self.copy.nodes[n].parent;
        while let Some(p) = above {
            if self.copy_tree[p].is_some() {
                break;
            }
            above = self.copy.nodes[p].parent;
        }
        let parent = above.and_then(|p| self.copy_tree[p]).unwrap_or(ROOT);
        if let Some(moving) = moving
            && self.tree.within(parent, moving)
        {
            return None;
        }
        let from = above.map_or(0, |p| p + 1);
        let mut at = n;
        while at > from {
            at -= 1;
            let Some(mut x) = self.copy_tree[at] else {
                continue;
            };
            let anchor = loop {
                if Some(x) == moving {
                    break None;
                }
                let up = self.tree.nodes[x].parent;
                if up == parent {
                    break Some(x);
                }
                if up == ROOT {
                    break None;
                }
                x = up;
            };
            if anchor.is_some() {
                return Some((parent, anchor));
            }
        }
        Some((parent, None))
    }

    /// Adds a block of the copy's at its place: one the page added there the same instead,
    /// when there is one. Says which, and whether it is new.
    fn add(&mut self, n: usize, origin: Origin) -> (usize, bool) {
        let node = &self.copy.nodes[n];
        let (parent, after) = self.position(n, None).unwrap_or((ROOT, None));
        match self.tree.spot(parent, after, Some(&node.key)) {
            Err(same) => {
                self.tree.nodes[same].claimed = true;
                (same, false)
            }
            Ok(at) => {
                let x = self.tree.push(
                    node.block.kind.clone(),
                    node.key.clone(),
                    holds_children(node.block),
                    origin,
                );
                self.tree.insert_after(parent, at, x);
                (x, true)
            }
        }
    }

    /// Places the copy's blocks in the result, parents first: its moves, its new blocks, and
    /// the blocks the page deleted that it changed.
    fn place_copy(&mut self) {
        for n in 0..self.copy.nodes.len() {
            if self.copy.nodes[n].empty {
                continue;
            }
            let Some(b) = self.copy_base[n] else {
                let (x, _) = self.add(n, Origin::Added);
                self.copy_tree[n] = Some(x);
                continue;
            };
            let Some(x) = self.kept(b) else {
                // The page deleted it: that stands, unless the copy changed it.
                if self.base.nodes[b].key != self.copy.nodes[n].key {
                    let (x, new) = self.add(n, Origin::PutBack);
                    self.copy_tree[n] = Some(x);
                    if new {
                        self.conflicts.push((ConflictKind::DeletedInPage, x, None));
                    }
                }
                continue;
            };
            self.copy_tree[n] = Some(x);
            let l = x - 1;
            if !self.moved_copy[n] || self.moved_page[l] || self.tree.nodes[x].pinned {
                continue;
            }
            let Some((parent, after)) = self.position(n, Some(x)) else {
                continue;
            };
            if self.tree.stands(x, parent, after) {
                continue;
            }
            self.tree.detach(x);
            let at = self.tree.spot(parent, after, None).unwrap_or(after);
            self.tree.insert_after(parent, at, x);
            self.tree.nodes[x].chain = None;
            self.moved.push(x);
        }
    }

    /// Removes the blocks the copy deleted, but those the page changed meanwhile.
    fn delete(&mut self) {
        for b in 0..self.base.nodes.len() {
            if self.base.nodes[b].empty || self.base_copy[b].is_some() {
                continue;
            }
            let Some(x) = self.kept(b) else {
                continue;
            };
            if self.tree.nodes[x].pinned {
                continue;
            }
            if self.live.nodes[x - 1].key == self.base.nodes[b].key {
                self.tree.remove(x);
                self.removed.push(x);
            } else {
                self.conflicts.push((ConflictKind::DeletedInCopy, x, None));
            }
        }
    }

    /// Makes the copy's edits of blocks the page left alone; notes those both changed.
    fn edit(&mut self) {
        for n in 0..self.copy.nodes.len() {
            let node = &self.copy.nodes[n];
            let Some(b) = self.copy_base[n] else {
                continue;
            };
            if node.empty {
                continue;
            }
            let Some(x) = self.kept(b) else {
                continue;
            };
            let live = &self.live.nodes[x - 1];
            let base = &self.base.nodes[b];
            if node.key == base.key || node.key == live.key {
                continue;
            }
            if live.key != base.key {
                self.pending
                    .push((x, node.block.kind.clone(), node.key.clone()));
                continue;
            }
            let holds = holds_children(node.block);
            let target = &mut self.tree.nodes[x];
            target.kind = carry(&live.kind, &base.block.kind, &node.block.kind);
            target.key = node.key.clone();
            let flatten = target.holds && !holds;
            // A block holding one that does not read never moves, nor do the blocks under it:
            // those after it as markdown shows them stay there, under it in the page.
            if !target.pinned || !holds {
                target.holds = holds;
            }
            if flatten {
                self.tree.flatten(x);
            }
            self.changed.push(x);
        }
    }

    /// Writes the copy's version of each block both changed right after it, and after the
    /// blocks markdown writes after it; not again when it is there already, as when a copy is
    /// merged twice.
    fn copy_conflicts(&mut self) {
        for (x, kind, key) in std::mem::take(&mut self.pending) {
            let parent = self.tree.nodes[x].parent;
            let mut after = x;
            while let Some(next) = self.tree.nodes[after].next
                && self.tree.nodes[next]
                    .chain
                    .as_ref()
                    .is_some_and(|chain| chain.contains(&x))
            {
                after = next;
            }
            if let Err(same) = self.tree.spot(parent, Some(after), Some(&key)) {
                self.tree.nodes[same].claimed = true;
                continue;
            }
            let holds = holds_children(&Block::new(kind.clone()));
            let copy = self.tree.push(kind, key, holds, Origin::Copy);
            self.tree.nodes[copy].chain = self.tree.nodes[x].chain.clone();
            self.tree.insert_after(parent, Some(after), copy);
            self.conflicts.push((ConflictKind::Changed, x, Some(copy)));
        }
    }

    /// What the merge did, once every block of the result has its id, each list in document
    /// order.
    fn applied(&self, nests: &[Nest]) -> Applied {
        fn walk(
            tree: &Tree,
            nests: &[Nest],
            under_new: bool,
            order: &mut Vec<usize>,
            added: &mut Vec<String>,
        ) {
            for nest in nests {
                let node = &tree.nodes[nest.node];
                let new = matches!(node.origin, Origin::Added | Origin::Copy | Origin::PutBack);
                if new && !under_new {
                    added.extend(node.id.clone());
                }
                order.push(nest.node);
                walk(tree, &nest.children, new || under_new, order, added);
            }
        }
        let id = |x: usize| self.tree.nodes[x].id.clone().unwrap_or_default();
        let mut applied = Applied::default();
        let mut order = Vec::new();
        walk(&self.tree, nests, false, &mut order, &mut applied.added);
        let place: HashMap<usize, usize> = order
            .into_iter()
            .enumerate()
            .map(|(at, x)| (x, at))
            .collect();
        let in_order = |mut found: Vec<usize>| {
            found.sort_by_key(|x| place.get(x).copied().unwrap_or(usize::MAX));
            found
        };
        let mut removed = self.removed.clone();
        removed.sort_unstable();
        for x in removed {
            let under_removed = self.live.nodes[x - 1]
                .real_parent
                .is_some_and(|parent| self.tree.nodes[parent + 1].removed);
            if !under_removed {
                applied.removed += 1;
                applied.removed_ids.push(id(x));
            }
        }
        applied.changed = in_order(self.changed.clone()).into_iter().map(id).collect();
        applied.moved = in_order(self.moved.clone()).into_iter().map(id).collect();
        let mut conflicts = self.conflicts.clone();
        conflicts.sort_by_key(|(_, x, _)| place.get(x).copied().unwrap_or(usize::MAX));
        applied.conflicts = conflicts
            .into_iter()
            .map(|(kind, x, copy)| Conflict {
                kind,
                block_id: id(x),
                copy_id: copy.map(id),
                text: has_text(&self.tree.nodes[x].kind),
            })
            .collect();
        applied
    }
}

/// The kind a block of the page takes when the copy edited it and the page did not: the
/// copy's, with each prop the copy left as the base has it kept as the page has it, so its
/// colours and whatever else markdown does not show stay. A prop the copy and the base both
/// lack, such as an image's width, which markdown never writes, is the page's, for a block
/// whose type the copy kept.
fn carry(live: &BlockKind, base: &BlockKind, copy: &BlockKind) -> BlockKind {
    let props = |kind: &BlockKind| match serde_json::to_value(kind) {
        Ok(serde_json::Value::Object(mut object)) => match object.remove("props") {
            Some(serde_json::Value::Object(props)) => Some(props),
            _ => None,
        },
        _ => None,
    };
    let mut kind = copy.clone();
    if let (Some(kept), Some(was), Ok(serde_json::Value::Object(mut carried))) =
        (props(live), props(base), serde_json::to_value(copy))
        && let Some(serde_json::Value::Object(props)) = carried.get_mut("props")
    {
        if live.name() == copy.name() {
            let names: HashSet<String> = kept.keys().chain(props.keys()).cloned().collect();
            for name in names {
                if was.get(&name) != props.get(&name) {
                    continue;
                }
                match kept.get(&name) {
                    Some(value) => props.insert(name, value.clone()),
                    None => props.remove(&name),
                };
            }
        } else {
            for (name, value) in props.iter_mut() {
                if was.get(name) == Some(value)
                    && let Some(kept) = kept.get(name)
                {
                    *value = kept.clone();
                }
            }
        }
        if let Ok(merged) = serde_json::from_value(serde_json::Value::Object(carried)) {
            kind = merged;
        }
    }
    if let (
        BlockKind::Table { content: live, .. },
        BlockKind::Table { content: base, .. },
        BlockKind::Table { content, .. },
    ) = (live, base, &mut kind)
    {
        *content = carry_table(live, base, content);
    }
    kind
}

/// A table the copy edited: cell by cell when the three have as many rows and cells, each
/// cell's content and alignment the copy's where it changed them and the page's else, and
/// the page's widths and headers; else the copy's rows, with the page's widths when it has
/// as many columns.
fn carry_table(live: &TableContent, base: &TableContent, copy: &TableContent) -> TableContent {
    let shape = |table: &TableContent| -> Vec<usize> {
        table.rows.iter().map(|row| row.cells.len()).collect()
    };
    let mut carried = copy.clone();
    if shape(live) == shape(base) && shape(base) == shape(copy) {
        carried = live.clone();
        for ((row, base), copy) in carried.rows.iter_mut().zip(&base.rows).zip(&copy.rows) {
            for ((cell, base), copy) in row.cells.iter_mut().zip(&base.cells).zip(&copy.cells) {
                if base.content != copy.content {
                    cell.content = copy.content.clone();
                }
                if base.props.text_alignment != copy.props.text_alignment {
                    cell.props.text_alignment = copy.props.text_alignment;
                }
            }
        }
        return carried;
    }
    if live.column_widths.len() == copy.column_widths.len() {
        carried.column_widths = live.column_widths.clone();
    }
    if base.header_rows == copy.header_rows {
        carried.header_rows = live.header_rows;
    }
    if base.header_cols == copy.header_cols {
        carried.header_cols = live.header_cols;
    }
    carried
}

// Writing the result.

/// Makes a group of the page hold `target`, level by level, as restoring a version does: the
/// blocks of the page that stay where they are keep their elements, changed in place where
/// they differ; the others go, and the target's others are written in. A block that does not
/// read, or holds one that does not, stays where it is.
fn reconcile_group(
    txn: &mut TransactionMut<'_>,
    group: &XmlElementRef,
    target: &[Block],
    live: &Live,
    ids: &mut dyn IdSource,
    deadline: Deadline,
) -> Result<(), TooFar> {
    struct Present {
        container: XmlElementRef,
        /// The block of the page it is, when it reads.
        known: Option<usize>,
    }
    let present: Vec<Present> = containers(txn, group)
        .into_iter()
        .map(|(_, container)| {
            let known = id_of(txn, &container)
                .and_then(|id| live.by_id.get(&id).copied())
                .filter(|&l| live.nodes[l].branch == branch(&container));
            Present { container, known }
        })
        .collect();
    let kept = {
        let old: Vec<Option<&str>> = present
            .iter()
            .map(|block| block.known.map(|l| live.nodes[l].id.as_str()))
            .collect();
        let new: Vec<&str> = target
            .iter()
            .map(|block| block.id.as_deref().unwrap_or_default())
            .collect();
        common(&old, &new)
    };
    for &(i, j) in &kept {
        let Some(l) = present[i].known else {
            continue;
        };
        if live.nodes[l].kind != target[j].kind {
            update_kind(
                txn,
                &present[i].container,
                &live.nodes[l].kind,
                &target[j].kind,
            );
        }
        reconcile_children(
            txn,
            &present[i].container,
            &target[j].children,
            live,
            ids,
            deadline,
        )?;
    }

    let mut stays = vec![false; present.len()];
    for &(i, _) in &kept {
        stays[i] = true;
    }
    // Blocks that do not read, and those holding one, stay; so does their place in the
    // target, where they would otherwise be written again.
    let mut pinned: HashSet<&str> = HashSet::new();
    for (i, block) in present.iter().enumerate() {
        match block.known {
            None => stays[i] = true,
            Some(l) if live.nodes[l].pinned && !stays[i] => {
                stays[i] = true;
                pinned.insert(live.nodes[l].id.as_str());
            }
            Some(_) => {}
        }
    }
    let index: HashMap<BranchID, u32> = containers(txn, group)
        .into_iter()
        .map(|(at, container)| (branch(&container), at))
        .collect();
    let at = |container: &XmlElementRef| index.get(&branch(container)).copied().unwrap_or(0);
    let mut runs: Vec<Vec<Block>> = Vec::new();
    let mut placed: Vec<Placed> = Vec::new();
    let mut from = 0;
    let mut last: Option<usize> = None;
    for end in kept.iter().map(Some).chain([None]) {
        let to = end.map_or(target.len(), |&(_, j)| j);
        let run: Vec<Block> = target[from..to]
            .iter()
            .filter(|block| !pinned.contains(block.id.as_deref().unwrap_or_default()))
            .cloned()
            .collect();
        if !run.is_empty() {
            let place = match (end, last) {
                (Some(&(i, _)), _) => at(&present[i].container),
                (None, Some(i)) => at(&present[i].container) + 1,
                (None, None) => 0,
            };
            placed.push(Placed::insert(place, runs.len()));
            runs.push(run);
        }
        if let Some(&(i, j)) = end {
            from = j + 1;
            last = Some(i);
        }
    }
    for (i, block) in present.iter().enumerate() {
        if !stays[i] {
            placed.push(Placed::remove(at(&block.container)));
        }
    }
    placed.sort_by_key(|p| (std::cmp::Reverse(p.place), p.step, std::cmp::Reverse(p.run)));
    make_placed(txn, group, &placed, deadline, |txn, place, run| {
        write_blocks_at(txn, group, place, &runs[run], ids, deadline).map(drop)
    })
}

/// Makes the children of a block that stays the target's.
fn reconcile_children(
    txn: &mut TransactionMut<'_>,
    container: &XmlElementRef,
    children: &[Block],
    live: &Live,
    ids: &mut dyn IdSource,
    deadline: Deadline,
) -> Result<(), TooFar> {
    match children_of(txn, container) {
        Some(nested) => {
            reconcile_group(txn, &nested, children, live, ids, deadline)?;
            // The schema has no empty group of children.
            if nested.len(txn) == 0 {
                container.remove_range(txn, 1, 1);
            }
        }
        None if children.is_empty() => {}
        None => {
            let nested = container.push_back(txn, XmlElementPrelim::empty(BLOCK_GROUP));
            write_blocks_first(txn, &nested, children, ids);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
