//! A [`Document`](crate::Document) as GitHub-flavoured markdown, and back.
//!
//! [`to_markdown`] writes the blocks markdown has a syntax for in that syntax, and the rest in
//! a small extension of it; [`from_markdown`] reads both. Reading what was written gives the
//! same blocks back, but for what markdown cannot hold, listed below, so writing a parsed
//! document again gives the same markdown: the conversion is stable after one pass.
//!
//! | Block or style | Markdown |
//! |---|---|
//! | paragraph | its text; a line break is `\` at the end of a line |
//! | heading, levels 1 to 6 | `#` to `######` |
//! | bullet list item | `- item` |
//! | numbered list item | `1. item`, counting up from its list's `start` |
//! | check list item | `- [ ] item`, `- [x] item` |
//! | toggle list item | `:::toggle Title`, its children, then `:::` |
//! | toggleable heading | `:::toggle ## Title`, its children, then `:::` |
//! | quote | `> text` |
//! | code block | a fenced block with the language as its info string |
//! | divider | `---` |
//! | table | a pipe table; its first row is the header, and a column whose cells share a centre or right alignment gets it |
//! | image | `![name](url "caption")` on a line of its own |
//! | video, audio, file | `:::video [name](url "caption")`, `:::audio ...`, `:::file ...` |
//! | database | `:::database <databaseId>`, or `:::database <databaseId> view=<viewId>` |
//! | callout | `> [!kind]` with `+` or `-` when it folds, and its title; its text and children on the `> ` lines after |
//! | embed | `![[Title]]{page:<id>}` on a line of its own |
//! | bold, italic, strikethrough | `**bold**`, `*italic*`, `~~strike~~`; `<strong>`, `<em>` and `<del>` where the delimiters would not parse |
//! | highlight, a yellow background | `==highlight==`; `<mark>` where the delimiters would not parse |
//! | underline | `<u>underline</u>` |
//! | inline code | `` `code` `` |
//! | link | `[text](url)` |
//! | mention | `@[Name](user:<id>)` for a person, agent or integration, `@[Title](page:<id>)` for a page |
//!
//! Children nest under list items, by indentation, under toggles, and in callouts. The
//! children of other blocks are written after their parent, at its level.
//!
//! The markdown is Neon's dialect, version [`MARKDOWN_DIALECT`]: GitHub-flavoured markdown,
//! the extension below, and the parts of Obsidian's syntax this section names.
//!
//! # The extension
//!
//! A line of three colons and a name opens a block markdown has no syntax for:
//!
//! ```markdown
//! :::toggle A toggle's title, with **styles**
//!
//! Its children: any markdown, other toggles included.
//!
//! :::
//!
//! :::toggle ## A toggleable heading
//! :::
//!
//! :::video [demo.mp4](https://example.com/demo.mp4 "A caption")
//!
//! :::database 0193a5b2-0000-7000-8000-0000000000d1 view=0193a5b2-0000-7000-8000-0000000000e1
//! ```
//!
//! `:::toggle` takes the rest of its line as the title, read as markdown: a heading there
//! makes a toggleable heading of that level, anything else a toggle list item. Its children
//! follow, until a line of colons alone closes the toggle; the end of the list item, quote
//! or document it is in closes it too. `:::video`, `:::audio` and `:::file` take a link on
//! the rest of their line: its text is the file's name, its target the file's URL and its
//! title the caption. `:::database` takes the id of the database the block shows, then
//! `view=` and the id of the view it shows it in, each left out when the block has none; an
//! id is percent-encoded where it holds anything but ASCII letters, digits, `-`, `_`, `.` and
//! `~`, so a UUID is written as it is, and any other word on the line makes it text. A line
//! of colons that closes nothing is text, as is a line that starts with an escaped colon,
//! `\:::`.
//!
//! # Obsidian's syntax
//!
//! A callout is a quote whose first line is `[!kind]`, as Obsidian writes one:
//!
//! ```markdown
//! > [!warning]- Mind the gap
//! > The callout's text.
//! >
//! > - Its children, any markdown.
//! ```
//!
//! The kind is one of [`CalloutKind`](crate::CalloutKind)'s, or another name Obsidian gives
//! one, such as `tldr` for `abstract`, in any case; it is written by its own name. `+` or `-`
//! right after the brackets makes it fold, open or closed to start with. The rest of the line
//! is its title, read as plain text. The lines after it, up to a line of `>` alone, are its
//! text, and the blocks after that its children. A quote of a kind Neon does not know stays a
//! quote.
//!
//! An embed shows another page in this one. It is written `![[Title]]{page:<id>}` on a line
//! of its own: the page's title when it was embedded, a backslash escaping `\`, `[`, `]` and
//! `|` in it, and the page's id, encoded as a database's. Without `{page:…}`, `![[Title]]` is
//! text, like any wikilink. Alone in its paragraph, as written, the server may make it an
//! embed of the page its title names: [`from_markdown_with_embeds`] tells where those
//! paragraphs are, and [`crate::embeds`] how. Escaped, `!\[\[Title\]\]` reads as the same
//! text, but is never made an embed.
//!
//! `==text==` is highlighted: its background is [`HIGHLIGHT_COLOR`](crate::HIGHLIGHT_COLOR).
//! `==` opens a highlight before anything but whitespace and closes one after anything but
//! whitespace, a run of `=` longer than two is text, and an escaped `\=` is text. A
//! background of another colour is not written.
//!
//! Math, `$…$` and `$$…$$`, and wikilinks, `[[…]]`, are text, kept exactly as they are
//! written: backslashes and markdown inside them are not read. Math may go on over several
//! lines, as Obsidian writes display math, `$$` on lines of their own: its line breaks are
//! the text's, written as line endings alone, without `\`. So are footnotes, block
//! references, `%%comments%%` and Dataview: Neon gives them no meaning, and writes them back
//! as they were. The writer escapes `$`, `[`, `]`, `==` and the like only where they would
//! read as something else.
//!
//! # Mentions
//!
//! A mention is an `@` right before a link whose target is `user:` or `page:` and the id of
//! what it names, its text the name or title it had: `@[Ada](user:0193a5b2-...)`. The
//! writer escapes an `@` before any other link to such a target, `\@[text](user:...)`, so
//! that it reads back as the link it is.
//!
//! [`inline_from_markdown`] reads markdown as a comment holds it: inline content alone,
//! each line of the text a line of it, nothing on a line starting a block.
//!
//! # Block ids
//!
//! [`to_markdown_with_ids`] writes the same markdown with a line naming each block before the
//! block's own lines, at its level: indented under a list item, quoted in a quote.
//!
//! ```markdown
//! <!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->
//! # Plan
//!
//! <!-- block 0193a5b2-0000-7000-8000-0000000000b2 -->
//! - First
//!   <!-- block 0193a5b2-0000-7000-8000-0000000000b3 -->
//!   - Under it
//! <!-- block 0193a5b2-0000-7000-8000-0000000000b4 -->
//! - Second
//! ```
//!
//! The line is `<!-- block `, the id percent-encoded as a database's is, and ` -->`. Every
//! block with an id has one, empty paragraphs included, which have no other line; blocks whose
//! children markdown cannot nest are followed by their children's lines, each child named.
//! Such a line is an HTML comment, which renderers leave unshown. [`from_markdown`] leaves out
//! every line that names a block, wherever it stands but in code, so markdown written with ids
//! reads as the same blocks as without them: a client may send back what it read, edited, and
//! the lines it kept change nothing. A line that names a block with no lines of its own, one
//! followed by a blank line, another such line, the end of the list item, quote or toggle it
//! is in, or the end of the text, reads as the empty paragraph it names, so those come back
//! too. [`try_from_markdown_with_ids`] reads the blocks with the ids their lines name, while
//! each line still stands right before its block.
//!
//! # What markdown loses
//!
//! - Block ids. Read blocks have none until they are written into a document.
//! - Text and background colours, of blocks and of text, and text alignment, except a table
//!   column's and a highlight's yellow.
//! - Empty paragraphs, unless written with their ids.
//! - The nesting of children under blocks other than list items and toggles.
//! - Tables' column widths, header columns, spans and cell colours, and a table without a
//!   header row, which comes back with its first row as the header.
//! - Images' and videos' preview widths and whether files show a preview.
//! - A numbered list item that restarts at 1 right after another numbered list.
//! - Whitespace at the edges of bold, italic, strikethrough and highlighted text, which is
//!   written outside the style.
//! - The styles of a callout's title, which is plain text, links and mentions in it reading
//!   as their text, and the name a callout's kind was written with when it is another of
//!   Obsidian's names for it.
//! - Nesting deeper than [`MAX_DEPTH`] levels of blocks. Reading, a quote or list item that
//!   would be deeper is left out, its content read at its parent's level; a toggle, quote or
//!   list item at the last level holds no children, which follow it there instead; and a line
//!   that starts with more than `MAX_DEPTH + 1` quote or list markers reads the rest as text.
//!   [`try_from_markdown`] refuses such markdown.
//!
//! Reading markdown, a soft line break is a space, as CommonMark has it; raw HTML other than
//! the tags above is kept as text; and an image inside a paragraph splits it, as images are
//! blocks.

mod parse;
mod write;

pub use parse::{
    MAX_DEPTH, TooDeep, from_markdown, from_markdown_with_embeds, inline_from_markdown,
    try_from_markdown, try_from_markdown_with_embeds, try_from_markdown_with_ids,
    try_from_markdown_with_ids_and_embeds,
};

/// The version of the markdown this module reads and writes, which the API tells clients
/// as `markdown_dialect`. Bump it by one whenever the same markdown comes to mean other
/// blocks, or the same blocks come to be written otherwise, such as a new syntax read or an
/// escape written differently: a client that keeps copies of pages as markdown then knows
/// its own reading of them may be out of date. Version 2 added callouts, highlights, embeds,
/// and math and wikilinks kept as written.
pub const MARKDOWN_DIALECT: u32 = 2;
pub(crate) use write::{encode_id, holds_children};
pub use write::{to_markdown, to_markdown_with_ids};

#[cfg(test)]
mod tests;
