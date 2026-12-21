---
title: Page documents
description: How a page's blocks are kept in its Yjs document, how the server reads and writes them, and how they map to markdown and back.
---

A page's content is one Yjs document. The browser edits it with
[BlockNote](https://www.blocknotejs.org/), which binds its ProseMirror document to the Yjs
document through y-prosemirror. The server holds the same document with yrs, the Rust port of
Yjs. The `neon-blocks` crate reads the blocks out of that document into a typed model, writes
a model back into it in the shape the editor writes, and converts the model to and from
markdown. The live documents read a page's text through it for search as they save,
[import and export](/docs/guides/import-export/) convert pages through it, and agents read
and edit pages through it, over [MCP](/docs/guides/agents-over-mcp/#editing-a-page) and the
API, its edits made in the live document.
Like `neon-domain`, it does no I/O and has no async code.

## The fragment

A Yjs document can hold several shared types side by side, each under a name. The page's
blocks are the `XmlFragment` named **`document-store`**. The web app's editor passes that
fragment to BlockNote's collaboration options, and the crate exports the name as
`neon_blocks::FRAGMENT`.
Nothing else in the document belongs to the editor. Comments are not in it at all: they are
rows of the database, and an inline thread points into the fragment with Yjs relative
positions, as [Anchors](#anchors) has it.

## The structure

y-prosemirror mirrors each ProseMirror node as an `XmlElement` named after the node's type,
with the node's attributes as the element's. A run of text becomes an `XmlText`, whose
formatting attributes are the text's marks. BlockNote's schema nests blocks in containers:

```text
XmlFragment "document-store"
  blockGroup
    blockContainer id="block-1"
      paragraph backgroundColor="default" textColor="default" textAlignment="left"
        XmlText "Some bold text"         bold: {} over "bold"
        hardBreak
        XmlText "after a line break"
      blockGroup                         the block's children, when it has any
        blockContainer id="block-2"
          bulletListItem ...
    blockContainer id="block-3"
      table textColor="default"
        tableRow
          tableHeader colspan=1 rowspan=1 colwidth=[120] ...
            tableParagraph
              XmlText "A header cell"
```

- The fragment holds one `blockGroup`. An empty fragment is a page nobody has written to yet,
  which the editor opens with one empty paragraph.
- A `blockContainer` carries the block's `id` and holds the block's content element, then a
  `blockGroup` of its children if it has any.
- The content element's name is the block's type, and its attributes are the block's props.
  y-prosemirror writes every prop that is not `null`, defaults included, so a plain paragraph
  still carries `backgroundColor="default"`. An optional prop with no value, such as an
  image's `previewWidth` or a database's `viewId`, is written as `undefined`.
- Text with marks is one `XmlText` per run of text between hard breaks. Each mark is a
  formatting attribute: `bold`, `italic`, `underline`, `strike` and `code` map to `{}`,
  `textColor` and `backgroundColor` to `{"stringValue": "red"}`, and `link` to
  `{"href": "https://..."}`.
- A line break inside a block is a `hardBreak` element between two texts.
- A mention is a `mention` element between texts, with its `kind`, `target` and `label`; see
  [Mentions](#mentions).
- A table is `table > tableRow > tableHeader | tableCell > tableParagraph`. Header cells are
  `tableHeader` elements; each cell carries its spans, colours, alignment and `colwidth`, the
  widths of the columns it spans, `0` for one without a width, and none when no column it
  spans has one. A merged cell that BlockNote before 0.58, or the crate before 0.2.6, wrote
  may hold `undefined` for a column without a width, which reads as none, as BlockNote reads
  it. A row whose places cells from the rows above all cover, as merging every cell of a row
  leaves it, is a `tableRow` without cells, and counts for neither the header rows nor the
  header columns.

y-prosemirror deletes an element whose type the schema lacks, and a text whose marks it does
not know, the moment an editor opens the page. The crate's writer only makes what the schema
has, and its reader returns an error for an element it does not know rather than skipping it.

### Block types

The editor's schema is BlockNote's default blocks, as of the version
`tools/blocknote-fixtures` pins, and three blocks of the app's own. These are the defaults:

| Type | Props | Content |
|---|---|---|
| `paragraph` | `backgroundColor`, `textColor`, `textAlignment` | text |
| `heading` | the same, `level` 1 to 6, `isToggleable` | text |
| `bulletListItem`, `toggleListItem` | `backgroundColor`, `textColor`, `textAlignment` | text |
| `numberedListItem` | the same, `start` | text |
| `checkListItem` | the same, `checked` | text |
| `quote` | `backgroundColor`, `textColor` | text |
| `codeBlock` | `language`, `text` when none | unstyled text |
| `divider` | none | none |
| `table` | `textColor` | rows of cells |
| `image`, `video` | `textAlignment`, `backgroundColor`, `name`, `url`, `caption`, `previewWidth` | none |
| `audio` | `backgroundColor`, `name`, `url`, `caption` | none |
| `file` | `backgroundColor`, `name`, `url`, `caption` | none |

Colours are names such as `red` or `blue`, and `default` for none. Alignment is `left`,
`center`, `right` or `justify`. Before BlockNote 0.58, image, video and audio blocks also had
`showPreview`, which hid the preview behind the file's name. Blocks written then still hold
it, which the editor and the crate leave out as they read them.

The app's own blocks are a database shown in the page, a callout and another page embedded:

| Type | Props | Content |
|---|---|---|
| `database` | `databaseId`, empty for a block not given a database yet; `viewId`, the view it shows the database in, `undefined` when it names none | none |
| `callout` | `kind`, one of Obsidian's 13 kinds, `note` by default; `title`, empty when it shows its kind's name; `fold`, `none`, `open` or `closed` | text, and its children inside it |
| `embed` | `pageId`, empty for a block not given a page yet; `title`, the page's title when it was embedded | none |

```text
blockContainer id="block-4"
  database databaseId="0193a5b2-0000-7000-8000-0000000000d1" viewId=undefined
blockContainer id="block-5"
  callout kind="warning" title="Mind the gap" fold="closed"
    XmlText "The callout's text"
  blockGroup                      (the blocks inside it)
blockContainer id="block-6"
  embed pageId="0193a5b2-0000-7000-8000-0000000000a1" title="Roadmap"
```

Their configs, each type's name, its props with their defaults and its content, are defined
once, in `web/src/components/editor/custom-blocks.ts`. The web app's editor makes its blocks
from them and draws them: the database as its views, inside the page, as
[the web app](/docs/architecture/web/#databases) describes; the callout as a box in its kind's
colours, its children inside it; and the embed as a card of the page it names, read with the
reader's own access. The module imports nothing, so `tools/blocknote-fixtures` imports it
too, by its path, and tests the crate against an editor with the same schema. A page opened
in an editor without one of these blocks would lose it, as y-prosemirror deletes what the
schema lacks. So the module also numbers the schema, `EDITOR_SCHEMA`, as `neon-blocks` does,
one more whenever a block type or a prop is added, or the editor comes to write what an older
one's schema does not allow, as BlockNote 0.58's table rows without cells, which an editor
before it rewrites. It is 2 since BlockNote 0.58. The web app names it when it opens a page:
the server turns away the web app's editor of an older release, which then loads the page
again, as [Real-time sync](/docs/architecture/realtime/#connecting) describes.

BlockNote does not hold a prop to the values its schema lists: pasted HTML or another client
can give a callout any `kind` or `fold`. The editor and the server both read another of
Obsidian's names for a kind, in any case, as that kind, any other `kind` as `note`, and a
`fold` that is none of the three as `none`, so such a callout shows, exports and is searched as
that, with its children.

## The model

The crate's `Document` is a list of `Block`s, each with an optional id, its type with that
type's props and content, and its children. Its JSON form, through serde, is BlockNote's own
block format:

```json
{
  "id": "block-1",
  "type": "paragraph",
  "props": { "backgroundColor": "default", "textColor": "default", "textAlignment": "left" },
  "content": [
    { "type": "text", "text": "Some ", "styles": {} },
    { "type": "text", "text": "bold", "styles": { "bold": true } },
    { "type": "link", "href": "https://example.com", "content": [{ "type": "text", "text": "a link", "styles": {} }] }
  ],
  "children": []
}
```

Blocks the editor exports deserialize into the model, and the model serializes into blocks
BlockNote takes. Reading follows BlockNote's own conversion, so a document read from Yjs is in
the form BlockNote reads it in: a line break is `\n` at the end of the text before it, runs
with the same styles are merged, and code text carries no other style and no link, as the
editor's code mark excludes them.

The crate's functions:

| Function | What it does |
|---|---|
| `read(txn, fragment)`, `read_doc(doc)` | The document a fragment holds, or why it is not one the editor writes. |
| `read_lenient(txn, fragment)` | What of the fragment reads, as the editor would show it: a block that does not read, such as one of a type the schema does not know, is left out with the blocks under it, and counted. Exports read pages so. |
| `replace(txn, fragment, document, ids)` | Replaces the fragment's blocks, keeping its top-level `blockGroup`. |
| `append(txn, fragment, blocks, ids)` | Adds blocks after the last top-level block. |
| `markdown::to_markdown(document)` | The document as markdown. |
| `markdown::from_markdown(text)` | The blocks of a markdown text, without ids. |
| `Document::plain_text()` | The words of the document, for search. Database blocks are left out, as they hold no words of their own; a mention counts as `@` and its label. |
| `Document::mentions()` | Each mention in the document's text, with the block it is in. |
| `mention_items(&txn, &fragment)` | The same mentions read from the Yjs document, each with the Yjs id of its element, which tells whose change wrote it. |
| `markdown::inline_from_markdown(text)` | The inline content of a comment's markdown: text, styles, links and mentions, block syntax kept as text. |
| `anchors::resolve(txn, fragment, anchors)` | Where each inline thread's relative positions are now: the block its range starts in, or that it is detached. |
| `anchors::block_anchor(txn, fragment, id)` | Relative positions over the whole text of one block, for a thread on it. |
| `diff::diff(before, after)` | Each block of two documents compared: the same, changed, added or removed, in the later one's order, the earlier one's removed blocks where they were. `diff::Summary` counts them, for a page's history. |
| `Document::files()` | Each image, video, audio and file block with the URL of the file it shows, in document order. |
| `Document::map_files(map)` | Gives those blocks the URLs `map` returns, as exports and imports rewrite their links. |
| `Document::links()` | The target of each link of the text, in blocks and table cells, in document order. Mentions are not links. |
| `Document::map_links(map)` | Gives those links the targets `map` returns, as exports and imports rewrite them. |

Writing gives each block without an id one from the `IdSource` it is passed, parents before
their children. The crate has no source of randomness of its own. The server passes one that
makes random ids, and tests pass a `SequentialIds`, which counts `block-1`, `block-2` and on,
so what they write is the same on every run. Writing a document and reading it back gives the
same document.

### Files

An image, video, audio or file block keeps its file's URL in its `url` prop, and its name in
`name`. A file uploaded to the server is kept there as the path the server reads it at,
`/api/v1/files/<id>`, on the same origin, so the editor loads it with the reader's session
and the rules see every read; a URL of another site is a file the block only links to. The
crate does not tell the two apart: the server finds its own files by their paths in the
blocks `Document::files()` lists and in the links of the text `Document::links()` lists,
records them with each snapshot, and rewrites them as paths inside a zip on export and back
on import. Nothing in the schema changes for them, so
BlockNote's own image, video, audio and file blocks hold them, and the fixtures' `file-blocks`
and `file-links` samples test them with such paths.
[Attachments](/docs/guides/attachments/) covers uploading and serving them.

## Markdown

Markdown is how content comes in and goes out: imported files, exported pages, and what
agents read and write. The crate writes GitHub-flavoured markdown, and reads it with
pulldown-cmark with GitHub's tables, strikethrough and task lists, and its math and wikilinks,
which it keeps as written. It is Neon's dialect, version 2, which [Neon
markdown](/docs/reference/markdown/) describes for clients; the crate's `MARKDOWN_DIALECT`
holds the version.

| Block or style | Markdown |
|---|---|
| paragraph | its text; a line break is `\` at the end of a line |
| heading | `#` to `######` |
| bullet list item | `- item` |
| numbered list item | `1. item`, counting up from the list's `start`, at most 999999999, the most CommonMark reads |
| check list item | `- [ ] item`, `- [x] item` |
| toggle list item | `:::toggle Title`, its children, `:::` |
| toggleable heading | `:::toggle ## Title`, its children, `:::` |
| quote | `> text`, holding its children unless the first is a paragraph |
| code block | a fenced block, its language as the info string, which reads back as the info string's first word |
| divider | `---` |
| table | a pipe table whose first row is the header |
| image | `![name](url "caption")` on a line of its own |
| video, audio, file | `:::video [name](url "caption")`, `:::audio ...`, `:::file ...` |
| database | `:::database <databaseId>`, or `:::database <databaseId> view=<viewId>` when the block names a view |
| callout | `> [!kind]`, `+` or `-` when it folds, and its title; its text, then its children after a line of `>` alone |
| embed | `![[Title]]{page:<pageId>}` on a line of its own |
| bold, italic, strikethrough | `**bold**`, `*italic*`, `~~strike~~` |
| highlight, a `yellow` background | `==highlight==` |
| underline | `<u>underline</u>` |
| inline code | `` `code` `` |
| link | `[text](url)` |
| mention | `@[Ada Lovelace](user:<id>)`, `@[Roadmap](page:<id>)` |

This markdown has a version, which `GET /api/v1/whoami` and the MCP `whoami` tool give as
`markdown_dialect`, now 2. It grows by one whenever the same markdown comes to mean other
blocks, or the same blocks come to be written otherwise, so a client that keeps pages as
markdown knows when its copies were read by other rules than the server's now. Version 2
added callouts, highlights and embeds, and keeps math and wikilinks as written.

Children nest under list items, by indentation, under toggles, and in callouts. Where
CommonMark would not read a style's delimiters as meant, as in `a**(b)**c`, the writer uses
`<strong>`, `<em>` or `<del>` instead, and `<mark>` for a highlight. It checks each line by
parsing it.

Math, `$…$` and `$$…$$`, and wikilinks, `[[…]]`, read as the text they are written with,
backslashes and all, and are written back as they are. Math over several lines, as display
math with `$$` on lines of its own, holds line breaks, which the writer ends its lines with
alone, without `\`, where the lines read back as the same math. Elsewhere the writer escapes `[`, `]`,
`$`, `==`, and `#` at a line's start only where they would read as syntax: it writes a line
with them as they are, reads the line back, and escapes them when it does not read as the same
content. So Obsidian's tags, footnotes, block references, comments and task states come back
unchanged. A paragraph that is `![[Title]]` alone is text to the crate; the server, which
knows the pages, makes it an embed of the one page of that title its writer sees, through
`neon_blocks::embeds`. A table column whose cells share a centre
or right alignment gets that alignment, and reading a table gives its cells their column's.

### The extension

Markdown has no syntax for toggles, for video, audio and file blocks, or for databases. A
line of three colons and a name opens one:

```markdown
:::toggle A toggle's title, with **styles**

Its children: any markdown, other toggles too.

:::

:::toggle ## A toggleable heading
:::

:::video [demo.mp4](https://example.com/demo.mp4 "A caption")

:::database 0193a5b2-0000-7000-8000-0000000000d1 view=0193a5b2-0000-7000-8000-0000000000e1
```

- `:::toggle` takes the rest of its line as the title, parsed as markdown. A heading there
  makes a toggleable heading of its level, anything else a toggle list item.
- The toggle's children follow, until a line of colons alone closes it. The end of the list
  item, quote or document the toggle is in also closes it, so a missing `:::` loses nothing.
- `:::video`, `:::audio` and `:::file` take one link: its text is the file's name, its target
  the URL, and its title the caption.
- `:::database` takes the database's id, then `view=` and the view's id. The writer leaves out
  the database's id when it is empty and `view=` when the block names no view. An id that
  holds anything but ASCII letters, digits, `-`, `_`, `.` and `~` is percent-encoded, as in
  `50%25`, so a UUID is written as it is and any id comes back the same. Any other word on the
  line makes it text.
- A line of colons that closes nothing is text, and so is a line that starts with an escaped
  colon, `\:::`. The writer escapes text that would otherwise read as the extension.

A renderer that does not know the extension shows the lines as text, with the links still
links.

### Mentions

A mention is inline content of the type `mention`, an atom the editor draws, with three
props:

| Prop | What it holds |
|---|---|
| `kind` | `user`, for a person, an agent or an integration, or `page`. |
| `target` | The id of whom or what it names. |
| `label` | The name or title it was written with, shown when the app knows no better. |

```json
{ "type": "mention", "props": { "kind": "user", "target": "0193a5b2-1c4d-7e8f-a1b2-c3d4e5f60718", "label": "Ada Lovelace" } }
```

In markdown it is a link with `@` before it and a target of its own scheme, `user:` or
`page:`. The label is the link's text, escaped as any text is; a mention takes no styles.
`\@` before a plain link to such a target keeps it a link, and the writer escapes an `@` that
would otherwise read as a mention so. A renderer that does not know the extension shows a
link with an `@` before it.

Mentions are what [tells people](/docs/guides/comments-and-mentions/#whom-a-mention-tells):
the server reads them from a page's blocks as it saves a snapshot, and from a comment's
markdown as it is saved.

### Block ids

Markdown can name blocks too, for those that edit a page by its blocks, such as
[agents over MCP](/docs/guides/agents-over-mcp/#block-ids). Each block's lines then follow a
line `<!-- block <id> -->` at the block's level, the id percent-encoded as a database's is.
Every block with an id gets one, empty paragraphs included. Reading markdown drops those
lines wherever they stand but in code, before it parses the rest. Markdown written with them
reads as the same blocks as without them, and a numbered list named item by item stays one
list. The exception is a line with no lines of the block after it, followed by a blank line,
another such line or the end of what holds it: it reads as the empty paragraph it names, so
empty paragraphs come back too. A test writes every fixture with its ids and checks just
that.

### What markdown loses

Markdown cannot hold everything a page can. Writing drops:

- block ids;
- text and background colours, of blocks and of text, but for a highlight's `yellow`
  background;
- text alignment, but for a table column's;
- empty paragraphs;
- the nesting of children under blocks other than list items, toggles, quotes and callouts,
  and under a quote whose first child is a paragraph, which are written after their parent at
  its level;
- the styles of a callout's title, which is plain text, links and mentions in it reading as
  their text, and the other name its kind was written with, such as `tldr`;
- a link without text, which the editor cannot hold either;
- the words of a code block's language after its first, as in `c sharp`, since the info
  string's first word is the language;
- tables' column widths, header columns, spans and cell colours, and a table without a header
  row, which comes back with its first row as the header;
- images' and videos' preview widths, and whether a file shows a preview;
- a numbered list item that restarts at 1 right after another numbered list;
- whitespace at the edges of bold, italic, strikethrough and highlighted text, which moves
  outside the style.

Everything else comes back as it was; a carriage return in text is written `&#13;`, so it
stays one. Reading what was written and writing it again gives the same markdown, so a page
that goes out and comes back changes at most once. Reading markdown, a soft line break is a
space, as CommonMark has it. Raw HTML other than the tags above stays
text, and an image inside a paragraph splits it, since images are blocks.

Blocks read from markdown nest at most 32 levels deep. A quote or list item that would be
deeper is left out, its content read at its parent's level; a toggle, quote or list item at
the 32nd level holds no children, which follow it there instead; and a line that starts with
more than 33 quote or list markers reads the rest as text. An import reads such markdown that
way, while what callers send refuses it: a new page's markdown and the edits of the markdown
API and [MCP](/docs/guides/agents-over-mcp/#editing-a-page) answer `invalid_input`, and an
[incoming webhook](/docs/guides/webhooks/#the-payload) `invalid_payload`.

## Anchors

An inline thread of comments keeps two Yjs relative positions, the start and the end of its
range, as `Y.encodeRelativePosition` writes them, and the text it was made on. A relative
position names a character, the one at the start and the one after the end, by its Yjs id,
so a range moves with its characters as text is typed or deleted around it, and two people's
edits merge without moving it. y-prosemirror makes them from the editor's selection;
`yrs`'s `StickyIndex`, Yjs's encoding, reads them in Rust.

`anchors::resolve` reads where a range is now in the page's document, live or saved, as the
comments are listed: the block its start is in, by the editor's own counting of positions,
or `detached` when either end no longer resolves or the range holds no character, every one
deleted. Detached threads keep their text and their comments. A test edits two copies of a
document at once, merges them, and checks that every range covers the same characters as
before.

## Edits in place

The crate also edits a page's Yjs document in place, for the server's tools. Its edits are:

- adding blocks at the end, before the empty paragraph the editor keeps last, or right after
  a block;
- replacing a range of sibling blocks;
- replacing text within one line of a block's text, table cells and code included, the
  replacement taking the styles of the first character it replaces. It replaces at most
  10000 times, rewrites each text node in one pass, and refuses replacements that would add
  more text than the room it is given;
- replacing the whole body. A block that writes the same markdown as one of the new ones, in
  order, stays, with its id, colours and whatever is typed in it. Blocks compare as markdown
  shows them: the children of a paragraph and the other blocks markdown cannot nest under
  compare one by one after it, and stay while it does. So the body read with its ids and
  sent back unchanged changes nothing. The server reads `![[Title]]` alone before the crate
  edits, so through it such a paragraph may become an embed once its title names a page;
- restoring a version of the page, which makes the page hold exactly the version's blocks,
  ids, props and nesting included. Each level is matched with the version's by the blocks'
  ids, a longest common sequence of them, and blocks without ids by what they hold. A block
  both have stays where the version has it, its content element written anew only when its
  type, props or content differ, and its children are restored a level down; the page's
  other blocks go, and the version's are written in with their ids.

Comparing two versions, `diff`, matches blocks the same way, so a block whose text changed
shows as changed, and one moved under another as removed and added.

Each edit changes only what it names, in one transaction, so it merges with what others type
meanwhile. It checks what it needs before it changes anything. Offsets in text count as the
document does, in bytes or UTF-16 units. A group of children left empty goes, since the
editor's schema has no empty ones, and a page left without blocks gets an empty paragraph.

## Tested against BlockNote

`tools/blocknote-fixtures` is a small Bun project that runs BlockNote's server-side editor,
`@blocknote/server-util`, with the editor's schema: the default blocks, and the app's own made
from the configs in `custom-blocks.ts`. It pins `@blocknote/core`, `@blocknote/react` and
`@blocknote/server-util` to 0.58.0, with `yjs` 13.6.33 and `y-prosemirror` 1.3.7, and the web
app's editor takes the same versions, with `@blocknote/shadcn` at 0.58.0 too. The fixtures live in
`crates/blocks/tests/fixtures`:

```mermaid
flowchart LR
  corpus["markdown/*.md, blocks/*.json"] -->|BlockNote| bn["blocknote/: updates and blocks"]
  bn -->|the neon-blocks tests| rust["rust-out/: updates, blocks, markdown"]
  rust -->|BlockNote| checked[loaded and compared]
```

- The corpus is markdown that BlockNote's parser and the crate's should agree on, and blocks in
  BlockNote's JSON for what markdown cannot carry, among them the app's database block, which
  BlockNote's parser never makes. Together they cover every block type of the editor's schema
  and every style.
- BlockNote turns each sample into a Yjs update, `blocknote/<name>.yjs`, and the blocks it
  reads back from it, `blocknote/<name>.json`. Block ids count up in document order and the
  Yjs client id is fixed, so the files are the same on every run.
- The crate's tests read each update with yrs and expect BlockNote's blocks, parse each
  markdown sample and expect what BlockNote's parser made of it, and write each document and
  read it back.
- The tests also write `rust-out/`: the update the crate writes for each document, its blocks
  as JSON, and its markdown, and the update and blocks of what each case of the markdown
  round-trip corpus, `crates/blocks/tests/corpus`, reads as. The fixtures tool loads each
  update in BlockNote, checks the ProseMirror document against the schema, expects the blocks
  in the JSON, and compares the update's structure with the one BlockNote writes for the same
  blocks.
- The web app's editor tests open `blocknote/tables.yjs` and `rust-out/tables.yjs` as a page,
  in the live editor with its collaboration, and expect it to write nothing as it loads them,
  rows without cells included. `EDITOR_SCHEMA` rests on that: an editor that rewrote such a
  table as it loads it would rewrite it for everyone, as BlockNote before 0.58 does.
- The corpus is plain markdown with a manifest, which a client of the dialect can copy: each
  case reads and writes back byte for byte, its other forms come back in the dialect's, and
  together they hold every block type and style. [Neon markdown](/docs/reference/markdown/#the-corpus)
  describes it.

`make blocks-check` runs both directions and fails when any fixture is stale, and `make
check` includes it. After a change to the corpus, the crate, the app's block configs or the
BlockNote version, `make blocks-fixtures` rewrites the fixtures, BlockNote's first and then the
crate's from them, and CI runs the block fixtures job on a change to any of them.
Dependabot bumps the tool's packages in the same pull request as the other JS projects'; CI's
block fixtures job fails on it until the fixtures are rewritten on that branch. A test in
`scripts/`, which `make web-check` and `make blocks-check` run, fails while the web app's
`@blocknote/*`, `yjs` or `y-prosemirror` is not the version the tool pins, so a pull request
that moves the editor alone, or the tool alone, fails too.
