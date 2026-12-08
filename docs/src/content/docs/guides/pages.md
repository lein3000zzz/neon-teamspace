---
title: Pages
description: Where pages live and who reaches them, their order, sharing, moving, the trash, favorites, import and export, and the API for all of it.
---

A page is a document of a workspace. Pages nest under other pages, as deep as 100 levels,
and each one is either in a teamspace or private to one member. A
[database](/docs/guides/databases/) is a page too, of kind `database`, whose subpages are its
rows, of kind `row`; what follows holds for them, with the few differences that page lists.
This page covers the rules
and the API. Who may do what is also listed, in one table, on the
[permissions](/docs/reference/permissions/#pages) page.

:::note[What is built]
Everything here works through the API, and in the web app as
[Editing pages](/docs/guides/editing-pages/) describes. A page's content, its blocks, is
edited live over a WebSocket, as [Real-time sync](/docs/architecture/realtime/) describes.
:::

Every route below needs a browser session or an API token, with the `read` scope for `GET`
and `write` for the rest. A page someone may not see answers `404 not_found`, the same as a
page that does not exist, so nobody learns of a page they were not given.

## Where a page lives

A page is in one of two places, its **space**:

| Space | Who reaches its pages |
|---|---|
| A teamspace | Its members edit them. Everyone else in the workspace but guests views the pages of a default, open or closed teamspace. A private teamspace's pages are for its members alone, the workspace's owners and admins included. |
| A member's private pages | That member alone. |

A page's subpages are always in its space: under a teamspace's page go pages of that
teamspace, and under a private page the same member's private pages. Moving a page moves
its subpages with it.

Guests are in no teamspace and have no private pages. They reach a page only when it is
shared with them, which brings every page under it too. A member who becomes a guest keeps
only what is shared with them; their private pages come back if they become a member again.
A member who leaves the workspace loses their shares and favorites in it. Their private
pages stay, unseen, for when they come back, and go when their account is deleted.

## Making and changing a page

`POST /api/v1/workspaces/{id}/pages` makes a page. The body names one place for it:

| Field | Where the page goes |
|---|---|
| `parent_id` | Under that page of the workspace, which the caller edits. |
| `teamspace_id` | At the top of that teamspace, which the caller is in. |
| `private: true` | At the top of the caller's private pages. |

The rest is optional:

| Field | Rule |
|---|---|
| `title` | Up to 500 characters, trimmed, no line breaks. Empty, the page shows as Untitled. |
| `icon` | An emoji or a short text, at most 16 characters. |
| `cover` | One of the covers below. |
| `cover_image` | On a change, an image uploaded to the page, as its cover in place of `cover`; see [Attachments](/docs/guides/attachments/#covers). |
| `style` | `font`, `default`, `serif` or `mono`; `small_text` and `full_width`, both off unless set. |
| `placement` | Where among its siblings; see [Order](#order). Last unless set. |
| `markdown` | Its content, as [markdown](/docs/architecture/documents/#markdown); empty unless set. |
| `client_ref` | A key of the client's own, so the request sent again makes no second page; see [Sending a request again](#sending-a-request-again). |

A cover is drawn from the theme's tokens, at a lightness and chroma set for covers in the
reader's palette and mode: the accent's in light modes, and deeper in dark modes, where the
accent is bright for text and a band of it would glare. `accent` is the reader's accent hue and
`accent-gradient` runs from it to the hue opposite. `red`, `orange`, `yellow`, `green`,
`teal`, `blue`, `violet` and `pink` are single hues. `sunrise`, `lagoon`, `aurora` and `dusk`
are gradients between two of them. A page may show an image of its own instead,
`cover_image`, an image [uploaded](/docs/guides/attachments/) to it: setting one takes the
other off, and a page has at most one.

`GET /api/v1/pages/{id}` reads a page: its place (`teamspace_id` or `owner_id`, and
`parent_id`), its title, icon, cover and style, who made it and who changed it last, and
`access`, which is `edit` or `view`: what the caller may do with it. `PATCH` changes what its
body names, for those who edit the page; `null` removes the icon or a cover. `parent_id`
is left out when the caller may not see the page above, and a guest, who knows no other
member, is not told who made, changed, trashed or owns the page.

## Content as markdown

`GET /api/v1/pages/{id}/markdown` reads a page's blocks as markdown, each block's id on a
line `<!-- block <id> -->` before it, and for a row its properties with their values and
[etags](/docs/guides/databases/#values-someone-changed-meanwhile), as
[Agents over MCP](/docs/guides/agents-over-mcp/#block-ids) shows. `PATCH` on the same path
edits them by those ids, through the page's live document, so whoever has the page open sees
the change at once, and what they type meanwhile stays. Its `operations` append blocks,
insert them after a block, replace a range of blocks, find and replace text, or replace the
whole body, in order, all or none. Or, alone and without a `base`, an operation merges a
copy of the page edited elsewhere into it, as
[merging a copy](/docs/guides/agents-over-mcp/#merging-a-copy) explains; a copy whose base
is not this page's is refused with `409 base_unrelated`. The
[editing section](/docs/guides/agents-over-mcp/#editing-a-page) of that guide lists them.
Reading answers the `revision` the blocks are at; an edit that replaces a range or the body
sends it as `base`, and is refused with `409 edit_conflict` once someone changed the page
since, as [stale reads](/docs/guides/agents-over-mcp/#stale-reads) explain. A
refused operation answers `400 edit_refused`, naming it, and changes nothing. Each user has
100 edits at once, then two a second, with those made over MCP, and past that the route
answers `429 rate_limited` with `Retry-After`. A caller with 8 answers of 256 KiB or more on
their way, unread, gets `503 busy` with `Retry-After` before the edit is made, as its answer
may be as large: it changed nothing, and is safe to send again once one is read.

An edit answers what each operation did, `results`, and the `revision` it left the page at
when it was made on its `base` or merged a copy. It also answers the page's `markdown` with
block ids once it was made, the new blocks' ids in it and anything others changed before it
merged in, as a read then would have given it, and `markdown_revision`, that markdown's
revision, set whatever the edit was based on. A client that keeps a copy of the page keeps
these two as what it last read, and makes its next edit on them, with no read in between: a
merge's `markdown` is what its copy holds now, and the `base` of its next merge. An edit takes a
[`client_ref`](#sending-a-request-again) too: sent again with it, the edit answers the
`results` and `revision` it first did, with the page's `markdown` and `markdown_revision` as
they are now, which a client keeps as it would after a read.

## Order

Siblings keep the order they are placed in. Each page has a `position`, a short key of the
characters `0-9A-Za-z` that sorts byte by byte, and the server works it out from where the
page is put among its neighbours. `placement` says where:

| `placement` | Where the page goes |
|---|---|
| `"first"` | Before every sibling. |
| `"last"` | After every sibling. |
| `{"after": id}` | Right after that sibling. |
| `{"before": id}` | Right before that sibling. |

A key is worked out from the neighbours' keys alone, with nothing random in it. Pages added
at either end keep keys of two or three characters for thousands of pages. Placing pages
again and again at one spot between two others lengthens keys; once one would pass 64
characters, the server gives that set of siblings fresh short keys first, in the same order.

## Moving

`POST /api/v1/pages/{id}/move` takes the same place fields as making a page, and a
`placement`. To reorder a page among its siblings, name the place it is in already. The
caller edits the page and the place it goes to. A page never moves under itself or one of
its subpages, which answers `409 cycle`, nor out of its workspace, nor so deep that a page
under it would pass 100 levels, which answers `409 too_deep`.

The page and the pages under it take their access from where they land. A page moved from
a teamspace into the caller's private pages leaves the teamspace's members, and one moved
into a teamspace reaches its members. Shares stay with the pages they are on.

Out of its space, into another teamspace or into private pages, a page moves only for those
its space lets edit it: the members of its teamspace, or the owner of a private page.
Someone who edits it through a share alone moves it within its space, under pages they edit
there, and is told `403 forbidden` for anywhere else; a share never takes a page out of a
member's private pages or out of a private teamspace.

`GET /api/v1/pages/{id}/breadcrumbs` lists the way down to a page: the pages above it the
caller sees, from the highest, then the page. For a guest it starts at the page shared with
them.

## Sharing

A page can be shared with a member or guest of its workspace, to view it (`can_view`), to
view it and [comment](/docs/guides/comments-and-mentions/) on it (`can_comment`), or to edit
it (`can_edit`). A share holds for the page and every page under it. It adds to what
the person may do there already and never takes anything away: a teamspace's member who is
given `can_view` still edits. What a person may do with a page is the most of what its
space gives them and every share on it or on a page above it.

| Route | What it does |
|---|---|
| `GET /api/v1/pages/{id}/shares` | Lists the shares on the page, then those on each page above it, marked `inherited`, each with the page it is set on; that page is left out when the caller may not see it. |
| `POST /api/v1/pages/{id}/shares` | Shares the page with `user_id` for `access`. A second share with the same person answers `409 already_shared`. |
| `PATCH /api/v1/pages/{id}/shares/{user_id}` | Changes what a share on this page gives. |
| `DELETE /api/v1/pages/{id}/shares/{user_id}` | Removes a share on this page. |

Those who edit a page share it. Guests neither share nor list shares, since they may not
know who else is in the workspace. An inherited share changes or goes on its own page; on a
page below, it answers `404 not_found`.

## The trash

`POST /api/v1/pages/{id}/trash` moves a page to the trash with every page under it. While it
is there, it shows only to those who could edit it, and nobody changes it, adds pages under
it or moves it. Pages in the trash drop out of every tree.

`POST /api/v1/pages/{id}/restore` brings a page back with the pages that went to the trash
with it. A subpage trashed on its own before stays in the trash; restoring it is a separate
step. The page goes back under its parent, unless the parent is in the trash too: then it
goes to the top of its space, which needs the right to add pages there. Someone without it,
such as a guest, restores the page above first. A restored page keeps its place among its
siblings while that place is free, and goes last otherwise.

`GET /api/v1/workspaces/{id}/trash` lists the pages in the trash that the caller could edit,
latest first. A page trashed with the pages under it stands for them. `DELETE
/api/v1/pages/{id}` deletes a page in the trash for good, with everything under it; a page
out of the trash answers `403 forbidden`. Once a page has been in the trash for
`pages.trash_retention`, 30 days unless set, the hourly cleanup deletes it.

## Trees

Three routes list pages as a tree, each page then the pages under it, siblings in order.
Each entry has the page's id, `parent_id`, place, title and icon, `child_count`, the number
of pages under it out of the trash, `access`, `updated_at`, when its title, icon, cover or
style last changed or it moved, or for a database its properties and views, and
`content_seq`, the number of its content's latest change.
`content_seq` grows whenever the content changes, and only then, a moment after the change
is made; a page whose content never changed since it was made has 0.

| Route | What it lists |
|---|---|
| `GET /api/v1/teamspaces/{id}/pages` | A teamspace's pages, for everyone who may see it in full. |
| `GET /api/v1/workspaces/{id}/private-pages` | The caller's private pages. Guests get `403 forbidden`. |
| `GET /api/v1/workspaces/{id}/shared-pages` | The pages shared with the caller, each with the pages under it, in the order they were made, but those in a teamspace the caller is in, whose tree holds them already. A shared page under another one shared with them shows under that one only. Shared pages at the top have no `parent_id`, as the page above them stays hidden. |

A tree comes whole up to 1000 pages. A larger one comes in parts: an answer with `next` has
more, and passing that value back as `after` gets the next part. `limit` asks for smaller
parts, from 1 to 1000. The trash list takes `after` and `limit` the same way.

## Listing every page

`GET /api/v1/workspaces/{id}/pages` lists every page and database of a workspace the caller
sees, flat, for a client that keeps a copy of the workspace and syncs it. Pages in the trash
are listed too, with their `trashed_at`, for those who could edit them, as everywhere. Rows
are left out unless `rows=true`. Each entry has the page's id, `kind`, `parent_id`,
`teamspace_id` or `owner_id`, `position`, `title`, `icon`, `access`, `updated_at`,
`content_seq` and `trashed_at`: comparing them with what it holds, a client finds pages
renamed, moved, trashed, restored and edited without reading each one, and reads the content
of those whose `content_seq` moved. The pages come in the order of their ids, which is not
the tree's: a page may come before the page it is under.

The list comes in parts of up to 1000 pages, `limit` asking for fewer. An answer with `next`
may have more, and passing it back as `after` gets the next part, the listing going on as it
began. Every part holds the same `cursor`: once the listing is read to its end, passing that
as `changed_since` to a later listing gets only the pages changed since this one began. A
page changes with its title, icon, cover, style, place, trash or content, a row with its
values too, and a database with its properties and views. A change to a property that
rewrites the rows' values, a new type, an option removed or the property deleted, changes
those rows as well. Such a listing may give a page again that did not change: compare each
listed field with what is held, `parent_id`, `teamspace_id` or `owner_id`, `position`,
`title`, `icon`, `updated_at`, `trashed_at` and `content_seq`. `updated_at` is how a row's
values and a database's properties and views show they changed, but it misses others alone:
it does not move with a trash, a restore, a move of a page above, or fresh positions given to
a page's siblings when their keys grow long.

`complete` says whether a listing holds every page the caller sees. It is true without
`changed_since`, and also with it once what decides which pages the caller sees changed
since the cursor's listing: a share given or removed, a teamspace joined or left, a new role,
or a teamspace's new access. A cursor counts only for listings that ask for rows as its own
did: passed with the other `rows`, it lists every page, so turning rows on brings those
already there. A cursor of another workspace, or one that tells nothing any more, as after a
restore from a backup, lists every page too. A page that went out of the caller's reach, or
was deleted for good, shows only as missing from a complete listing, so a client that keeps a
copy lists without `changed_since` from time to time, and treats what it holds and a
complete listing lacks as gone.

[MCP](/docs/guides/agents-over-mcp/#orientation) has the same as `list_pages`.

## Sending a request again

Making a page, a [row](/docs/reference/databases/), editing a page's
[content](#content-as-markdown), and uploading a [file](/docs/guides/attachments/#the-api)
take a `client_ref`: a key of the client's own, 1 to 64 printable ASCII characters, such as a
UUID made for the request. A client that sent such a request and heard no answer, as when the
connection dropped, sends it again with the same key, and is sure it was made once:

| What arrives | What happens |
|---|---|
| The same request with the same key, from the same caller, within a day of the first | Nothing again. The answer is the first one, its status and body, with the header `Idempotent-Replayed: true`; but an edit's `markdown` and `markdown_revision` show the page as it is now, as the key keeps no copy of it. |
| Another request with the key | `409 client_ref_reused`, and nothing changes. A key names one request: the route, the ids of its path, and its body, whose fields' order and spacing do not count; for an upload, its page, kind, file name and bytes. |
| The same request while the first still runs | `409 client_ref_in_progress` with `Retry-After`. |
| A request that failed, then the same key again | It runs again: a key is kept only for a request that was made. |

Keys are each caller's own, so two people's keys never meet. A request with a key is made
whether or not the client is still there to hear the answer, which is kept with the key for
a day; the hourly cleanup then deletes it. The first answer is given again only to a caller
who could still send the request, through the credential it comes with now: one still in
the workspace, or who still edits the page, the trash aside. Someone whose access went
since, or a token of theirs bound to another workspace, is refused as the request itself
would refuse them.

## Recently changed

`GET /api/v1/workspaces/{id}/recent-pages` lists the pages and databases of a workspace the
caller sees, out of the trash, rows left out, the most recently changed first: their title,
icon, cover, style or place, or their content. `limit` takes 1 to 50, 50 unless set.

## Favorites

Each account keeps favorite pages in an order of its own, across its workspaces.

| Route | What it does |
|---|---|
| `GET /api/v1/account/favorites` | Lists them in order, or those of one workspace with `?workspace_id=`. |
| `POST /api/v1/account/favorites` | Adds `page_id`, a page the caller sees, out of the trash, with a `placement` among the others. |
| `POST /api/v1/account/favorites/{page_id}/move` | Moves it among the others, `placement` naming them. |
| `DELETE /api/v1/account/favorites/{page_id}` | Removes it. |

A favorite the caller can no longer see, or one in the trash, stays saved and is left out of
the list until it can be seen again.

## History and search

Each page keeps its earlier versions, which [Page history](/docs/guides/history/) lists,
compares with the page as it is and restores, under `/api/v1/pages/{id}/versions`.
[Search](/docs/guides/search/) finds pages, databases and rows by their titles, text and
values, at `GET /api/v1/workspaces/{id}/search`. Both show only what the caller may see.

## Import and export

Markdown files and zips of them import as pages, and a page, a page with the pages under it,
or a teamspace exports as markdown. [Import and export](/docs/guides/import-export/) has the
rules, the layout of the zips and the limits.

## When access changes

Moving a page to another place, trashing, restoring and deleting it, and adding, changing or
removing a share, may change who reaches a page; so does the trash's purge. So do joining and
leaving a teamspace, a new role in one, a teamspace's new access or its deletion, a member's
new role, leaving or removal, and signing out, a revoked session or token, or a disabled
account. Once
such a change is saved, the server checks again, at once, what each person with those pages
open may do. It closes the page for someone who may no longer see it, and stops the editing
of someone who may now only view it, as [Real-time
sync](/docs/architecture/realtime/#when-access-changes) describes.
