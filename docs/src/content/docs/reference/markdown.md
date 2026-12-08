---
title: Neon markdown
description: The markdown dialect the API, MCP, imports and exports speak, version 2 - every block and style, Obsidian's callouts, highlights and embeds, what stays as written, escaping, block ids, what markdown loses, and the corpus that checks a client.
---

A page's content is blocks, and markdown is how they come in and go out: what
`GET /api/v1/pages/{id}/markdown` and MCP's `read_page` give, what their edits, `create_page`
and an import take, and what an export writes. The markdown is Neon's dialect: GitHub-flavoured
markdown, a small extension for blocks markdown has no syntax for, and the parts of Obsidian's
syntax this page names. This page is for those who read or write it from outside, such as API
clients, agents and sync clients. [Page documents](/docs/architecture/documents/#markdown)
has how the server does it.

## Its version

The dialect has a version, now **2**, which `GET /api/v1/whoami` and the MCP `whoami` tool
give as `markdown_dialect`. It changes whenever some markdown comes to read as other blocks
than before, so a client that converts the dialect itself can tell whether it knows the
server's, and stop rather than mangle a note.

| Version | What it brought |
|---|---|
| 1 | GitHub-flavoured markdown, the `:::` extension, mentions and block ids. |
| 2 | Callouts, highlights and page embeds as Obsidian writes them; math and wikilinks kept exactly as written; `[`, `]`, `#`, `=` and `$` escaped only where they would read as syntax. |

Markdown written in version 1 reads the same in version 2, but for text holding math, a
wikilink, `==` or `<mark>`, and quotes that open with `[!kind]`; the server also writes some
of it with fewer escapes, so a page's
[revision](/docs/guides/agents-over-mcp/#block-ids) may change once after an upgrade.

## Blocks

| Block | Markdown |
|---|---|
| paragraph | its text; a line break is `\` at the end of a line |
| heading | `#` to `######` |
| bullet list item | `- item` |
| numbered list item | `1. item`, counting up from the list's first number |
| to-do | `- [ ] item`, `- [x] item` |
| toggle list item | `:::toggle Title`, its children, then `:::` |
| toggleable heading | `:::toggle ## Title`, its children, then `:::` |
| quote | `> text` |
| callout | `> [!kind]`, `+` or `-` when it folds, and its title; its text and children on the `> ` lines after |
| code block | a fenced block, its language as the info string |
| divider | `---` |
| table | a pipe table whose first row is the header |
| image | `![name](url "caption")` on a line of its own |
| video, audio, file | `:::video [name](url "caption")`, `:::audio ...`, `:::file ...` |
| database | `:::database <databaseId>`, or `:::database <databaseId> view=<viewId>` |
| page embed | `![[Title]]{page:<pageId>}` on a line of its own |

Children nest under list items, by indentation, under toggles, and inside callouts. The
children of other blocks follow their parent at its level. [Page
documents](/docs/architecture/documents/#the-extension) has the `:::` extension in full.

## Styles

| Style | Markdown |
|---|---|
| bold, italic, strikethrough | `**bold**`, `*italic*`, `~~strike~~`; `<strong>`, `<em>` and `<del>` where the delimiters would not parse |
| highlight | `==highlight==`; `<mark>` where the delimiters would not parse |
| underline | `<u>underline</u>` |
| inline code | `` `code` `` |
| link | `[text](url)` |
| mention | `@[Ada Lovelace](user:<id>)` for a person, an agent or an integration, `@[Roadmap](page:<id>)` for a page |

A highlight is text with a yellow background, as the editor's **Highlight** gives it. Text and
background colours of other kinds have no markdown.

## Callouts

A callout is a quote whose first line names its kind, as Obsidian writes it:

```markdown
> [!warning]- Mind the gap
> The callout's text, with **styles**.
>
> - Its children: any markdown,
> - other callouts too.
```

- The kind is one of `note`, `abstract`, `info`, `todo`, `tip`, `success`, `question`,
  `warning`, `failure`, `danger`, `bug`, `example` and `quote`, in any case. Obsidian's other
  names read as the kind they name: `summary` and `tldr` as `abstract`, `hint` and `important`
  as `tip`, `check` and `done` as `success`, `help` and `faq` as `question`, `caution` and
  `attention` as `warning`, `fail` and `missing` as `failure`, `error` as `danger`, and `cite`
  as `quote`. The writer gives the kind's own name, in lower case.
- `+` right after the brackets makes it fold, open at first; `-`, closed at first.
- The rest of the line is its title, as plain text: styles in it are dropped, and links and
  mentions read as their text. Wikilinks and math in it are kept as written, as in any other
  text. Without a title, the editor shows the kind's name.
- The lines after it, up to a line of `>` alone, are its text. The blocks after that line are
  its children.
- A kind Neon does not know, such as `[!custom]`, leaves the quote a quote, written back as it
  came.

## Page embeds

An embed shows another page in this one, as a card with its icon, its title and the start of
its text. In markdown it is a line of its own:

```markdown
![[Roadmap]]{page:0193a5b2-0000-7000-8000-0000000000a1}
```

The title is the page's title when it was embedded, a backslash before each `\`, `[`, `]` and
`|` in it. The id is written as a database's is: as it is when it is a UUID. Readers see the
page as it is now, by its id, and one they may not see shows as **No access**.

A paragraph that is `![[Title]]` or `![[Title|alias]]` alone, as Obsidian embeds a note,
embeds the page of that title when the server reads it from an edit, a new page or an import:
the one page out of the trash with that title, its case aside, that the writer may see in the
workspace. With none, or several, it stays the text it is, and so does `![[Title]]` among other
text. The server never tells of a page its writer may not see.

- One write looks up at most 100 titles, those it names first: all the operations of an edit
  together, a new page, or all the files of an import. Past them, `![[Title]]` stays text.
- Escaped, `!\[\[Title\]\]` reads as the same text, but never embeds a page, so a client can
  send such a paragraph as text. Nor does a paragraph with anything else in it, even a
  character reference such as `&#32;`.
- Such text is written back as `![[Title]]`, unescaped, as Obsidian has it. A client that
  sends it again and means it as text escapes it again. A page's markdown sent back unchanged
  with `replace_body` changes nothing but that: a paragraph that is `![[Title]]` alone becomes
  an embed once exactly one page the writer sees has that title.
- A merge reads its copy so, and its base as it is: a copy that writes the page's embeds as
  Obsidian does, without `{page:<id>}`, keeps them. A paragraph `![[Title]]` the page held as
  text when the copy was made stays text where the copy left it as it was: the same block,
  by the line naming it, or the same text, when the copy has no such lines.

## Kept as written

These are text in Neon, kept exactly as they were written, backslashes included, and written
back the same:

| Syntax | Example |
|---|---|
| Math | `$\frac{a}{b}$`, `$$\sum_{i=1}^n i$$`, and display math on lines of its own |
| Wikilinks and embeds of files | `[[Note]]`, `[[Note\|alias]]`, `[[Note#Heading]]`, `![[diagram.png]]` |
| Footnotes | `[^1]`, and `[^1]: The note.` |
| Block references | `^block-id` |
| Tags | `#tag`, at the start of a line too |
| Comments | `%%a comment%%` |
| Dataview | `` `= this.file.name` `` |
| Task states | `- [/] in progress` |

Nothing inside math or a wikilink reads as markdown. A comment's text does, so `%%*a*%%` keeps
its italic.

Math may go on over several lines, as Obsidian writes display math:

```markdown
$$
\begin{aligned}
a &= b + c \\
d &= e
\end{aligned}
$$
```

Its line breaks are line breaks of the block's text, written as line endings alone, without
the `\` other line breaks end with. Inside a quote, a callout or a list item, its lines carry
the `> ` or the indentation the block's other lines do. Where a line of it would read as
something else, such as `- a`, which starts a list, the whole is escaped as text.

## Escaping

The writer escapes a character with a backslash only where it would otherwise read as
syntax:

- `\`, `*`, `` ` ``, `<` and `~` always, `_` outside a word, and `&` before a letter or `#`;
- `[` and `]` unless they are a pair no link's target or other pair follows, outside a list
  item's `[ ]` or `[x]` and a quote's `[!kind]`;
- `==` that could open or close a highlight, and `=` next to a highlight's `==`;
- `$` where it could pair with another as math, but in the math the text holds;
- at the start of a line, what would start a block: `#` before a space, `>`, `-`, `+`, `1.`,
  a line of `=` alone and `:::`;
- in a heading, a `#` that would close it, and in a table cell, `|`.

The writer checks each line it writes by reading it back, and escapes more where it would not
read as the same text. Whitespace at the start or end of a line is written as a character
reference, `&#32;`.

## Block ids

Markdown read from the API and MCP has a line before each block naming it, at the block's
level:

```markdown
<!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->
> [!tip] A callout
> Its text
>
> <!-- block 0193a5b2-0000-7000-8000-0000000000b2 -->
> A paragraph inside it
```

Markdown sent back may keep these lines or leave them out: reading drops them. One followed by
a blank line, another such line or the end reads as the empty paragraph it names. [Agents over
MCP](/docs/guides/agents-over-mcp/#block-ids) has how edits use them.

## What markdown loses

Writing leaves out block ids, colours but a highlight's, alignment but a table column's, empty
paragraphs without their ids, the nesting of children under blocks other than list items,
toggles, quotes and callouts, a callout title's styles, links and mentions, which read as
their text, the name a callout's kind was written
with, a table's widths and spans, and whitespace at the edges of styled text, which moves
outside the style. [Page documents](/docs/architecture/documents/#what-markdown-loses) has the
whole list. Reading what was written and writing it again gives the same markdown, so a page
that goes out and comes back changes at most once.

## The corpus

`crates/blocks/tests/corpus` in the repository holds the dialect's round-trip corpus: plain
`.md` files and a `manifest.json` that lists them. Each case's `markdown` reads and writes back
byte for byte; its `input`, when it has one, is markdown written another way that comes back
as `markdown`. Together they hold every block type, every style and the syntax above. A client
that converts the dialect itself can copy the directory, check its own reader and writer
against it, and compare its `dialect` with the server's.
