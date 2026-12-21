# Changelog

What changes in each release of Neon Teamspace, for the people who run it. The server and web
images, the Compose file, the desktop and mobile apps and the Claude Code plugin share one
version, the cargo workspace's.
Versions follow [semantic versioning](https://semver.org); until 1.0.0, a minor version may
change the API or the settings in a way that needs something of you, and says so under
**Breaking changes**. [Upgrading](https://neon.lein3000.dev/docs/self-hosting/upgrading/)
covers moving an instance from one release to the next. The numbers are the pull requests that
made each change.

Each section is a release, newest first, dated the day it was tagged. Between releases, the
next one's section may say `Unreleased` instead of a date.

## 0.2.6 - Unreleased

### Breaking changes

- The server turns away the web app of 0.2.5 and older when it opens a page, before it sends
  anything of the page, as the editor's blocks are numbered 2 now. The editor of 0.2.6,
  BlockNote 0.58, leaves a table row without cells where merged cells cover the whole row,
  and the editor of 0.2.5 rewrites such a table as it loads the page, for everyone, adding
  cells that make it wider. A browser tab, or a desktop or mobile app, still running 0.2.5's
  web app, or 0.2.4's or 0.2.3's, loads the page again by itself once the server runs 0.2.6,
  so everyone with a page open sees it reload during the update. What someone typed in such
  a page while the server restarted, which the web app keeps and sends once the server is
  back, is not saved, and the reload drops it, so ask people to stop typing before the
  update. A program that opens a page's live document with an API or OAuth token is not
  turned away; if its editor is BlockNote before 0.58, it rewrites such tables too.
  For the same reason, going back to 0.2.5 takes the backup taken before the upgrade, though
  0.2.6 adds no migration. After going back by the image alone, the editor of 0.2.5 widens
  each table whose whole rows were merged under 0.2.6 as someone opens its page, and the
  server of 0.2.5 counts each row without cells as a header row, and then no column as a
  header column, in the blocks its API and MCP answer with. A 0.2.5 server takes the web app
  of 0.2.6 too, which goes on writing such rows, so everyone with a page open must then load
  it again.
- Image, video and audio blocks no longer have `showPreview`, as BlockNote 0.58 dropped it.
  The editor's button that hid a file's preview behind its name is gone, and every such block
  shows its preview, those hidden before included. Blocks in the API's and MCP's answers,
  such as a version's `blocks`, no longer carry the prop, those of versions saved before
  included.
- In a table's blocks, a row that merged cells above cover whole is `{"cells": []}`, and
  counts for neither `headerRows` nor `headerCols`. A cell merged over several columns, one
  of which has a width, is saved with `0` for a column without one, as merging cells in the
  editor already saved it, where the API, MCP and some of the editor's other changes, such
  as moving a row or column, saved none. So when such a cell is in the first row of a table
  they save from 0.2.6 on, `columnWidths` gives `0` for that column, where it gave `null`.
  A table they saved before 0.2.6 still gives `null` there.

### Changed

- The editor is BlockNote 0.58, from 0.57. Text pasted from Word, Excel or Google Sheets
  keeps more of its formatting. A heading, a list, a quote, a paragraph or a callout picked
  from the `/` menu typed at the start of a block's text turns that block into it, keeping
  the text, where it added an empty block below. A code block, a table, an image or another
  file, a divider, a database or an embed is still added below. The formatting toolbar has a
  button for inline code. Text alignment, menus and table controls follow a right-to-left
  text's direction. Screen readers tell lists as lists and announce a change of indent, and a
  page the editor takes no input on is told as a document rather than as a field to type in.
  Backspace on a phone's on-screen keyboard removes an empty paragraph, as it does on a
  keyboard. An image's rename button is now its alternative text, which the block keeps in
  `name` as before.
- Dependency updates in the web app, among them TanStack Router, Query and Virtual, Radix UI,
  lucide-react and ProseMirror's view; and in the docs, Astro 7.5 and Starlight 0.43.3.

### Fixed

- Merging every cell of a table into one gave each row a new empty cell in front of the
  merged one, so the table gained a column. It now gives one cell that spans the table.
- A table cell merged over several columns, some or all of them without a width, came back
  from a copy and paste with `NaN` widths when the API, MCP or some of the editor's own
  changes, such as moving a row or column, had saved it. They now save `0` for a column
  without a width, as the table's own tools do, or no widths when none of its columns has
  one. A cell saved so before 0.2.6 keeps the widths it was saved with, and still pastes
  with `NaN` widths.
- A web address that someone else wrote, or whose link someone took off, could become a link
  in the editor of another person who had the page open, which then wrote the link into the
  page for everyone. Only an address typed in one's own editor becomes a link now.
- A to-do of a page someone opened could not be ticked, as its checkbox was drawn while the
  editor waited for the page and stayed disabled, until someone else ticked it or the page
  was opened again; nor did an open toggle without blocks under it offer to add one. The
  other way, a to-do of a page that turned read-only still ticked on screen, though nothing
  was saved. These blocks are drawn again now as the editor starts or stops taking input.

## 0.2.5 - 2026-12-21

A fix to how the server saves a page whose document holds a block it does not read, such as
one of a type a newer editor added. Such a page kept the search text, the files and the
mentions of the last save that read it whole, so search missed what was written since, a
mention written since told nobody, and the hourly cleanup could delete a file the page still
showed. They now follow the blocks that read, without telling anyone twice of a mention whose
block stops reading for a while. The first save of such a page after the upgrade tells, late,
of the mentions saved in it meanwhile. The release adds no migration, and for an instance on
0.2.4 or 0.2.3 the upgrade is one click, after which nobody needs to reload. An instance on
0.2.2 is offered 0.2.5 directly: that click also makes 0.2.3's move, with its three
migrations, so going back to 0.2.2 takes the backup taken before, and everyone with a page
open reloads it afterwards.

### Breaking changes

No route, setting or environment variable went away or changed its meaning, no answer lost
or gained a field, and there is no new migration. What behaves differently is what **Fixed**
describes, and only on a page whose document holds a block the server does not read, which
the editor of this version does not write. No instance needs to do anything for it, but where
such pages exist, two things may show:

- Such a page's search text leaves out the block that does not read and the blocks under
  it, as `neon search reindex` already stored it. 0.2.4 kept the text of the last save that
  read the page whole, older but with those blocks as that save had them, so a search for
  words that only they held then no longer finds the page until the block reads. (#101)
- The first save of such a page after the upgrade tells everyone mentioned in its blocks
  that read since it last read whole, late, as **Upgrading from 0.2.4** says. A program that
  acts on `page.mentioned`, such as an agent, then gets events of mentions written before
  the upgrade, dated that save and with a null `actor`. (#101)

### Upgrading from 0.2.4

With the `updater` profile on, take a backup, then press **Update to** 0.2.5 in
**Admin > Settings**; nothing else is needed. The Compose file of 0.2.5 differs from 0.2.4's
only in the release its images default to, and the example files are the same, so neither
`deployments/.env` nor `deployments/server.env` needs a new variable, and there is no new
setting. Without the updater, the panel's commands do the same by hand: set `NEON_VERSION`
to `0.2.5` in `deployments/.env`, then pull and run `up -d --wait`. Either way, keep
`NEON_VERSION` set afterwards: while it is blank, the Compose file kept from 0.2.4, or from
an older release, runs that release's images. Unpacking the 0.2.5 Compose archive, which
gives the file 0.2.5's default, is optional. Then check that `GET /api/v1/meta` says 0.2.5.

The server and the web app edit pages as 0.2.4's do, so pages open during the update
reconnect once the server is back, and nobody needs to reload. As 0.2.5 adds no migration, a
0.2.4 server runs on the database as 0.2.5 leaves it: going back to 0.2.4 takes no restore,
only `NEON_VERSION` set back to `0.2.4`, then pull and `up -d --wait`.

Where pages hold a block the server does not read, the first save of each after the upgrade,
as when someone next changes it, records its text, files and mentions as **Fixed** describes.
It tells everyone mentioned in its blocks that read since it last read whole, who may see the
page, late: an inbox notification and a `page.mentioned` event dated that save, from nobody
named for a mention saved before the upgrade, and from then on they follow the page's
comments. A file taken out of such a page since it last read whole no longer counts as shown
by it, and goes as any file taken out of a page does: once no version the history keeps shows
it either, the hourly cleanup deletes it after `attachments.orphan_grace`. The server still
warns as it saves such a page, now with how many blocks did not read, and the hourly cleanup
warns too as it reads one open or with changes waiting to be saved.

An instance on 0.2.3 is offered 0.2.5 directly, and its updater installs it as it would
0.2.4. That one click also makes 0.2.4's move, which asks nothing more. 0.2.4 adds no
migration either, so going back to 0.2.3 takes no restore, only `NEON_VERSION` set back to
`0.2.3`, then pull and `up -d --wait`. The Compose file of 0.2.5 differs from 0.2.3's only in
the release its images default to, and the example files are the same. The server and the
web app of 0.2.5 edit pages as 0.2.3's do, so nobody needs to reload. Keep `NEON_VERSION` set
afterwards there too, as the 0.2.3 Compose file runs the 0.2.3 images while it is blank. The
update also brings 0.2.4's fixes, such as mail through a server that lists its extensions in
lower case, which 0.2.3 refused to send through.

An instance on 0.2.2 is offered 0.2.5 directly as well. That one click also makes the move
0.2.3's **Upgrading from 0.2.2** describes, and needs the same: read 0.2.3's **Breaking
changes** first, take a backup, and ask people to stop typing before the update and to
reload Neon after it, as the server turns away 0.2.2's web app when it opens a page. Once
0.2.3's three migrations have run, a 0.2.2 server refuses the database, so going back to
0.2.2 takes the backup taken before the upgrade, as
[Rolling back](https://neon.lein3000.dev/docs/self-hosting/upgrading/#rolling-back)
describes, and loses everything changed since. The update also brings 0.2.3's security fix:
in 0.2.2, anyone signed in, any API or OAuth token and anyone holding an incoming webhook's
address can make the server abort, so upgrade soon. An instance on 0.2.1 or 0.2.0 is offered
0.2.5 directly too, and the migrations of 0.2.2 and 0.2.3 then run as well. Read the
**Breaking changes** of 0.2.2 and 0.2.3 first, and from 0.2.0 also 0.2.1's.

### Fixed

- A page whose document holds a block the server does not read, such as one of a type a
  newer editor added, kept the search text of the last save that read it whole: each save
  left `search_text` as it was, so search missed what was written since.
  `neon search reindex` refreshed that text only while the page had changes waiting to be
  saved, and `neon search reindex --all` stored it as it was then, which later saves kept.
  Such a page's text is now saved as `neon search reindex` reads it: that of the blocks
  that read, without the one that does not and the blocks under it, and the server's
  warning says so. Pages the editor of this version writes read whole, and were never
  affected. (#101)
- Such a page likewise recorded no mention, so nobody mentioned in it since was told, and a
  new mention did not save the page early once it settled. Its mentions are now those of
  the blocks that read, and a mention in the blocks left out tells nobody until it reads.
  Whoever was mentioned before stays recorded while a mention in the page may name them, as
  one the server does not read still does by its target, whatever its kind, so nobody is
  told twice of a mention whose block stops reading for a while. A mention whose target the
  server cannot read could name anyone: while the page holds one, everyone mentioned before
  stays recorded, and a mention removed and written again meanwhile tells nobody again.
  After the upgrade, the first save of a page that has not read whole for a while tells
  everyone mentioned in its blocks that read since then, late, and for a mention saved
  before, without saying who wrote it. (#101)
- The files such a page shows likewise stayed those of the last save that read it whole. A
  file added since in a block that reads counted as shown only while the page was open, had
  changes waiting to be saved, or a kept version showed it, and one added in a block the
  server does not read, or under one, not even then, after which the hourly cleanup could
  delete it; a file removed since was not cleaned up while the block stayed. A save, and the
  cleanup's read of a page open or with changes waiting, now count those of the blocks that
  read and every file the blocks left out name, so a file shown in a block the server does
  not read is kept too. (#101)

## 0.2.4 - 2026-12-12

Fixes to how a release is installed and shipped. The commands that download a release's
Compose archive stop at a failed download, the archive gets build provenance as the apps'
files do, and a release candidate's apps are built as the candidate's version, so that an
app installed from one is offered its release. The release also moves lettre, the mail
library, past five advisories, none of which puts Neon's mail at risk, and with it Neon reads a
mail server's extensions in any case. It adds no migration, and for an instance on 0.2.3 the
upgrade is one click. An instance on 0.2.2 is offered 0.2.4 directly: that click also makes
0.2.3's move, with its three migrations, so going back to 0.2.2 takes the backup taken
before, and everyone with a page open reloads it afterwards.

### Breaking changes

No route, setting or environment variable went away or changed its meaning, no answer lost
or gained a field, and there is no new migration. One thing behaves differently, and only in
a release candidate's apps, so no instance needs to do anything for it:

- A release candidate's apps are built as the candidate's own version, as **Changed** says.
  An app installed from `0.2.4-rc.1`, say, reports `0.2.4-rc.1`, where a candidate's apps
  reported the version of the release the candidate rehearses, and a candidate's `.deb` and
  `.rpm` give their package `0.2.4~rc.1` rather than `0.2.4`. The files' names carried the
  candidate's version before as well, and a release's own apps are built as they were. (#97)

### Upgrading from 0.2.3

With the `updater` profile on, take a backup, then press **Update to** 0.2.4 in
**Admin > Settings**; nothing else is needed. The Compose file of 0.2.4 differs from 0.2.3's
only in the release its images default to, and the example files are the same, so neither
`deployments/.env` nor `deployments/server.env` needs a new variable, and there is no new
setting. Without the updater, the panel's commands do the same by hand: set `NEON_VERSION`
to `0.2.4` in `deployments/.env`, then pull and run `up -d --wait`. Either way, keep
`NEON_VERSION` set afterwards: while it is blank, the Compose file kept from 0.2.3, or from
an older release, runs that release's images. Unpacking the 0.2.4 Compose archive, which
gives the file 0.2.4's default, is optional. Then check that `GET /api/v1/meta` says 0.2.4.

The server and the web app edit pages as 0.2.3's do, so pages open during the update
reconnect once the server is back, and nobody needs to reload. As 0.2.4 adds no migration, a
0.2.3 server runs on the database as 0.2.4 leaves it: going back to 0.2.3 takes no restore,
only `NEON_VERSION` set back to `0.2.3`, then pull and `up -d --wait`.

An instance on 0.2.2 is offered 0.2.4 directly, and its updater installs it as it would
0.2.3. That one click also makes the move 0.2.3's **Upgrading from 0.2.2** describes, and
needs the same: read 0.2.3's **Breaking changes** first, take a backup, and ask people to
stop typing before the update and to reload Neon after it, as the server turns away 0.2.2's
web app when it opens a page. The new server applies 0.2.3's three migrations as it starts,
`page_changes`, `client_refs` and `oauth_refresh_grace`, which together take well under a
second. Once they have run, a 0.2.2 server refuses the database, so going back to 0.2.2
takes the backup taken before the upgrade, as
[Rolling back](https://neon.lein3000.dev/docs/self-hosting/upgrading/#rolling-back)
describes, and loses everything changed since. Keep `NEON_VERSION` set afterwards: while it
is blank, the 0.2.2 Compose file runs the 0.2.2 images, and a 0.2.2 server does not start on
the migrated database. The update also brings 0.2.3's security fix: in 0.2.2, anyone signed
in, any API or OAuth token and anyone holding an incoming webhook's address can make the
server abort, so upgrade soon.

An instance on 0.2.1 or 0.2.0 is offered 0.2.4 directly as well, and the migrations of 0.2.2
and 0.2.3 then run too. Read the **Breaking changes** of 0.2.2 and 0.2.3 first, and from
0.2.0 also 0.2.1's.

### Changed

- A release candidate's apps are built as the candidate's own version, such as `0.2.4-rc.1`,
  which they report and their files' names carry, where they reported the version of the
  release the candidate rehearses. The apps rank a candidate below its release, so an app
  installed from a candidate is offered that release once it is out, as an app of an older
  release is. A candidate's `.deb` and `.rpm` give their package the version `0.2.4~rc.1`,
  which the system's package manager ranks below `0.2.4` too. (#97)
- lettre moves from 0.11.24 to 0.11.26 in the server, and with it email-encoding from 0.4.3
  to 0.4.4, for RUSTSEC-2026-0665 to RUSTSEC-2026-0669, none of which puts Neon's mail at risk.
  Under RUSTSEC-2026-0668, a CR or LF in a custom header's name could send its value under
  another header, or end the headers there; Neon's custom headers, `Auto-Submitted`,
  `List-Unsubscribe` and `List-Unsubscribe-Post`, have constant names. Under
  RUSTSEC-2026-0669, a line break in an SMTP command's argument ended the command, and the
  mail server read what followed as commands of its own; Neon greets the mail server with an
  address literal made from the connection's own IP address, such as `EHLO [172.18.0.3]`,
  sends no `VRFY`, `EXPN` or `HELP`, and passes no `MAIL FROM` or `RCPT TO` parameter of its
  own. RUSTSEC-2026-0665 is in the file transport, which the server's build leaves out, and
  RUSTSEC-2026-0667 in builds for WebAssembly, which the server never is. Under
  RUSTSEC-2026-0666, turning a body's line endings into CRLF took time that grows with the
  square of its lines; in Neon's mail, names, titles and comment excerpts are on one line,
  and the only text from someone other than an admin that keeps its line breaks is a request
  to join's note, of at most 500 characters, which takes no noticeable time. (#98)
- Dependency updates: serde moves from 1.0.229 to 1.0.230, as 1.0.229 was yanked, in the
  server and the updater (#98) and in the apps (#99).

### Fixed

- The command that downloads a release's Compose archive, in the README, the install page and
  the upgrade steps, piped curl into tar. On macOS, tar took a failed download for an empty
  archive and exited 0, so the next step failed with `No such file`. The command now saves
  the archive, unpacks it only once the download succeeded and removes it after, and a failed
  download stops the commands that follow it at curl's error. The install page starts the
  stack in commands of their own, to run once `deployments/.env` has the database's password.
  An upgrade whose download fails leaves the stack on the release it runs. (#97)
- The Compose archive a release attaches had no build provenance, as the release workflow
  added it to the release's files after it attested them. It is now attested with the apps'
  files, so `gh attestation verify` checks it as it checks them. (#97)
- The browser's tab read `Neon Teamspace | Neon Teamspace` on the docs' home page, on the docs
  site and on an instance's `/docs`. It now reads `Documentation | Neon Teamspace`. (#97)
- A mail server that lists its extensions in lower case in its answer to EHLO, such as
  `starttls` or `auth plain`, is now understood, as lettre 0.11.26 reads them in any case.
  With `mail.tls` at `starttls`, its default, 0.2.3 refused to send through such a server,
  saying it does not offer STARTTLS, and with `mail.username` set it did not sign in, saying
  the server offers no sign-in or none that Neon signs in by. (#98)

## 0.2.3 - 2026-12-08

Obsidian's callouts, highlights and embedded pages, in the editor and in the markdown the
API, MCP, imports and exports speak. Beside them comes what a program needs to keep a copy
of a workspace in step, such as an Obsidian plugin that mirrors workspaces into a vault: a
listing of the pages changed since it last looked, requests it can send again safely, a
merge of a page's edited copy, and row values changed only while they are as it read them.
The release also moves serde_json past three advisories, one of which let anyone signed in,
any API or OAuth token and anyone holding an incoming webhook's address make the server
abort, so upgrade soon. It adds three migrations, so going back to 0.2.2 takes the backup
taken before. For most instances on 0.2.2, the upgrade is one click, after which everyone
with a page open reloads it.

### Breaking changes

No route, setting or environment variable went away, and no answer lost a field; the fields
answers gain are listed under **Added**. Pages are stored as before, and the upgrade
rewrites none. Five things behave differently. The first needs a word to the instance's
people before upgrading, and the next two a look wherever programs read or write pages as
markdown:

- The server turns away the web app of an older release when it opens a page, before it
  sends anything of the page, as an editor that lacks this release's callout and embed
  blocks would delete them from the page for everyone. A browser tab, or a desktop or mobile
  app, still running 0.2.2's web app can no longer open or save a page once the server runs
  0.2.3. The page says `The connection to this page ended with an error`, and **Reconnect**
  ends the same way, until the tab is reloaded. What someone typed in such a page while the
  server restarted, which 0.2.2 keeps and sends once the server is back, is never saved, and
  the reload drops it. So ask people to stop typing before the update and to reload after
  it. In the desktop apps, **View > Reload** does it; on a phone or tablet, closing the app
  and opening it again does. From 0.2.3 on, the web app loads the page again by itself when
  this happens. A program that opens a page's live document with an API or OAuth token is
  not turned away: if its editor lacks the `callout` and `embed` blocks, which
  [Page documents](https://neon.lein3000.dev/docs/architecture/documents/#block-types) lists,
  it deletes them too, as y-prosemirror deletes what its schema lacks. (#93)
- The markdown the API, MCP and imports read is now
  [Neon markdown](https://neon.lein3000.dev/docs/reference/markdown/) version 2. Most of it
  reads as before, but not all. Text between `==` pairs, such as `==this==`, or in `<mark>`,
  reads as highlighted, and a quote whose first line opens with `[!note]`, or another of
  Obsidian's callout kinds, as a callout. Math, `$…$` and `$$…$$`, and wikilinks, `[[…]]`,
  are kept exactly as written, where 0.2.2 took the backslash escapes out of them and read
  `*` and `_` in them as styles. A paragraph that is `![[Title]]` alone, in an edit, a new
  page or an import, embeds the one page of that title out of the trash that its writer
  sees, and stays text when there is none or several; escaped, `!\[\[Title\]\]`, it stays
  text. A page's markdown read earlier and sent back whole with `replace_body` turns such
  text into an embed too. (#93)
- What the API, MCP and exports write changes as well. Callouts, highlighted text, which
  0.2.2 wrote without its yellow background, and embedded pages come out in Obsidian's
  syntax, which a reader of plain GitHub-flavoured markdown shows as a quote that starts
  with `[!kind]`, as `==text==` and as `![[Title]]{page:<id>}`. `[`, `]`, `#`, `=` and `$`
  are escaped only where they would read as syntax. A page's `revision` is a hash of its
  markdown, so it may change once after the upgrade without anyone editing the page, and an
  edit sent with a `base` read from 0.2.2 then gets `409 edit_conflict` and needs a new
  read. A program that keeps markdown it read from 0.2.2 should read the pages again before
  it sends any back. `GET /api/v1/whoami` and MCP's `whoami` now answer `markdown_dialect`,
  which is 2. (#93)
- An edit of a page's markdown, `PATCH /api/v1/pages/{id}/markdown` and MCP's `edit_page`,
  now also answers with the whole page's markdown, so its answer is as large as a read of
  the page, and an agent takes the page into its context with each edit. Over REST, a
  caller with 8 answers of 256 KiB or more on their way unread gets `503 busy` with
  `Retry-After` for an edit, before it is made. (#93)
- A spent OAuth refresh token sent again no longer always ends its grant. Within 30 seconds
  of its exchange, the same client sending it again, while neither token that exchange gave
  was used, gets those two tokens again, for a client whose answer was lost on the way. That
  is a trade-off. In those 30 seconds, someone who copied the spent refresh token and sends
  it as the same client gets the tokens the client got, and the grant is not ended then,
  where 0.2.2 ended it at once. Once either new token is used, after the 30 seconds, or from
  another client, a second use ends the grant as before. No setting turns the grace off. The
  server keeps no copy of the tokens it gives again: it makes them from the spent refresh
  token and a random seed kept beside its hash, which makes nothing without that token, and
  the hourly cleanup forgets the seed once the 30 seconds passed.
  [Sending a refresh again](https://neon.lein3000.dev/docs/guides/oauth/#sending-a-refresh-again)
  has the rest. (#93)

### Upgrading from 0.2.2

With the `updater` profile on, take a backup, then press **Update to** 0.2.3 in
**Admin > Settings**, and have everyone with Neon open reload it afterwards, as **Breaking
changes** says. The Compose file of 0.2.3 differs from 0.2.2's only in the release its
images default to, and the example files are the same, so neither `deployments/.env` nor
`deployments/server.env` needs a new variable, and there is no new setting. Without the
updater, the panel's commands do the same by hand: set `NEON_VERSION` to `0.2.3` in
`deployments/.env`, then pull and run `up -d --wait`. Either way, keep `NEON_VERSION` set
afterwards. While it is blank, the 0.2.2 Compose file runs the 0.2.2 images, and a 0.2.2
server does not start on the migrated database. Unpacking the 0.2.3 Compose archive, which
gives the file 0.2.3's default, is optional. Then check that `GET /api/v1/meta` says 0.2.3.

The new server applies three migrations as it starts, before it takes requests.
`page_changes` adds a column to `pages`, `database_rows` and `page_updates`, empty in the
rows already there, with the triggers and the default that fill it in for every change from
then on. `client_refs` adds a table. `oauth_refresh_grace` adds three empty columns to
`oauth_tokens`, with a check on them. None of them rewrites a table: they change the tables'
definitions, and the check reads `oauth_tokens` once, so together they take well under a
second however much the instance holds. Once they have run, a 0.2.2 server refuses the
database, naming the migration it does not know. Going back to 0.2.2 then takes the backup
taken before the upgrade, as
[Rolling back](https://neon.lein3000.dev/docs/self-hosting/upgrading/#rolling-back)
describes, and loses everything changed since.

An instance on 0.2.1 or 0.2.0 is offered 0.2.3 directly, and its updater installs it as it
installs 0.2.2, whose migration then runs too. Read 0.2.2's **Breaking changes** first, on
full access and the connected apps' list, and from 0.2.0 also 0.2.1's, on the proxy
variables and the mail greeting.

### Added

- **Callout**, in the `/` menu, puts in a box like Obsidian's callouts. It has one of 13
  kinds, such as Note, Tip, Warning and Bug, each with its own icon and colours in every
  palette, light and dark. Its title is typed in place, and without one it shows its kind's
  name. It may fold, open or closed at first, and its icon opens a menu of the kinds and of
  how it folds. Blocks go inside it. In markdown it is Obsidian's `> [!kind]`, then `+` or
  `-` when it folds, and its title, and Obsidian's other names for the kinds, such as `tldr`
  or `caution`, read as the kind they name.
  [Callouts](https://neon.lein3000.dev/docs/guides/editing-pages/#callouts) has the rest.
  (#93)
- **Highlight**, in the formatting toolbar and the toolbar above the on-screen keyboard,
  gives the selected text a yellow background, as the text colour menu's yellow background
  does, or takes it off. Markdown writes it `==text==`, and reads `==text==` and `<mark>` as
  it. (#93)
- **Embedded page**, in the `/` menu, shows another page in this one as a card: its icon,
  its title and the start of its text. Typing in the card finds a page by its title, and a
  click on it opens the page. Each reader sees the page as it is now, and one they may not
  see shows as **No access**. Markdown writes it `![[Title]]{page:<id>}`, which reads back as
  the same embed. A paragraph that is `![[Title]]` alone, as Obsidian embeds a note, embeds
  the page of that title when it comes in through the API, MCP or an import, as **Breaking
  changes** says, and one write looks up at most 100 titles.
  [Embedded pages](https://neon.lein3000.dev/docs/guides/editing-pages/#embedded-pages) has
  the rest. (#93)
- [Neon markdown](https://neon.lein3000.dev/docs/reference/markdown/), a new reference page,
  describes the markdown for those who read or write it from outside: every block and
  style, callouts, highlights and embeds, what stays as written, such as math, wikilinks,
  footnotes, tags, block references, comments and Dataview, how it escapes, and what
  markdown loses. `crates/blocks/tests/corpus` in the repository is its round-trip corpus,
  which a client that converts the markdown itself can check its reader and writer against.
  `markdown_dialect`, in `GET /api/v1/whoami` and MCP's `whoami`, grows whenever some
  markdown comes to read as other blocks. (#93)
- `GET /api/v1/workspaces/{id}/pages` lists every page and database of a workspace the
  caller sees, flat: those in the trash too, for those who could edit them, and rows with
  `rows=true`. Each comes with its place, `title`, `icon`, `access`, `updated_at`,
  `trashed_at` and `content_seq`, the number of its content's latest change, which grows
  whenever the content changes. A listing comes in parts of up to 1000 pages, and its
  `cursor`, passed later as `changed_since`, lists only the pages changed since. When what
  the caller may see changed in between, such as a share or a role, the listing holds every
  page and says `complete: true`. MCP has the same as the new tool `list_pages`. The page
  trees, over REST and in MCP's `get_page_tree`, give each page its `updated_at` and
  `content_seq` too.
  [Listing every page](https://neon.lein3000.dev/docs/guides/pages/#listing-every-page) has
  the rest. (#93)
- Making a page, `POST /api/v1/workspaces/{id}/pages`, adding a row,
  `POST /api/v1/databases/{id}/rows`, uploading a file, `POST /api/v1/pages/{id}/files`, and
  editing a page's markdown take a `client_ref`, a key of the client's own of 1 to 64
  printable ASCII characters. The same request sent again with it within a day is not made
  again, and gets the first answer with `Idempotent-Replayed: true`. Another request with
  the same key gets `409 client_ref_reused`, and one sent while the first still runs
  `409 client_ref_in_progress` with `Retry-After`. The keys and their answers, an edit's
  without the page's markdown, are kept in the new `client_refs` table, and the hourly
  cleanup deletes them after their day.
  [Sending a request again](https://neon.lein3000.dev/docs/guides/pages/#sending-a-request-again)
  has the rest. (#93)
- An edit of a page's markdown answers the page's `markdown` with block ids as the edit left
  it, others' changes included, and `markdown_revision`, which the next edit can name as its
  `base` without a read in between. (#93)
- A new edit operation, `merge`, takes a copy of a page edited elsewhere, with the markdown
  it was made from as its `base`, and makes the copy's changes to the page as it is now,
  block by block. It is never refused for what others changed meanwhile. An edited block
  keeps its id, its colours and, while its type stays the same, the comments on its text.
  Where the copy and the page changed a block apart, the merge keeps both, the copy's
  version right after the page's, and the caller starts a comment thread on the block that
  asks someone to keep one; the answer lists each such conflict with its thread. A `base`
  that cannot come from the page gets `409 base_unrelated`. `merge` is an edit's only
  operation, over REST and in MCP's `edit_page`.
  [Merging a copy](https://neon.lein3000.dev/docs/guides/agents-over-mcp/#merging-a-copy) has
  the rest. (#93)
- Each property of a row has an etag, a short hash of its value as the caller sees it.
  `GET /api/v1/rows/{id}` and the answers to adding, changing, moving and claiming a row give
  them as `etags`, a row's markdown and MCP's `read_page` give each property its `etag`, and
  a query with `"etags": true`, over REST or in MCP's `query_database`, gives every row's.
  `PATCH /api/v1/rows/{id}`, `PATCH /api/v1/databases/{id}/rows/{unique_id}` and MCP's
  `update_row` take `expect`, the etag each property should be at. If one changed meanwhile,
  nothing changes, and the answer is `409 property_conflict` with each such property's value
  and etag now in `conflicts`. With `"partial": true`, the other values change, and the
  answer lists those left alone. The answer to a change always has `conflicts`.
  [Values someone changed meanwhile](https://neon.lein3000.dev/docs/guides/databases/#values-someone-changed-meanwhile)
  has the rest. (#93)
- A row also answers `updated_at`, when it last changed through itself or its page,
  `content_updated_at`, when its body did, and `content_seq`, the number of its body's latest
  change, as the listing gives it. The database feed's `row_created` and `row_restored`
  carry them too. (#93)

### Changed

- Changing a database's properties or views now counts as a change to the database: its
  `updated_at` and last editor move, and it comes up in **Recently changed**. A property
  change that rewrites rows' values, a new type, options removed or the property deleted,
  also moves the `updated_at` and last editor of each row it rewrote, which their
  **Last edited time** and **Last edited by** properties show. (#93)
- Dependency updates: `pin-project-lite` moves from 0.2.18 to 0.2.19 in the server and the
  apps, and `sha2` from 0.11.2 to 0.11.3 in the apps, as both earlier versions were yanked.
  (#94)

### Fixed

- A security fix. serde_json moves from 1.0.154 to 1.0.157, in the server and the apps, for
  RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659. Under RUSTSEC-2026-0650, JSON
  built around serde_json's private raw-value key got past its nesting limit of 128 and
  overflowed the stack of the thread that read it into a JSON value. The server's build has
  the `raw_value` feature this needs, and the server reads parts of request bodies that way,
  such as a row's values and a database query's filter, before it checks what the caller
  may do. So in 0.2.2, anyone signed in could make the server abort with one request well
  within the size limit, and Docker started it again until the next such request. That is
  every account, and with open registration anyone who signs up. Any API or OAuth token, an
  agent's included, could do it too with the read scope alone, and so could anyone holding an
  incoming webhook's address, with its signing secret when it has one. RUSTSEC-2026-0649, a
  raw value read from a map holding more than one JSON value, and RUSTSEC-2026-0659, an
  error message that is not UTF-8 from a map with `bool` keys, concern uses the server's own
  code does not make. (#94)
- Obsidian's syntax in a page came back from exports, the API and MCP with backslashes that
  kept Obsidian from reading it: before each `[` and `]`, so wikilinks, footnotes and task
  states such as `- [/]` read as text, and before a `#` or `=` that starts a line, so a tag
  there did too. Math lost the backslash escapes in it as it came in, read `*` and `_` in it
  as styles, and went out with each backslash doubled. Each now comes back as it was
  written, but math that came in under 0.2.2 stays as 0.2.2 kept it. (#93)
- An edit made through the API or MCP answered before it was saved, as it waited up to a
  quarter of a second to be logged with others' typing, so a server that crashed or was
  killed in that time lost an edit its caller had been told was made. An edit is now logged
  before it answers, as appended blocks already were. (#93)

## 0.2.2 - 2026-11-29

Access levels for apps that act as you over OAuth and MCP. Such an app can work in the
workspaces you tick, in every workspace of yours now and later, or with full access, which
acts as you anywhere but for a short list kept to a browser. An MCP client connected that
way picks the workspace for each call, and **Connected apps** narrows an app at once. The
release adds one migration, so going back to 0.2.1 takes the backup taken before. For most
instances on 0.2.1 or 0.2.0, the upgrade is one click.

### Breaking changes

No route, setting or environment variable went away or changed its meaning. Every connection
made before 0.2.2 keeps workspace access to its one workspace and works as it did. An MCP
client connected to one workspace is offered the same tools, each with an optional
`workspace_id` it may leave out, as **Changed** says, and the same instructions and resource
templates, and none of its calls needs anything new. One migration changes the OAuth tables,
which nothing but the server reads; **Upgrading from 0.2.1** says what it means for going
back. Two things behave differently. The first needs a look before upgrading, on an
instance whose people connect apps over OAuth:

- The consent page offers **Full access** while the new setting `oauth.full_access` is on,
  as it is by default. An app given it acts as the person anywhere on the instance, as their
  API token across the instance would. That covers every workspace of theirs, now and later,
  and their account's routes. For an instance admin who also gives it the `admin` scope, it
  covers the admin routes too. It never does what only a browser session may, as **Added**
  lists, and the page never picks it for anyone. To keep it off, put
  `NEON_SETTINGS__OAUTH__FULL_ACCESS=false` in `deployments/server.env` before upgrading, or
  turn **Full access** off under **Admin > Settings > OAuth** once 0.2.2 runs. (#85)
- `GET /api/v1/account/connected-apps` answers `workspace: null` for an app connected to
  several workspaces, to all of them or with full access, which only 0.2.2 makes. Its new
  `access` says how far each app reaches. Apps connected before, and every agent's, still
  name their one workspace. A program that reads this list with an API token across the
  instance and expects `workspace` to be set has to handle null. (#85)

### Upgrading from 0.2.1

With the `updater` profile on, take a backup, then press **Update to** 0.2.2 in
**Admin > Settings**. Once you have decided on full access, as **Breaking changes** says,
nothing else is needed. The Compose file of 0.2.2 differs from 0.2.1's only in the release
its images default to, and the example files are the same, so neither `deployments/.env`
nor `deployments/server.env` needs a new variable. Without the updater,
the panel's commands do the same by hand: set `NEON_VERSION` to `0.2.2` in
`deployments/.env`, then pull and run `up -d --wait`. Either way, keep `NEON_VERSION` set
afterwards. While it is blank, the 0.2.1 Compose file runs the 0.2.1 images, and a 0.2.1
server does not start on the migrated database. Unpacking the 0.2.2 Compose archive, which
gives the file 0.2.2's default, is optional. Then check that `GET /api/v1/meta` says 0.2.2.

The new server applies one migration as it starts, before it takes requests. It changes only
the OAuth tables. `oauth_grants` gets its access, and its `workspace_id` may now be null;
`oauth_codes` and `oauth_tokens` record what each code and token was given; and
`oauth_grant_workspaces` is new. The migration rewrites every row of `oauth_codes` and
`oauth_tokens`, which hold the codes and tokens that have not expired, spent refresh tokens
among them. A few thousand rows take well under a second, and hundreds of thousands a few
seconds. Once it has run, a 0.2.1 server refuses the database, naming the migration it does
not know. Going back to 0.2.1 then takes the backup taken before the upgrade, as
[Rolling back](https://neon.lein3000.dev/docs/self-hosting/upgrading/#rolling-back)
describes, and loses everything changed since. If `deployments/server.env` sets
`NEON_SETTINGS__OAUTH__FULL_ACCESS`, take it out first: a 0.2.1 server does not start with a
setting it does not know.

An instance on 0.2.0 is offered 0.2.2 directly, and its updater installs it as it installs
0.2.1. Read 0.2.1's **Breaking changes** first, on the proxy variables and the mail
greeting, as they apply to that move too.

### Added

- Access levels for an app that acts as a person over OAuth. The consent page asks how far
  it reaches. **Workspace access**, the default, covers the workspaces ticked, at least one,
  or **All my workspaces, now and later**. **Full access** is never the default: choosing it
  shows a warning of what it cannot do, and the button reads **Allow full access**. An app
  acting as an agent keeps to the agent's workspace, as before. At every level, a token acts
  in a workspace only while its person is in it, with their role there, and without the
  `admin` scope as a member at most. A person removed from a workspace loses it in every
  connection at once. `POST /api/v1/oauth/consent/approve` takes `workspace_ids`,
  `all_workspaces: true` or `access: "full"` beside the `workspace_id` it always took, and
  answers `400 invalid_access` for a choice that does not hold, or
  `403 access_unavailable` for full access while it is off.
  [Access levels](https://neon.lein3000.dev/docs/guides/oauth/#access-levels) has the rest.
  (#85)
- Full access acts as the person on their account's routes and in every workspace of theirs.
  It never changes their password, sees or ends their sessions, makes or revokes API tokens
  or connected apps, deletes or hands over a workspace, or does an admin's browser-only work,
  such as changing a secret setting or mailing a test to another address. Each of those
  answers it `403 forbidden`, and the server logs `OAuth token refused a browser-only action`
  with the grant's id. The new setting `oauth.full_access`, on by default and changed from a
  browser session alone, decides whether the consent page offers it. Off, the page offers
  workspace access alone, and the apps given full access stop, their open MCP sessions
  closing at once, until it is back on. (#85)
- **Change access**, under **Account > Connected apps**, narrows an app at once, for every
  token of it. Full access narrows to every workspace or to some, every workspace to some,
  some to fewer, and the scopes to fewer, read always kept; an agent's app narrows its scopes
  alone. Giving an app more takes a new consent from the app. Each app shows how far it
  reaches: **Full access**, **All workspaces**, or the workspaces it names, with those the
  person has left marked. `PUT /api/v1/account/connected-apps/{id}/access` narrows from a
  browser session, and `GET /api/v1/account/connected-apps` answers each app's `access`. A
  refresh never widens a token past what its grant has now. (#85)
- MCP connections that span workspaces. An OAuth connection to several workspaces, to all of
  them or with full access is offered `list_workspaces`, and with full access
  `create_workspace`, which needs `write`. A tool given a page, database, row, teamspace or
  thread works in that one's workspace. A tool that works in a workspace and is given
  nothing to find it from takes `workspace_id`; without it, the tool answers
  `workspace_required` with up to 20 workspaces to choose from. `search`, `get_inbox` and
  `mark_read` with `all` cover every workspace of the connection unless `workspace_id` names
  one, and so do `neon://me/tasks` and `neon://me/inbox`. The new
  `neon://workspace/{id}/tasks` and `neon://workspace/{id}/inbox` keep to one. Anything
  outside the connection's reach answers as missing, and subscriptions follow the reach as
  it narrows or widens. The server's instructions tell a model to ask the person rather than
  guess between workspaces.
  [Choosing a workspace](https://neon.lein3000.dev/docs/guides/agents-over-mcp/#choosing-a-workspace)
  has the rest. (#85)
- `GET /api/v1/search` searches, and `GET /api/v1/tasks` lists the caller's tasks, across
  every workspace the caller is in and the request reaches, or in the one `workspace_id`
  names. Past 100 workspaces, a request that names none gets `400 workspace_required`, whose
  `workspaces` lists up to 20 of them, each with `id` and `name`. Each task, there, in
  `GET /api/v1/workspaces/{id}/tasks` and in `neon://me/tasks`, now has its `workspace_id`.
  (#85)
- `GET /api/v1/whoami`, and the MCP `whoami` tool, answer an OAuth token with its `access`:
  its `level`, `workspaces` or `full`, whether it is `all_workspaces`, and the
  `workspace_ids` it names. `workspace` stays set for a token of one workspace.
  `GET /api/v1/workspaces` lists the workspaces a token reaches. The request span records an
  OAuth token's `oauth.grant_id` and `oauth.access`. (#85)
- The Claude Code plugin's skills handle a connection to several workspaces. `connect`
  names them with `list_workspaces`, says what the access means, and says how to connect
  again for more. `work-my-tasks` keeps to the workspace the person names, finds a named
  database with `search`, passes each card's `workspace_id`, and asks rather than guesses on
  `workspace_required`. (#85)

### Changed

- Each MCP tool that works in a workspace takes an optional `workspace_id` on every
  connection, and its description says so. A connection to one workspace needs none, and
  one that names another workspace gets `not_found`. (#85)

### Fixed

- `GET /api/v1/workspaces` answered `can_create: true` to a person's token bound to one
  workspace, OAuth tokens included, while `workspaces.creation` was `anyone`, its default,
  though `POST /api/v1/workspaces` refuses such a token with `403 token_bound`. It now
  answers `false` to a token inside workspaces. (#85)
- An MCP subscription to `neon://me/inbox` heard of every change to the person's inbox,
  those in workspaces the connection does not reach included. It now hears only when what
  the connection reads there changed. (#85)

## 0.2.1 - 2026-11-28

A reworked **Admin > Settings**, test mail to any address, outgoing HTTP through a proxy, and
mail that says why it failed. A mail server that stalls no longer hides the failure, and the
server greets mail servers by its own address, which relays that check the name accept. This
is the first release that 0.2.0's one-click update can install, and for most instances that
is all the upgrade takes.

### Breaking changes

No route, setting or environment variable went away or changed its meaning, and there is no
new migration. Two things behave differently. The first needs a look before upgrading, on a
server that proxy variables reach:

- The server follows `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`, and their lowercase forms,
  which 0.2.0 ignored. The Compose file passes none of them, so nothing changes unless they
  reach the server another way: from `proxies` in `~/.docker/config.json` of the user who runs
  `docker compose`, which puts them in every container Compose creates, from
  `deployments/server.env`, or from a Compose file of your own. There, an `https://` or SOCKS
  proxy keeps the server from starting, with an error that names the variable, and Docker's
  documentation shows `httpsProxy` as an `https://` URL. An S3 store, the stack's `seaweedfs`
  included, and `https` webhooks to public addresses go through the proxy unless `NO_PROXY`
  names their host.
  [From 0.2.0 to 0.2.1](https://neon.lein3000.dev/docs/self-hosting/upgrading/#from-020-to-021)
  shows how to check and what to change. (#82)
- The server greets the mail server with its own address on the connection, such as
  `EHLO [172.18.0.3]`, instead of the public URL's host. Relays that refused the old name take
  this one, as listed under **Fixed**, but a relay whose own rules refuse address literals now
  refuses the greeting. `last_failure` then starts with `the mail server refused the greeting`
  or holds `Helo command rejected`, and
  [Troubleshooting](https://neon.lein3000.dev/docs/self-hosting/troubleshooting/#mail-is-not-sent)
  gives the fix. (#80)

### Upgrading from 0.2.0

With the `updater` profile on, take a backup, then press **Update to** 0.2.1 in
**Admin > Settings**; unless proxy variables reach the server, as **Breaking changes** says,
nothing else is needed. 0.2.0's release check, while on, finds 0.2.1, and this is the first
release its updater can install. The updater keeps the stack's Compose file, and 0.2.1's
differs from 0.2.0's only in its comments and in the release its images default to. The
example files changed only in their comments, with the proxy variables commented out in
`deployments/server.env.example`, so neither `deployments/.env` nor `deployments/server.env`
needs a new variable. Without the updater, the panel's commands
do the same by hand: set `NEON_VERSION` to `0.2.1` in `deployments/.env`, then pull and run
`up -d --wait`. Either way, keep `NEON_VERSION` set afterwards, as the 0.2.0 Compose file
runs the 0.2.0 images while it is blank. Unpacking the 0.2.1 Compose archive, which gives the
file 0.2.1's default, is optional. Then check that `GET /api/v1/meta` says 0.2.1.

Where only a proxy reaches GitHub, 0.2.0 finds no release, as its check ignores the proxy
variables, and its updater cannot check the images' signatures. Upgrade such an instance by
hand, as
[Upgrading a Compose install](https://neon.lein3000.dev/docs/self-hosting/upgrading/#upgrading-a-compose-install)
shows, then give the server and the updater the proxy.

### Added

- **Admin > Settings** is rebuilt. A menu lists an overview, a page for each of the 11 groups
  of settings, such as **Mail** and **Updates**, and a history, each at an address of its own,
  such as `/admin/settings/mail`, which a link opens and a reload keeps; on a phone, the menu
  is a list to pick from. **Search settings** finds settings by name, key and description,
  **/** reaches it, and **Enter** opens the first match. Each setting reads by a plain name,
  such as **Mail server**, with its key beside it, a line on what it does, its default, and
  where its value comes from: **Saved**, **Default**, **Not set**, **Set in the environment**
  or **Set in the config file**, naming the variable that pins it. One saved here has
  **Reset to default**. Changes on several pages still save together, and leaving with
  unsaved changes asks first. The overview holds **Version and updates** and an
  **At a glance** list: whether mail can go, whether a secret key is set, who may sign up,
  where files are kept, and how many settings are saved or pinned.
  [Settings](https://neon.lein3000.dev/docs/admin/settings/) has the rest. (#79)
- **History**, in the same menu, lists each change saved to the settings, newest first: the
  setting, when, its value before and after, and who saved it. A secret's change says only
  that it changed. The changes come from the audit every release has kept, so those made
  before the upgrade are there too. Instance admins have the same in
  `GET /api/v1/admin/settings/history`, 50 changes a page unless `limit` asks for 1 to 200,
  with `next` to pass as `after`. (#79)
- `GET /api/v1/admin/settings` answers three more fields: each setting's `label` and
  `summary`, which the page shows, and `secret_key_configured`, whether `secrets.keys` holds a
  key. The other fields keep their meaning. The
  [settings reference](https://neon.lein3000.dev/docs/reference/settings/) gains a column with
  each setting's name. (#79)
- The test mail goes to any address. **Send a test mail to**, under **Mail**, starts as your
  own address and takes another, such as a mailbox at a large provider, to check delivery
  there. `POST /api/v1/admin/mail/test` takes it as `{"to": "someone@example.com"}`; without a
  body, or with an empty one or `null`, the mail goes to the admin who calls, as before, and
  the answer's `to` says where it went. Anything but a bare address gets `400 invalid_email`.
  Another address than the admin's own takes a browser session: an API token with the admin
  scope gets `403` for one, and still sends to its admin. Each admin sends 3 test mails at
  once, then one every 20 seconds, and gets `429 rate_limited` with `Retry-After` past that.
  The mail names the instance, its public URL and the admin who sent it, and the log line
  names the admin, never the address. (#81)
- Outgoing HTTP can go through a proxy. The server reads `HTTPS_PROXY`, `HTTP_PROXY` and
  `NO_PROXY`, and their lowercase forms, as it starts: the name in capitals wins, and a blank
  value counts as unset. A proxy is an `http://` URL, whose `user:password@` goes as
  `Proxy-Authorization: Basic` and is never logged. Every connection through it is a
  `CONNECT` tunnel, so TLS still ends at the destination. The release check, an S3 store and
  `https` webhooks to public addresses go through it, unless `NO_PROXY` names their host. A
  webhook's tunnel goes to the address the server checked, never to its name, so the checks
  on where webhooks may go hold behind a proxy. `http` webhooks, addresses that
  `webhooks.allow_private` admits, mail, the database and the updater are always reached
  directly. The server logs the proxies it uses as it starts. The updater gives the
  variables, by name, to each update that checks signatures, so cosign reaches the registry
  and Sigstore through the proxy; Docker's daemon still pulls the images through its own
  settings. [Outgoing traffic and proxies](https://neon.lein3000.dev/docs/self-hosting/configuration/#outgoing-traffic-and-proxies)
  covers each connection, `NO_PROXY`'s rules, and a Compose file that sets the variables.
  (#82)

### Changed

- Mail goes out step by step, each step with a time limit. Looking the mail server up,
  connecting to each of its addresses, the TLS handshake, the greeting, STARTTLS and signing
  in have 30 seconds each, handing the mail over 5 minutes, and a whole send 9 minutes, less
  than the job worker gives a run. A failure, in `last_failure` and the log, says which step
  failed and why, in plain words: each address tried, what was wrong with the certificate,
  the greeting the mail server refused, or the mechanisms it offers when it has neither PLAIN
  nor LOGIN, the two the server signs in by. A `55x` answer to the greeting or the sign-in is
  now tried again, as fixing the settings or the relay lets the mail go; only one while the
  mail is handed over ends its job.
  [Troubleshooting](https://neon.lein3000.dev/docs/self-hosting/troubleshooting/#mail-is-not-sent)
  lists each failure with its fix. (#80)
- The docs are published at https://neon.lein3000.dev/docs/, and what sends a reader to them
  from outside an instance links there: the README, the security policy, the release notes,
  the comments in the Compose file and the example files, the apps' and the Claude Code
  plugin's homepage, and the images' `org.opencontainers.image.documentation` label. Every
  docs page, those an instance serves at `/docs` included, names its address there as its
  canonical link; links between pages and the web app's links stay on the instance's own
  `/docs`. The Apps guide now shows how to check an app's build provenance without a GitHub
  account, with cosign, and the install page how to copy the server's license notices out of
  its image, which has no shell. (#77, #78)
- Dependency updates: cosign's installer in the release workflow, the Android app's Kotlin,
  AndroidX and Material libraries and its Gradle, and packages of the web app, the apps'
  server picker and the end-to-end tests. (#71, #73, #76)

### Fixed

- A mail server that stalled once it took the connection, in the TLS handshake, before its
  greeting or after it, held the mail's job until the job worker's 10-minute limit, which
  ended the send before its failure was recorded, so the mail status showed none. Each step
  now gives up in time, and the failure is recorded with the step it stopped at. (#80)
- The server greeted the mail server with the public URL's host, which names the web front
  rather than the server and may be a private name, a tailnet's, or one in the relay's own
  domain. Relays that check the greeting, such as Postfix with
  `reject_unknown_helo_hostname`, refused it, and no mail went. The server now greets with
  its own address, as RFC 5321 asks of a client without a name of its own; **Breaking
  changes** covers the relays that refuse that. (#80)

## 0.2.0 - 2026-11-28

Desktop and Android apps that open your own server, editing on phones and tablets, and
updates from inside the product. The server now tells its admins when a new release is out
and, with the new updater beside it, moves the stack to that release in one click. This
release also fixes a crash that any account on the instance could cause, so upgrade soon.

### Breaking changes

None. No route, setting or environment variable changed its meaning or went away. The
Compose file only gained the updater service, which runs only once its profile is on, a
network the server shares with it, and three variables that may stay blank. Two things
behave differently:

- The server asks GitHub's API for this repository's releases as it starts and once a day,
  sending its version in the `User-Agent` and nothing else. To stop it, set `updates.check`
  off in **Admin > Settings**. The first check comes as 0.2.0 starts, before an admin can do
  that, so to keep the server from ever asking, put `NEON_SETTINGS__UPDATES__CHECK=false` in
  `deployments/server.env` before starting 0.2.0. (#68)
- An MCP `initialize` whose body cannot be read gets `400 invalid_body` where it got
  `413 payload_too_large`. A body over the 2 MiB limit still gets 413, so only requests cut
  short see the change, which is listed under **Fixed**. (#65)

### Upgrading from 0.1.0

0.1.0 has no updater, so this one upgrade is by hand. Take a backup, unpack the 0.2.0 Compose
archive over the install's directory, then pull and start the images, as
[From 0.1.0 to 0.2.0](https://neon.lein3000.dev/docs/self-hosting/upgrading/#from-010-to-020)
shows. Use the new archive rather than setting `NEON_VERSION` alone, since the 0.1.0 Compose
file has no updater service. Neither `deployments/.env` nor `deployments/server.env` needs a
new variable. If `NEON_VERSION` names `0.1.0` or `0.1`, set it to `0.2.0` or `0.2`, or leave it
blank; `latest` needs no change. Left at `0.1.0` or `0.1`, it keeps the stack on the 0.1.0
images, and on the crash this release fixes. Then check that `GET /api/v1/meta` says 0.2.0.

To update from **Admin > Settings** after that, turn on the `updater` profile. Put a token of
32 characters or more, such as the output of `openssl rand -hex 32`, in `deployments/.env` as
`NEON_UPDATER_TOKEN`, add `COMPOSE_PROFILES=updater`, then pull and run `up -d --wait` again.
[One-click updates](https://neon.lein3000.dev/docs/self-hosting/upgrading/#one-click-updates)
has the steps, and says what the updater can do with the Docker socket it holds. Without the
updater, the panel shows the commands that update by hand. Once the token is set, going back to
0.1.0 takes the 0.1.0 Compose archive: the 0.2.0 Compose file passes the token to the server,
and a 0.1.0 server does not start with a setting it does not know.

### Added

- Apps for macOS on Apple silicon and Intel, Windows and Linux on x86_64, and Android are
  attached to each release, and an iOS and iPadOS app builds from source. Each is a thin
  shell around the system's web view that opens the web app of a server you pick. Its one
  screen of its own, the server picker, checks that a Neon Teamspace server answers at the
  address, keeps a list of servers and reopens the last one. The window stays on the chosen
  server's origin, and no page of a server can call the picker's commands. The server needs
  no setting for them. The macOS and Windows apps are not signed with a developer
  certificate, so the system warns the first time one opens. The
  [Apps guide](https://neon.lein3000.dev/docs/guides/apps/) says how to check a download and
  open it, and covers installing and connecting. (#63)
- The desktop and Android apps look for a newer release a few seconds after they start and
  once a day. Installed from the `.dmg`, the Windows setup or the AppImage, a desktop app
  downloads the new release, checks its signature against the key it carries, installs it
  and restarts. **Check for Updates…** is in the app menu on macOS and under **File** on
  Windows and Linux. A `.deb` or `.rpm` install belongs to the package manager, so it opens
  the release page instead. The Android app offers the new signed APK to download in the
  browser, and its picker has **Check for updates**. The iOS app does not update itself.
  (#68)
- On a touch screen, such as a phone's or a tablet's, a toolbar above the on-screen keyboard
  takes the place of the block handles and the floating formatting toolbar. It sets block
  types and formatting, adds links, mentions, files and dividers, indents, moves, duplicates
  and deletes blocks, and has comments, undo and redo. The back gesture closes the drawer,
  the comments or a side panel before it leaves the page, and every control is a touch
  target of 44 pixels or more.
  [On a phone or a tablet](https://neon.lein3000.dev/docs/guides/editing-pages/#on-a-phone-or-a-tablet)
  has the rest. (#62)
- A new panel, **Version and updates**, comes first in **Admin > Settings**. It shows the
  release the server runs, the newest one its last check saw on GitHub with a link to its
  notes, when it checked, why a check failed, and the updater's state. **Check now** asks
  again, and the **Admin** entry of the sidebar carries a mark for instance admins while a
  newer release is out. Instance admins have the same in the API:
  `GET /api/v1/admin/updates`, `POST /api/v1/admin/updates/check`, and
  `POST /api/v1/admin/updates/apply`, which takes a browser session. (#68)
- With the Compose file's `updater` profile on, **Update to** in that panel asks the updater,
  `neon-updater`, to update the stack. It pulls the release's server, web and updater images
  and checks each image's cosign signature, which must come from this repository's release
  workflow at the release's tag. Then it writes the release into `NEON_VERSION` in
  `deployments/.env`, recreates the server and web, and updates itself last. A failed pull
  or signature check changes nothing. The server asks only for a release newer than its own
  that its last check saw, the updater refuses to go back, and one update runs at a time.
  The page follows the updater's log and reloads once the server answers with the new
  version. `NEON_UPDATER_VERIFY=false` turns the signature check off, for images you build
  and push yourself. The updater keeps the Compose file you have, so a release whose Compose
  file changes says so in its notes, and you upgrade to it by hand. (#68)
- Four runtime settings are new: `updates.check`, on by default; `updates.prereleases`, off;
  `updates.updater_url`, `http://updater:8080`; and `updates.updater_token`, a secret, empty.
  The config file's `updates.github_api_url` points the release check at a mirror of
  GitHub's API. In the Compose stack, `updates.updater_token` comes from `NEON_UPDATER_TOKEN`
  in `deployments/.env`. The
  [settings reference](https://neon.lein3000.dev/docs/reference/settings/) describes the four,
  and
  [Configuration](https://neon.lein3000.dev/docs/self-hosting/configuration/#the-config-file)
  the config key. (#68)
- `GET /api/v1/meta` also answers `product`, always `neon-teamspace`, which the apps check
  before they open a server. (#63)

### Changed

- The Compose file has a new `updater` service, under the `updater` profile, which runs only
  once you turn the profile on. It holds the Docker socket, drops every capability but
  `SETUID` and `SETGID`, and is published on no port. It sits on a new network, `updater`,
  which the server alone joins beside the stack's own. That network is internal, with no way
  out of the machine. The server takes `updates.updater_token` from `NEON_UPDATER_TOKEN`.
  `deployments/.env.example` adds `COMPOSE_PROFILES`, `NEON_UPDATER_TOKEN` and
  `NEON_UPDATER_VERIFY`, and `NEON_VERSION` now picks the updater's image too. (#68)
- Beside the Compose archive, each release attaches the desktop installers: a `.dmg` for
  Apple silicon and one for Intel, the Windows setup `.exe`, and the Linux `.deb`, `.rpm` and
  AppImage. It also attaches the Android APK, signed with the project's key; the files the
  desktop apps update themselves from, each with its `.sig` signature; and `latest.json`,
  which those apps read. `SHA256SUMS` lists the checksum of everything attached. The apps
  build from the tag without the Actions cache. The desktop apps build, and the APK is
  signed, only once the end-to-end tests pass. Their files carry build provenance that
  `gh attestation verify` checks. (#63, #68)
- A new image, `ghcr.io/lein3000zzz/neon-teamspace-updater`, for `linux/amd64` and
  `linux/arm64`, holds `neon-updater`, the docker CLI with its Compose plugin, and cosign,
  with their license notices. Each release builds, signs and attests it beside the server
  and web images, under the same tags. (#68)
- Loading, reading and compacting a page's document, keeping and comparing its versions, and
  building a database query's rows run on threads where blocking is allowed, no longer on
  the async workers that serve requests. Marking many notifications at once takes two
  queries instead of two per notification. (#65)
- Dependency updates: the Rust build image, `hyper`, `clap` and five of the web app's
  packages. CI builds the Rust code once for its tests and end-to-end tests, and two flaky
  tests wait for the editor; releases still build every image from scratch. (#51, #60, #61,
  #66, #67)

### Fixed

- A security fix. In 0.1.0, anyone who could edit a page could make the server abort. By
  default that is every account, since any account may create a workspace and edit its own
  private pages, and with open registration it is anyone who signs up. A token with the
  write scope, such as an agent's, could do it too. A table cell in an update sent over the
  page's WebSocket could claim a span of up to about 4 billion columns, and reading the
  document then tried to allocate up to 64 GiB, which killed the process. The saved page did
  the same on each later read, so the server went down again every time someone opened it.
  Reading a table now allocates in proportion to what the document holds, however wide a
  cell says it is, and the tables the editor makes read as before. (#65)
- An MCP `initialize` whose body cannot be read to its end, such as one cut short by a
  dropped connection, gets `400 invalid_body`, as the incoming webhooks' route answers it,
  instead of `413 payload_too_large`. Such requests no longer count as too large in the logs
  and the request metrics. (#65)
- An outgoing webhook delivery given up on, by its own timeout or its job's, now ends its
  connection. One to a receiver that had stopped reading stayed open for good. (#65)
- The server waits for the MCP sessions' background tasks as it shuts down. They could
  outlive the MCP server and still use the database while the server closed it. (#65)
- A trash cursor whose time overflows is refused as invalid. In release builds it wrapped
  into another time. (#65)
- Error reports in the logs, traces and failed jobs show each cause once. A database or
  document error, or a telemetry start-up failure, repeated its cause, up to three times for
  a page whose document did not load. (#65)
- A workspace cleanup run that fails at several steps logs each failed step with its error,
  in the order they ran. Only the first was logged. (#65)
- An app that cannot start writes why to its log before it quits, a fix made before the
  apps' first release. (#65)
- Typing a time such as `15:00` no longer opens the emoji menu, and on iPhones with a Dynamic
  Island the hidden skip link no longer shows in the status bar. (#62)

## 0.1.0 - 2026-11-28

The first release: a self-hosted team workspace with pages edited together in real time,
databases and boards, comments and an inbox, search, history and attachments, and agents
that work beside people over MCP, OAuth, the REST API and webhooks.

### Breaking changes

None: there is no earlier release to upgrade from. An instance built from the repository's
`main` or `dev` branch before this release upgrades to it as to any release, as the server
applies the migrations it lacks as it starts. One thing differs for such an instance: while
`NEON_VERSION` is unset, the Compose file now runs the images of the release it belongs to,
where it ran `latest` before.

This release sets the shapes later releases will be measured against, and calls out when
they change:

- The REST API under `/api/v1`, described by `api/openapi.json` and served at
  `/api/v1/openapi.json`. Every error is `{"error": {"code", "message"}}`, and `code` is the
  stable part.
- Token prefixes: `nw_` for API tokens, `nwo_` and `nwr_` for OAuth access and refresh
  tokens, `nwh_` in incoming webhooks' URLs and `whsec_` for webhook signing secrets.
- Version 1 of the outgoing webhook payload and of the incoming webhook payload, and the
  `Neon-Webhook-Signature` scheme, `v1=` and an HMAC-SHA256.
- The MCP server's 23 tools and its `neon://` resources.
- The configuration keys, their `NEON_` variables, and the runtime settings the settings
  reference lists.

### Running it

- Two images for `linux/amd64` and `linux/arm64`: `ghcr.io/lein3000zzz/neon-teamspace-server`,
  the `neon` binary on distroless as an unprivileged user, and
  `ghcr.io/lein3000zzz/neon-teamspace-web`, Caddy with the app and the docs, which passes
  the server's paths on to it on one origin and gets its own TLS certificate given a domain.
  (#8)
- Releases from a `v*` tag. The workflow checks that the tag and every file that states the
  version agree, runs the end-to-end tests on the release build, then pushes both images
  with OCI labels, an SBOM that lists the crates the server links, and build provenance,
  tagged `0.1.0`, `0.1` and `latest`. The GitHub release then names the images and attaches
  the Compose archive: the Compose file with its example settings. Images are signed with
  cosign's keyless signing, and are built from the tagged commit alone, never from a cache.
  A `vX.Y.Z-rc.N` tag rehearses a release, publishing only its own image tag. (#9, #31, #54)
- A security policy (`.github/SECURITY.md`) for reporting vulnerabilities privately, and the
  license notices of everything that ships: the crates, the npm packages with their `NOTICE`
  files, shadcn/ui's code copied into the app, and Caddy with the Go modules it links. (#54)
- `deployments/docker-compose.yml` runs them with Postgres 18: the images of its own release,
  unless `NEON_VERSION` names another, with the stack's settings in `deployments/.env` and the
  server's in `deployments/server.env`. Profiles add Mailpit (`mail`), Grafana's otel-lgtm
  with a dashboard of the server's metrics (`observability`) and SeaweedFS for attachments
  (`seaweedfs`). (#8, #41)
- The `neon` command line: `serve`, `migrate`, `admin create`, `search reindex`, `openapi`,
  `settings docs`, `config check` and `health`, the containers' health check. (#3, #8, #11, #40)
- Configuration from `neon.yaml` and `NEON_` variables, and runtime settings that admins
  change while the server runs, kept in Postgres with an audit of every change. A setting
  the environment or the file sets is pinned. (#3)
- Migrations apply as the server starts, under an advisory lock, each in its own
  transaction; `database.auto_migrate: false` leaves them to `neon migrate`. (#3)
- Secrets the database keeps, invite codes' copies, secret settings, queued mail and
  webhooks' signing secrets, are sealed with the keys of `secrets.keys`, which rotate. (#11)
- Logs as JSON or pretty text with trace ids, OpenTelemetry traces over OTLP/HTTP, and CPU
  and heap profiles to pull or push; Prometheus metrics, pulled profiles, `/livez` and
  `/readyz` on an internal admin listener; and an ordered shutdown on SIGTERM. (#2, #6)
- A Postgres job queue for mail, webhook deliveries and notification mail, queued in the same
  transaction as the change that causes them and retried with backoff. (#3, #11, #30, #39)
- Docs at `/docs`, with the API reference generated from the server, and pages on
  installing, configuration, mail, file storage, observability, backups and restore,
  upgrading and troubleshooting. (#5, #7)

### Accounts and administration

- Registration that is open, by invite (the default) or closed; invites with uses, an
  expiry and an optional address; requests to join that admins approve or deny. (#11, #12)
- Email verification, password resets and password changes; sessions in an HttpOnly cookie,
  `__Host-neon_session` over HTTPS; API tokens with read, write and admin scopes. (#11, #12)
- The first admin from `NEON_ADMIN__EMAIL` and `NEON_ADMIN__PASSWORD`, or
  `neon admin create`; the last active admin cannot be removed. (#11)
- Mail through an SMTP relay of your choice, with STARTTLS or TLS 1.2 and up, a test mail
  and a mail status on the admin page. (#11, #12)
- Rate limits on sign-ins, sign-ups, mailed links and requests to join, by client address,
  an IPv6 one by its /64, believed from `X-Forwarded-For` only from `server.trusted_proxies`.
  (#11)
- Admin pages for users, invites, requests to join, settings, mail and workspaces with their
  limits. Instance admins never see inside a workspace. (#12, #17)

### Workspaces

- Many workspaces per instance, with owner, admin, member and guest roles, a switcher, and
  `workspaces.creation`, which can leave making them to instance admins. (#17)
- Teamspaces: a default one everyone is in, and open, closed and private ones, each with its
  owners and members. (#17)
- Invitations to existing accounts, accepted or declined in the inbox, and invite links
  with uses and an expiry. (#17, #39)
- Limits per workspace on members, agents and integrations, and storage, with defaults in
  the settings and overrides by instance admins; unlimited unless set. (#17, #27, #41)
- A hue for each person, workspace, teamspace, agent and integration, worked out from its
  id. (#17)

### Pages

- Nested pages in teamspaces, private pages, and pages shared with a person to view, comment
  on or edit; moving, favorites, icons, covers, fonts, the trash with restore. (#18, #39)
- The BlockNote editor, edited together in real time over WebSocket with cursors and
  presence, saved as a log of updates and snapshots; connections close or turn read-only as
  access changes. (#18)
- Markdown import, of `.md` files and zips of them, and export of pages and teamspaces. (#18)
- Page history: versions kept as pages are saved, thinned with age, compared block by block
  and restored through the live document. (#40)
- Full-text search of pages, databases, rows and comments, with Postgres's `simple`
  configuration and `pg_trgm`, among what the searcher may see. (#40)
- Comments on whole pages and on passages, replies, resolving, mentions of people, agents and
  pages, and an inbox, live in the app. Notification mail once an admin turns
  `notifications.mail` on: a mail for each notification left unread, with those close
  together in one, or a digest, as each person chooses. (#39)
- Attachments: images, video, audio and other files in pages, and image covers, kept on local
  disk or in an S3-compatible store, within each workspace's storage limit. (#41)

### Databases and boards

- Databases as full pages or inline in a page, whose rows are pages with typed properties:
  title, text, number, select, multi-select, status, date, person, checkbox, URL, a unique id
  such as `NW-42`, and created and edited times and people. (#23, #25)
- Table, board and list views, each with its filters, sorts, grouping and visible
  properties; changes reach everyone viewing at once. (#23, #25)

### Agents, MCP and webhooks

- Agents as members of a workspace, owned by a person, acting within what both may, shown
  as `agent · via Owner`, with tokens bound to one workspace; integrations the same way for
  incoming webhooks. `mcp.identities` says who MCP clients may act as. (#27)
- An OAuth 2.1 server for MCP clients and other programs: dynamic client registration, PKCE,
  a consent page that chooses the workspace, the identity and the scopes, rotating refresh
  tokens with reuse detection, revocation and a list of connected apps. (#28)
- The MCP server at `/mcp` over Streamable HTTP, with 23 tools, `claim_task` among them,
  resources with subscriptions, and every action also in the REST API. (#29, #33, #39, #40)
- Outgoing webhooks, signed and retried, for assignments, status changes, mentions and
  replies; incoming webhooks that make and change rows, add to a page or comment on it, with
  optional signatures. (#30, #33, #39)
- A Claude Code plugin, installed from this repository, that connects Claude Code to an
  instance and works the cards assigned to you. (#32)

### Fixes made before the release

- Edits from MCP and the API that replace a range or a whole page need the revision they
  read, so a stale read never removes a teammate's blocks; and further fixes from two audits
  of agents, OAuth, MCP and webhooks. (#33)
- The web app fits database pages on phones, keeps table columns at their saved widths, opens
  a comment thread's link without selecting the passage, and two dozen other fixes. (#24,
  #38, #44)
- Fixes from a security audit of the whole product. Every limit by client counts an IPv6
  address by its /64, the server checks as many passwords at once as it has processors and
  answers `503 busy` past a 2-second wait, and a password reset revokes the account's API
  tokens and connected apps too. A removed or demoted admin's pending invitations and invite
  links end with their role. Large content is counted before it is written, and writes into
  a page are tried against a second first; connections that stop reading are dropped after
  30 seconds, uploads that stop sending likewise, and a person runs 4 uploads and 2 imports
  or exports at once, their agents' included. With `NEON_WEB_TRUSTED_PROXIES` set, Caddy
  reads `X-Forwarded-For` from its end. A row shared without its database shows none of its
  properties, and links in a page open in tabs that cannot reach back to the app.
