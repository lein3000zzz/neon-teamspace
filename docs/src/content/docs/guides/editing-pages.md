---
title: Editing pages
description: The page trees in the sidebar, making, moving and sharing pages, a page's icon, cover, title and style, the live editor, importing and exporting markdown, and the trash, in the web app.
---

This page is about the web app's pages for pages: the trees in the sidebar, a page's header,
its content in the live editor, importing and exporting, sharing and the trash. [Pages](/docs/guides/pages/) has the
rules behind them and the API they call, and [Permissions](/docs/reference/permissions/#pages)
the table of who may do what.

The app shows each person only the controls that work for them: someone who views a page
gets no way to rename it, and a guest no way to share. The server decides in the end. When
it refuses something, because access changed since the page loaded, the app says so and
reads the page again.

## The sidebar

Under the workspace switcher, the sidebar lists a workspace's pages in sections:

| Section | What it holds |
|---|---|
| **Favorites** | The pages marked as favorites, in your order. Shown while there are any. |
| **Teamspaces** | Each teamspace you are in, with its pages under it as a tree. |
| **Private** | Your private pages, which nobody else sees. Not for guests, who have none. |
| **Shared with you** | Pages shared with you from places you do not otherwise reach, with the pages under them. Shown while there are any. For a guest, it is everything. |

**Search**, at the top with **Home**, opens the [quick search](/docs/guides/search/#in-the-web-app),
as **⌘K** or **Ctrl+K** does anywhere. **Inbox** opens your [inbox](/docs/guides/inbox/), with
the number unread beside it, and **Trash** the [trash](#the-trash). On a phone the sidebar is
a drawer, opened from the button at the top left.

Each page is a row: the arrow before it opens and closes the pages under it, the title opens
the page, and the row's buttons add a page inside it and open its menu. A database shows with
a table's glyph; its rows are in its views rather than the tree, and nothing else goes under
it. [Databases and boards](/docs/guides/databases-and-boards/) is about them. A teamspace's row
folds its tree away the same way, and it stays folded in that browser, after a reload too,
until you unfold it. On a computer the buttons show over the end of the title as the pointer
passes over a row or the keyboard reaches it. On a touch screen they always show, beside it:
a page's row has its menu alone there, with **Add a page inside** in it, and a title too long
for one line takes two. Opening a page opens the pages above it in the tree, so it shows
there.

## Making a page

| Where | Makes |
|---|---|
| **+** on a teamspace's row | A page at the top of that teamspace. |
| **+** on a page's row, or **Add a page inside** in its menu, the one way on a touch screen | A page inside that page. |
| **+** beside **Private** | One of your private pages. |
| **New private page** on the workspace's home | The same. |
| **New page** on a teamspace's page | A page at the top of the teamspace. |

A new page is Untitled and goes last among its siblings. It opens with the cursor in its
title, ready to type.

## A page's menu

| Item | What it does | Who sees it |
|---|---|---|
| **Rename** | Turns the row's title into a field: Enter or leaving it saves, Escape puts the old title back. | Those who edit the page. |
| **Add a page inside** | Makes a page inside it. | Those who edit it. |
| **Add a database inside** | Makes a [database](/docs/guides/databases-and-boards/) inside it, a page of its own. | Those who edit it. |
| **Add to favorites**, **Remove from favorites** | Marks it, or takes the mark away. | Everyone who sees it. |
| **Share…** | Opens [sharing](#sharing). | Those who edit it, but not guests. |
| **Move to…** | Opens the list of places it can go. | Those who edit it. |
| **Move up**, **Move down** | Swaps it with the sibling before or after it. | Those who edit it, while there is such a sibling. |
| **Import into this page…** | Imports a markdown file or a zip of them under it; see [Importing and exporting](#importing-and-exporting). | Those who edit it. |
| **Export as markdown**, **Export with subpages** | Saves it as a `.md` file, or with the pages under it as a zip. | Everyone who sees it. |
| **Move to the trash** | Moves it, with the pages under it, to the [trash](#the-trash). | Those who edit it. |

The page's own header has the same menu, but for renaming in place and the moves up and
down, which only make sense in the tree.

## Moving pages

With a mouse, drag a page's row and drop it:

- on the top or bottom edge of another row, to place it before or after that page;
- on the middle of a row, to put it inside that page, last;
- on a teamspace's row or on the **Private** heading, to put it at the top of that space, last.

Where it would land lights up as it passes. A page never drops under itself or one of its
own subpages, and only lands where you may add pages.

**Move to…** does the same from the keyboard or on a touch screen. It lists the top of each
teamspace you are in, your private pages, and every page you edit, but the page itself and
the pages under it. Type to narrow the list, then pick a place. **Move up** and **Move down**
reorder a page among its siblings. A move takes the pages under the page along, and they take
their access from where they land.

## A page's header

Above the page, the way down to it: its teamspace, or **Private**, then each page above it
you can see. A guest's starts at the page shared with them. Beside it are the state of the
[live connection](#the-live-connection), **Comments**, which opens the page's
[comments](/docs/guides/comments-and-mentions/#in-the-web-app) beside it, **History**, the
favorite star, **Share**, the **Style** menu and the page's menu. **History** opens the page's
earlier versions, to see what changed since one and to restore it, as
[Page history](/docs/guides/history/#in-the-web-app) describes.

| Part | What it does |
|---|---|
| **Cover** | **Add cover** picks one of 14 presets drawn from the theme: the accent, eight hues and four gradients. Each follows the reader's palette and mode, so it suits both light and dark. **Upload an image** makes an image of yours the cover instead, kept with the page as its [attachments](/docs/guides/attachments/#covers) are. **Change cover** picks another or removes it. |
| **Icon** | **Add icon** opens a picker of emoji, by category or searched by name, which come with the app, so nothing is fetched elsewhere. A short text works too, up to 16 characters. The icon also shows in the sidebar and the way down to the page. |
| **Title** | Typed in place. The sidebar shows it as it is typed, and it is saved once typing pauses, or as you leave it. Enter goes on to the page's content. A page without a title shows as Untitled. |
| **Style** | The page's font, Default, Serif or Mono, as in Notion; small text, a step down; and full width, which lets the page take the whole width beside the sidebar. It holds for everyone who opens the page. |

Someone who only views a page sees its header without the ways to change it, and a line
that says they can view it.

## The editor

A page's content is blocks, edited with [BlockNote](https://www.blocknotejs.org/):
paragraphs, headings, lists, to-dos, toggles, quotes, code, tables and more. Type `/` for the
menu of blocks, or the usual markdown shortcuts, such as `#` and a space for a heading or
`-` and a space for a list. **Database**, in that menu, makes a database inside the page, with
its views shown where it was typed; see [Inside a
page](/docs/guides/databases-and-boards/#inside-a-page). **Callout** and **Embedded page**
are below; see [Callouts](#callouts) and [Embedded pages](#embedded-pages). A colon that starts a word, followed
by a letter, opens a menu of emoji to narrow by name, such as `:rocket`; a colon inside a word
or a number, as in `15:00` or `https://`, opens nothing. Select text for its formatting
toolbar. The handle beside a block drags it or opens its menu. On a touch screen, a toolbar
above the keyboard does both; see [On a phone or a tablet](#on-a-phone-or-a-tablet).

Everyone with the page open edits the same document at once. Each change reaches the
others as it is made, and each person's cursor shows to the others in that person's own
colour, with their name while they type. The people with the page open show as dots beside
the connection's state.

### Callouts

**Callout**, in the `/` menu, puts in a box that stands out from the text around it, as
Obsidian's callouts do. A callout has one of 13 kinds, each with its own icon and colour in
every palette, light and dark: Note, Abstract, Info, To do, Tip, Success, Question, Warning,
Failure, Danger, Bug, Example and Quote.

- Its icon opens a menu of the kinds, and of how it folds: **Always open**, **Folds, open at
  first** or **Folds, closed at first**. A callout that folds has an arrow after its title
  that shows and hides its content. Whether it is open is yours alone; how it starts holds
  for everyone.
- Its title is typed in place, after the icon. Enter or leaving the field keeps it, and
  Escape puts it back. Without a title, the callout shows its kind's name.
- Enter in its text starts a block inside it, and Enter in an empty block inside it takes that
  block out, after the callout.

In markdown, a callout is Obsidian's: `> [!warning]- Title`, then its text and the blocks
inside it, each line after `> `. [Neon markdown](/docs/reference/markdown/#callouts) has the
details.

### Highlights

**Highlight**, in the formatting toolbar, gives the text selected a yellow background, or
takes it off, as the text colour menu's yellow background does. In markdown, highlighted text
is `==highlighted==`, as Obsidian writes it.

### Embedded pages

**Embedded page**, in the `/` menu, shows another page in this one, as a card: its icon, its
title and the start of its text. Type in the card's field to find a page by its title, and
pick one. A click on the card opens the page. Each reader sees the page as it is now, and a
page they may not see shows as **No access**, whatever the card showed someone else.

In markdown, an embedded page is `![[Title]]{page:<id>}`. A line `![[Title]]` alone, as
Obsidian embeds a note, embeds the page of that title when it comes through the API, MCP or
an import; see [Neon markdown](/docs/reference/markdown/#page-embeds).

### The live connection

| State | What it means |
|---|---|
| **Connecting** | The page's content is on its way. Nothing can be typed until it arrived, so the first keystrokes never land in an empty copy. |
| **Connected** | In sync: what you type is saved, and others see it at once. |
| **Read-only** | In sync, and you can view the page but not change it. Others' changes still show as they make them. |
| **Reconnecting** | The connection dropped, or the server asked the browser to slow down because it fell behind or sent too much, and it is tried again, after a pause in the second case. Changes made meanwhile are kept in the browser and sent once it is back; closing the tab before then loses them. |
| **Disconnected** | The server ended the connection for a reason trying again would not cure. The editor stops taking input, a notice says why, and the app reads the page again. **Reconnect** opens the page afresh, from what the server saved. |

When your access changes while the page is open, the editor follows at once, without
reconnecting: someone whose share now only lets them view gets a read-only editor and
header, and one who may edit again gets them back.

**Disconnected** comes with one of these:

| Notice | Why | What was typed and not yet saved |
|---|---|---|
| Your session ended | You signed out elsewhere, or your session expired or was revoked. The app takes you to sign in. | Lost. |
| You can no longer see this page | It went to the trash, a share was removed, or you left its teamspace. The page then shows as not found. | Lost. |
| You may only view this page now | You typed while your access was changing to view. | Lost: the server refused it. |
| The last change is too large | One change was larger than the server takes at once, 4 MiB, or would make the page larger than it keeps, 16 MiB. | Lost, with that change. |
| An error | The server could not read what the browser sent. | Lost. |

A paste that would be larger than the server takes is refused before it reaches the page,
with a notice; paste it in parts, or [import it](#importing-and-exporting) as a markdown
file. The server's own limits are in [Real-time sync](/docs/architecture/realtime/#limits).

The editor connects to `/ws/pages/{id}` on the same origin as the app, over `wss:` when the
app is served over HTTPS. Browser tabs never sync with each other directly: every change
goes through the server, which checks what each person may do. The names and colours of
others' cursors come from the server, which says who each connection is, so nobody shows
under another person's name.

## Importing and exporting

Markdown comes in and goes out:

- **Import into this page…**, in a page's menu, **Import** on a teamspace's page, and **Import
  markdown** on the workspace's home take a `.md` or `.markdown` file, or a `.zip` of them,
  up to 32 MiB. A file becomes a page, and a zip becomes pages, each folder a page with the
  pages of its files under it, and the images and other files its pages link to become their
  [attachments](/docs/guides/attachments/). The dialog then links to what it made and lists
  what of a zip it left out, such as a file no page links to.
- **Export as markdown** and **Export with subpages**, in a page's menu, and **Export** on a
  teamspace's page save a `.md` file or a zip of them.

[Import and export](/docs/guides/import-export/) has how a zip becomes pages, what markdown
keeps of a page, and the limits.

## Sharing

**Share**, in a page's header or its menu, opens the page's shares:

- **Share with someone** picks a person in the workspace and what the share gives, **Can
  view**, **Can comment** or **Can edit**, and adds it.
- Each share on the page itself has its access, which changes on the spot, and **Remove**.
- Shares set on a page above hold here too. They are listed after the page's own, with the
  page they come from, and change on that page.
- Guests are marked, as a share is all they reach in the workspace.

A share holds for the page and every page under it, and only ever adds to what someone may
do. A guest finds what is shared with them under **Shared with you**.

## The trash

**Move to the trash** takes a page out of the trees with every page under it. The sidebar
says so, with **Undo** to bring it back at once. Opened while it is in the trash, a page
says so too, to those who edit it, with **Restore** and **Delete for good**.

The **Trash** page lists the pages in the trash you could edit, latest first. A page that
went with the pages under it stands for them, and restoring it brings them all back. **Delete
for good** asks first, then deletes the page and everything under it, for everyone. After 30
days in the trash, or the time `pages.trash_retention` sets, the server deletes a page
itself.

## On a phone or a tablet

Everything above works on a touch screen. The sidebar is a drawer on a phone, every row's
buttons show, and each control is a full touch target, 44 pixels or more. Pages do not drag
on a touch screen: **Move to…**, **Move up** and **Move down** do the same.

The back gesture, Android's back button or the browser's **Back** closes what is open over
the page first: the drawer, the comments, a dialog, or the page's history or a row beside its
database, the one on top first. Only then does it leave the page. Forward opens it again,
but for a question asked before a change, such as **Delete for good**, which stays closed.
Closed another way, with its button or a tap beside it, it leaves nothing for **Back** to
close, so **Back** leaves the page; and a page opened from the drawer takes the drawer's step,
so **Back** from it returns to the page under the drawer.

### The editing toolbar

Where a finger is the main pointer, the editor has no block handles to hover and no toolbar
that follows a selection. Instead, while you edit, a toolbar sits along the bottom of the
screen, on top of the keyboard, and the line you type on scrolls to stay above it. It is
there in phone and tablet browsers and in the apps alike. Its buttons, from the left:

| Button | What it does |
|---|---|
| **Block type** | Names the type of the block the cursor is in, and turns it, or every block selected, into text, a heading of level 1 to 3, a bulleted, numbered or to-do list, a quote or code. |
| **Bold**, **Italic**, **Strikethrough**, **Code**, **Highlight** | Formats the text selected, or what you type next. Each shows pressed while it is on. |
| **Link** | With text selected, asks for an address and links it; in a link, changes its address or, with **Remove link**, takes it away. An address without `https://` gets it. |
| **Indent**, **Outdent** | Nests the block under the one before it, or takes it back out. |
| **Insert** | **Mention** opens the menu `@` opens, **Image** and **File** pick one on the device and upload it into a new block, **Divider** adds a line, and **Other blocks** opens the menu `/` opens. |
| **Block menu** | **Move up** and **Move down** move the block past its neighbours, or out of the block it is nested in. **Turn into** changes its type, **Duplicate** puts a copy after it, and **Delete** deletes it. On an image, a video, audio or a file, **Replace file** picks another or links one, **Download** opens it in a new tab, and **Caption** writes its caption. |
| **Comment** | Starts a [comment](/docs/guides/comments-and-mentions/#in-the-web-app) on the text selected. |
| **Undo**, **Redo** | Undoes your last change, or puts it back. |
| **Done editing** | Puts the keyboard away, and the toolbar with it. |

**Block type**, **Insert** and **Block menu** open a row of their own in the toolbar's place;
**Back** returns to the first. The toolbar scrolls sideways where the screen is too narrow for
all of it: an end with more buttons past it fades out, with an arrow pointing that way. Taps
on it leave the cursor, and so the keyboard, where they were.

Select text as the phone does, with a long press and the handles; the toolbar's buttons then
work on the selection. A tap on an image, a file, a divider or a database selects it, for the
**Block menu** to move, copy or delete it, or to give a file its caption. The menus `/` and
`@` open, typed or from **Insert**, and the emoji menu stay above the toolbar and the
keyboard; type to narrow them, and tap an item to pick it.
A to-do's checkbox takes a tap anywhere across its line's height and the margin before it.

The toolbar follows the part of the page the screen shows, with the browser's
[VisualViewport API](https://developer.mozilla.org/en-US/docs/Web/API/VisualViewport), so it
sits on the keyboard whether the browser lays the keyboard over the page, as iOS does, or
shrinks the page for it, as Android can, and keeps its size when you zoom in. A tablet with a
mouse or a trackpad, whose main pointer is precise, gets the block handles and the formatting
toolbar instead.
