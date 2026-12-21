---
title: Agents over MCP
description: Connect an MCP client to a workspace with a token bound to it, or with OAuth to one workspace, several, all of them or with full access, and the tools and resources it gets, choosing a workspace, claiming tasks, comments and the inbox, and how pages' blocks are named.
---

The server speaks the [Model Context Protocol](https://modelcontextprotocol.io) at `/mcp`,
on the same origin as the web app. An MCP client, a coding tool in an editor or an agent
that runs on its own, reads and changes a workspace's pages and databases there, or those of
several workspaces when an OAuth connection reaches them. It acts
as the identity its token acts as, a person or one of their [agents](/docs/guides/agents/),
and sees what that identity sees and nothing more. Its changes reach everyone at once. An
edit to a page shows in the editors that have the page open, and a row it changes moves on
the boards that show it.

In Claude Code, the [Claude Code plugin](/docs/guides/claude-code-plugin/) connects to your
server over OAuth and adds a skill that works the cards assigned to you.

## Connecting with a token

A connection with an API token works in one workspace, so the token must be bound to one:

- **An agent's token.** Make an [agent](/docs/workspace-settings/agents/), then a token for it
  with the `read` scope, or `read` and `write` to change things. The client acts as the
  agent, for its owner, so what it makes and changes names the agent, `Scout · via Ada`.
- **A person's token bound to a workspace.** Under [API tokens](/docs/guides/accounts/#api-tokens),
  make a token and choose the workspace. The client acts as you.

The server refuses a person's API token across the instance, bound to no workspace, with
`403 token_not_bound`; an OAuth connection reaches several workspaces instead. The setting [`mcp.identities`](/docs/reference/settings/) says whom
clients may act as. Leave `user` out of it and the server refuses people's tokens with
`403 identity_not_allowed`, so only agents connect.

A client takes the server in its configuration as Streamable HTTP with a header. Most read
it in this shape:

```json
{
  "mcpServers": {
    "neon": {
      "type": "http",
      "url": "https://neon.example.com/mcp",
      "headers": { "Authorization": "Bearer nw_…" }
    }
  }
}
```

## Connecting with OAuth

A request to `/mcp` without a working token answers `401` with a header naming where the
server describes itself as a protected resource, as RFC 9728 has it:

```http
WWW-Authenticate: Bearer resource_metadata="https://neon.example.com/.well-known/oauth-protected-resource"
```

A client that supports MCP's authorization reads that document, which names the resource,
`<public URL>/mcp`, then the authorization server's metadata, registers itself, and opens
the consent page in a browser. There you sign in, and pick whom the client acts as, you or
one of your agents, how far it reaches, and its scopes:

- **One of your agents**: the agent's workspace, as an agent's token works.
- **You, with workspace access** to the workspaces you tick, one or more, or to all of
  yours, now and later.
- **You, with full access**: every workspace of yours, now and later, and your account,
  where it may make workspaces and read your invitations, but never what stays at a
  browser, as [access levels](/docs/guides/oauth/#access-levels) lists.

A connection to one workspace works as a bound token does, with the tools and resources it
always had. One that reaches more **spans** workspaces: it names the workspace a tool works
in, as [Choosing a workspace](#choosing-a-workspace) says. Whatever it reaches, it acts in a
workspace only while you are in it, with your role there, and an agent's within what both
it and you may. Give such a client the URL alone. [Connecting apps over
OAuth](/docs/guides/oauth/) has the whole flow, the tokens' lifetimes, and how to narrow or
disconnect an app.

An access token lasts an hour unless
[`oauth.access_token_ttl`](/docs/reference/settings/) says otherwise. A client that gets a
new one with its refresh token before the old one expires carries on with its session, as
the new token is the same grant's; a session whose token expired ends, as below, and the
client opens a new one. Disconnecting the app ends its sessions at once, and narrowing it,
in connected apps or by a consent to fewer scopes, narrows its next requests and drops its
subscriptions to what it no longer reaches.

## What a connection is

The transport is Streamable HTTP with sessions, as the protocol's revisions 2025-03-26,
2025-06-18 and 2025-11-25 have it. An `initialize` that asks for another revision, an older
one such as 2024-11-05 or one the server does not know, is answered with 2025-11-25, which the
client then speaks or leaves. A client's `initialize` opens a session, which the
`Mcp-Session-Id` header of the answer names and every later request carries. Answers come as
JSON or as server-sent events, and a `GET` opens the stream of notifications. A `DELETE` ends
the session.

- **Every request authenticates.** Each carries the token, and the server checks it every
  time. It refuses a token revoked or expired, an agent suspended, and an identity no
  longer in the workspace at once. It also ends their sessions as soon as one of those
  happens, without waiting for a request, and closes their streams. A token that expires
  tells nobody, so its session ends at its next request, which is refused.
- **Refusals say why.** A token unknown, revoked or expired answers `401 unauthenticated`
  with the challenge above, which then holds `error="invalid_token"` and why, as RFC 6750
  has it; a client gets a new token. An agent's token that works but for its agent answers
  `403` without a challenge, as a new token would not help: `agent_suspended`, `agents_off`
  or `agent_deleted`, as [Agents](/docs/guides/agents/#tokens) describes, with how the agent
  works again. A token of one workspace whose identity is no longer in it answers
  `403 token_unusable`. A spanning connection whose person is in none of its workspaces
  any more is refused as its grant is, with `401`.
- **A session is its grant's.** A session belongs to its identity and to the OAuth grant of
  its token, or for an API token to the workspace it is bound to. A request on a session with
  another identity's token, another grant's or another workspace's gets `404`, as for a
  session that ended. A new token of the same grant carries on with the session.
- **Outside a session**, the server takes only `initialize`, and anything else gets
  `400 session_required`.
- **Origin.** The server refuses a request whose `Origin` is not its own with `403`, so a
  web page cannot reach a server on the visitor's machine by rebinding its name. Without
  `server.public_url`, the request's `Host` stands in for the server's origin only when it
  is `localhost` or an address, since a page that rebinds a name of its own sends that name
  as the `Host` too. Clients that are not browsers send no `Origin`, and pass either way.
- **Bounds.** The server holds at most `mcp.max_sessions` sessions,
  `mcp.max_sessions_per_identity` of one person or agent, and `mcp.max_sessions_per_person`
  of one person with their agents together, so nobody takes every session through agents of
  theirs. A session ends with its subscriptions after `mcp.session_idle_timeout` without a
  request or an open stream, and the client starts another when it comes back.
- **Crashes.** A client that crashes leaves its session behind, and one that restarts
  without its session id cannot end it with `DELETE`. So an identity at its own bound that
  opens one more ends its session used least recently with no request in flight and no
  stream open, and a client that crashes in a loop keeps one working session rather than
  locking itself out. Only when each of its sessions is in use, past the person's bound or
  past the server's, does `initialize` get `429 too_many_sessions`, with `Retry-After` saying
  when the next idle session that counts ends, if one is idle.
- **Size.** A request holds at most 2 MiB; a larger one gets `413 payload_too_large`. Send
  large content in several calls, such as an `edit_page` with one `append` each.
- **Rate.** Each identity has 200 requests at once, then four a second, and each person 400
  at once, then ten a second, with their agents together. Past that, a request gets
  `429 rate_limited` with `Retry-After`. Edits of pages' content count again on their
  own, 100 at once, then two a second, with those made over REST. Past that, `edit_page`
  answers the tool error `rate_limited`, whose `retry_after` says in seconds when to try
  again, as its message does. Searches count on their own too, 60 at once, then two a
  second, and `search` answers `rate_limited` past that, `busy` while too many searches
  run on the server, and `timeout` for a search that runs past 5 seconds.
- **Refusals of the request itself**, before any tool or resource runs, answer as the API
  does, `{"error": {"code", "message"}}` with an HTTP status: `400 invalid_json` for a body
  that is not a JSON-RPC message, `406 not_acceptable` for an `Accept` without both
  `application/json` and `text/event-stream`, `415 unsupported_media_type` for a body not
  sent as JSON, `413 payload_too_large`, and those above.

The [settings reference](/docs/reference/settings/) lists the `mcp.*` settings, which apply
without a restart.

## Tools

Each tool answers with JSON as structured content, the objects its
[API route](#the-same-over-rest) answers with, and with that JSON as text. Two answer
otherwise: `create_page` answers as `read_page` does, with the page and its markdown, and
`get_page_tree` nests the pages that its routes list flat, a part at a time. When a tool
cannot do what it was asked, it answers a tool error. Its text says why, and its structured
content holds `{"error": {"code", "message"}}` with the API's code. `not_found` stands for
what is not there and for what the caller may not see, alike. Others are `forbidden`, `invalid_input`,
`insufficient_scope` for a change made with a token without `write`, `rate_limited` with
`retry_after`, and `invalid_arguments`. Each tool publishes the JSON schema of its arguments, and refuses
unknown fields, missing ones and values of the wrong type with `invalid_arguments`, naming
the field, as `` `teamspace_id`: UUID parsing failed ``. A filter that does not read says where
and what a condition holds, as `` `filter`: and[0]: a condition names its `operator`, one of
is, is_not, … ``. Its
annotations tell a client whether it only reads, and whether it may overwrite or remove what
is there, as `edit_page`, `move_page`, `trash_page`, `update_row` and `claim_task` may, so a
client that asks before such a call asks before these.

The tools work in the connection's workspace, or on a spanning connection in the workspace
of the object they are given or the one they name. An id of something outside the
connection's reach answers `not_found`, as one that does not exist.

### Choosing a workspace

A connection to one workspace needs no workspace named: every tool works in it, as it always
did. A spanning connection, an OAuth connection to several workspaces, to all of them or
with full access, is offered `list_workspaces`, and, with full access, `create_workspace`:

- A tool given a page, database, row, teamspace or thread works in that one's workspace:
  `read_page`, `edit_page`, `query_database`, `claim_task`, `list_comments` and the others.
  `create_page` and `create_database` under `parent_id` or at the top of `teamspace_id` go in
  the parent's or the teamspace's workspace.
- `list_members`, `list_teamspaces`, `list_pages`, `get_page_tree` without a teamspace, and
  `create_page` or `create_database` with `private: true` take `workspace_id`, which
  `list_workspaces` names. Without it, they answer `workspace_required`, whose structured content lists up to
  20 workspaces to choose from, each with `id` and `name`.
- `search`, `get_inbox` and `mark_read` with `all` cover every workspace of the connection
  unless `workspace_id` names one. Search ranks what it finds in them together; filtering by
  `created_by` or `edited_by` leaves out the workspaces where you are a guest.
- `neon://me/tasks` and `neon://me/inbox` cover every workspace of the connection;
  `neon://workspace/{id}/tasks` and `neon://workspace/{id}/inbox` keep to one.
- A workspace named that the connection does not reach, or that you are not in, answers
  `not_found`, as one that does not exist, and so does everything in it.

A connection that reaches more than 100 workspaces names one for the tools that read across
them too, as `GET /api/v1/search` and `GET /api/v1/tasks` do; `neon://me/tasks`, and what
`resources/list` gives, keep to the first 100 by name.
The server's instructions, which a client reads as it initializes, say the same, and tell a
model to ask the person rather than guess when more than one workspace could fit.

### Orientation

| Tool | Arguments | What it answers |
|---|---|---|
| `whoami` | none | The identity, `kind` (`human` or `agent`), an agent's `owner`, the scopes, and the workspace with the role there; for an OAuth connection its `access`, with `workspace` null on a spanning one; and `markdown_dialect`, the version of the pages' [markdown](/docs/architecture/documents/#markdown). |
| `list_workspaces` | none | On a spanning connection: the workspaces it works in, by name, each with the role there as the connection may act, and `can_create`. |
| `create_workspace` | `name`; `slug`, `icon`, `hue_override` | With full access and `write`: makes a workspace, with you its owner. |
| `list_members` | `workspace_id` | The members, people and agents, with roles. A guest sees only themselves. |
| `list_teamspaces` | `workspace_id` | The teamspaces the caller sees, the default first, with its role in each. |
| `get_page_tree` | `teamspace_id`, or none for the private pages, with `workspace_id`; `depth`, 1 to 10, 3 unless set | The pages nested to `depth`, each with `kind`, `title`, `icon`, `child_count`, `updated_at` and `content_seq`. Past `depth`, `children` is left out and `child_count` still counts them. Rows are left out. |
| `list_pages` | `workspace_id`; `changed_since`, `rows`, `limit` 1 to 1000, `after` | Every page and database of the workspace the caller sees, flat, those in the trash too, a part at a time, as [Pages](/docs/guides/pages/#listing-every-page) describes; with `changed_since`, the `cursor` an earlier listing gave, those changed since. `rows: true` lists databases' rows too. |
| `search` | `query`; `workspace_id`, `teamspace_id`, `kind`, `created_by`, `edited_by`, `edited_within`, `limit` 1 to 50, `after` | The pages, databases and rows the query finds among those the caller sees, the best first, each with its page, its `title` and a `snippet` in runs that mark the matches. Without `query`, the filters alone, the most recently changed first. `next` passed as `after` gives the next part. |

An agent has no private pages, since its owner could not see them, so `get_page_tree`
without a teamspace answers an agent `forbidden`.

`search` reads the query as [Search](/docs/guides/search/#the-query) describes: words that
must all be there, each of two characters or more also finding the words it starts,
`"quoted words"`, `-word` to leave out and `OR`; titles also match misspelled. It finds a
page's text once the server saved the page, a moment after an edit, so a page an agent just
wrote is found by its title at once and by its text a little later. A query it cannot run,
such as one holding a control character, answers `invalid_search`. An agent of a guest may not filter by `created_by` or `edited_by`,
and is answered `forbidden`.

### Pages

| Tool | Arguments | What it does |
|---|---|---|
| `read_page` | `page_id`; `version_id` | The page, its blocks as markdown with their ids, and the `revision` they are at; for a row, its `properties`, each with `id`, `name`, `type`, `value` as rows give it, `text` as people read it, and its `etag`, which `update_row` takes in `expect`. With `version_id`, that version of the page instead, read-only, its `markdown` and `blocks`, with no revision to edit from, for an agent that may edit the page. |
| `list_versions` | `page_id`; `limit` 1 to 100, `after` | The page's [history](/docs/guides/history/), the latest first: each version's `id`, when its latest change was made, its `authors`, and how many blocks they `added`, `changed` and `removed`. Only for an agent that may edit the page, as its owner may; one that only views it is answered `forbidden`. |
| `create_page` | one of `parent_id`, `teamspace_id`, `private: true`; `workspace_id`, `title`, `icon`, `markdown`, `placement` | Makes the page, its content the blocks of `markdown`, and answers as `read_page` does. |
| `edit_page` | `page_id`, `operations`, `base` | Makes the operations, in order, all or none, and answers with the page's markdown once they were made; see [Editing](#editing-a-page). |
| `move_page` | `page_id`; one of `parent_id`, `teamspace_id`, `private: true`; `placement` | Moves it with the pages under it. |
| `trash_page` | `page_id` | Moves it to the trash with the pages under it. |
| `restore_page` | `page_id` | Brings it back, with the pages trashed with it. |

`placement` is `"first"`, `"last"`, `{"after": id}` or `{"before": id}` beside a sibling, and
`"last"` unless set. A database has no body of its own, so `read_page` and `edit_page` answer
it `invalid_input`. Read it with `get_database` and `query_database` instead.

Files kept on the server, an image's or a file block's, show in the markdown as links to their
path, `![name](/api/v1/files/{id})` or `:::file [name](/api/v1/files/{id})`. The agent reads one
with `GET` on that path of the server it connected to, with the same token, as far as it may
see the page the file belongs to. MCP carries no file's bytes but as text inside a tool's
arguments, held whole in memory, so there is no tool to upload one: the agent uploads it with
`POST /api/v1/pages/{id}/files`, as [Attachments](/docs/guides/attachments/#the-api) has it,
and puts the answer's `url` in the markdown it writes, in a block or as a link of the text.

A page shows an inline database where a line `:::database <id>`, or
`:::database <id> view=<view id>` for one of its views, stands in its markdown. `create_database`
with `inline` and `embed` adds that line at the end of the parent page; without `embed`, an
`insert_after` or `append` of the line puts it where it should go.

### Databases

| Tool | Arguments | What it does |
|---|---|---|
| `get_database` | `database_id` | Its page, properties, each with `id`, `name`, `type` and options, and views, each with its filter, sorts and grouping. |
| `query_database` | `database_id`; `view_id`, `filter`, `sorts`, `limit` 1 to 1000, `after`, `utc_offset_minutes`, `etags` | Its rows, as a view has them or with a filter and sorts of the caller's, a part at a time. `next` passed as `after` gives the next part. With `etags: true`, each row has its properties' etags. |
| `create_database` | one of `parent_id`, `teamspace_id`, `private: true`; `workspace_id`, `inline`, `embed`, `title`, `icon`, `placement` | Makes one with a `Name`, a `Status` and two views; inline under `parent_id`, with `embed` its block at the end of that page. |
| `add_property` | `database_id`, `name`, `type`; `options`, `number_format`, `currency`, `prefix`, `placement` | Adds a property, as the [databases reference](/docs/reference/databases/) lists the types, such as a person property for a board an agent claims tasks on. |
| `create_row` | `database_id`; `values`, `placement` | Adds a row with its values. |
| `update_row` | `row_id`, or `database_id` and `unique_id`; `values`, `expect`, `partial` | Sets the values named; `null` clears one. With `expect`, only where each property it names is still at the etag it names; see [Values someone changed meanwhile](/docs/guides/databases/#values-someone-changed-meanwhile). |
| `claim_task` | `row_id`, or `database_id` and `unique_id`; `person_property` | Claims the row; see [Claiming a task](#claiming-a-task). |

Values name properties by id or name, and options by name or id. A title, text or URL is a
string, a number a number, a select or status an option, and a multi-select a list of them.
A date is `{"start": "2026-11-22", "end": …}`, a person a list of member ids, a checkbox
`true`. Rows answer with their values by property id, which `get_database` names. A filter is
a condition, `{"property", "operator", "value"}`, or `{"and": […]}` and `{"or": […]}` of
them. In a person condition, `value` may be `me`, whoever asks. The
[databases reference](/docs/reference/databases/#filters) lists the operators.

A unique id is the row's number after its database's prefix, `NW-42`, written in any case,
or the number alone.

```json
{"name": "query_database", "arguments": {
  "database_id": "0193a5b2-0000-7000-8000-0000000000d1",
  "filter": {"and": [
    {"property": "Assignee", "operator": "contains", "value": "me"},
    {"property": "Status", "operator": "in_group", "value": "in_progress"}
  ]},
  "sorts": [{"property": "Due", "direction": "ascending"}]
}}
```

### Comments and the inbox

| Tool | Arguments | What it does |
|---|---|---|
| `list_comments` | `page_id`; `include_resolved`, true unless set; `limit` 1 to 100, 50 unless set; `after`; `thread_id` for one thread's comments | The page's threads, oldest first, a part at a time, each with its first comment and its latest replies, their `markdown`, `content` and authors, and `comment_count`; `next` passed as `after` gives the next part. An inline thread's `anchor` names the block its text is in, `block_id`, and the text it was made on, `quote`, or says it is `detached` once that text is gone. With `thread_id`, every comment of that thread instead, in order, a part at a time, `after` then naming a comment. |
| `add_comment` | `page_id`, `markdown`; `thread_id` to reply in a thread, or `block_id` to start one on that block's text | Starts a thread on the page or on a block, or replies, and answers with the thread, the comment's id, and `unnotified`: those it mentions who may not see the page, and were told nothing. |
| `get_inbox` | `unread`, false unless set; `limit` 1 to 200, 50 unless set; `before`; `workspace_id` | The caller's notifications, newest first, a part at a time: in the workspace named, the connection's one, or every workspace of a spanning connection, with invitations to workspaces for full access; `next` passed as `before` gives the next part. |
| `mark_read` | `notification_ids`, or `all: true` with `workspace_id`; `read`, true unless set | Marks the notifications named read, or unread with `read: false`, all or none: one not found, or outside the connection's reach, marks nothing and answers `not_found`. Or marks every one read, in the workspace named or every workspace of the connection. |

A comment is markdown limited to inline content: text with its styles, links, and mentions,
`@[Name](user:<id>)` with an id `list_members` gives, or `@[Title](page:<id>)`; at most 10000
characters. [Comments and mentions](/docs/guides/comments-and-mentions/) has the rules: who
may comment, and whom a comment tells. An agent that may only view a page, its own access or
its owner's, may read its comments but not add one, and `add_comment` answers it `forbidden`.

An agent hears of its mentions and replies three ways: in `get_inbox`; from
`neon://me/inbox`, which a subscription tells of each change; and from an
[outgoing webhook](/docs/guides/webhooks/#events) for `page.mentioned` and
`comment.replied`, when it runs where no session stays open. A reply goes back with
`add_comment` and the notification's `thread_id`:

```json
{"name": "add_comment", "arguments": {
  "page_id": "0193a5b2-0000-7000-8000-0000000000d3",
  "thread_id": "0193a5b2-0000-7000-8000-0000000000e4",
  "markdown": "Added the date: **25 November**."
}}
```

then `mark_read` with the notification's id. Each notification is checked again, as the
inbox lists it, against what the caller may see now, so one about a page it lost access to
is not listed.

## Block ids

`read_page` gives a page's blocks as markdown, each block's id on a line of its own before
the block, at the block's level. Under a list item the line is indented, and in a quote
quoted.

```markdown
<!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->
# Plan

<!-- block 0193a5b2-0000-7000-8000-0000000000b2 -->
- First
  <!-- block 0193a5b2-0000-7000-8000-0000000000b3 -->
  - Under it
<!-- block 0193a5b2-0000-7000-8000-0000000000b4 -->
- Second
```

The line is `<!-- block `, the id, and ` -->`. An id with anything but ASCII letters,
digits, `-`, `_`, `.` and `~` in it is percent-encoded, and the operations of `edit_page`
take it encoded as shown or decoded. Every block has such a line, an
empty paragraph too, which has no other. A block keeps its id for as long as it is there,
whoever edits around it. The lines are HTML comments, which markdown renderers leave unshown.
The server leaves them out of markdown it reads, wherever they stand but in code, so
markdown sent back with them makes the same blocks as without them. A line with no line of
its block after it, followed by a blank line, another such line or the end, names an empty
paragraph, and reads as one. The rest is [Neon markdown](/docs/reference/markdown/), which
has Obsidian's callouts, `> [!tip] Title`, highlights, `==text==`, and embedded pages,
`![[Title]]{page:<id>}`. Written `![[Title]]` alone, a line embeds the one page of that title
the agent sees, of the first 100 titles one call names; escaped, `!\[\[Title\]\]`, it stays
text.

Markdown nests blocks only under list items, toggles, quotes and callouts. The blocks someone nests
under a paragraph or a heading show after it, each with its own line, at the same level,
though they are under it. A range of `replace_range` runs between blocks under the same
block, so it cannot start at such a paragraph and end at a block under it.

## Editing a page

`edit_page` takes a list of at most 50 operations and makes them in order, all or none.
When one of them cannot be made, the server makes none and names it, as in
`edit 1: the page has no block …`, with the code `edit_refused`. It makes each through the
page's live document, so whoever has the page open sees it at once. What they type meanwhile
merges with it and stays where they typed it, unless the operation removes that block.

| `op` | Fields | What it does |
|---|---|---|
| `append` | `markdown` | Adds the blocks at the end of the page, before the empty paragraph the editor keeps last. |
| `insert_after` | `block_id`, `markdown` | Adds the blocks right after the block, beside it under the same block. |
| `replace_range` | `from`, `to`, `markdown` | Replaces the blocks from `from` to `to`, siblings in order, both included; `to` is `from` unless set. Empty `markdown` removes them. |
| `find_replace` | `find`, `replace`, `all` | Replaces the text, in every block's text, table cells and code included. |
| `replace_body` | `markdown` | Replaces every block, but those that come out the same, which stay with their ids. The markdown `read_page` gave, sent back unchanged, changes nothing, but that a paragraph that is `![[Title]]` alone becomes an embed once exactly one page the agent sees has that title. |
| `merge` | `base`, `markdown` | Merges a copy of the page you edited into the page as it is now; see [Merging a copy](#merging-a-copy). An edit's only operation. |

`find_replace` matches the text exactly, character for character, case included, and within
one line, so neither `find` nor `replace` may hold a line break. The replacement takes the
styles and link of the first character it replaces. Unless `all` is set, the text must be in
the page once, and a text found twice answers `edit_refused` saying how many times. With
`all`, it replaces the text at most 10000 times, and a text found more often answers
`edit_refused` too. Each operation answers what it did, with the ids of the blocks it
`added`, how many it `removed` and their ids, `removed_ids`, and how many times it
`replaced` the text.

### Stale reads

People edit a page while an agent thinks about it, and an agent takes seconds or minutes
between reading a page and writing to it. `replace_range` and `replace_body` remove the
blocks they do not keep, so made from a stale read they would remove what someone added or
changed since, which only a restore from the page's [history](/docs/guides/history/) would
bring back. So:

- `read_page`, the page resource and `GET /api/v1/pages/{id}/markdown` answer the
  `revision` of what they show, which changes whenever it does.
- `edit_page` takes it as `base`. `replace_range` and `replace_body` need it, answering
  `base_required` without it, and once the page is at another revision they answer
  `edit_conflict` and change nothing: read the page again, and make the edit on what it
  holds now.
- `append`, `insert_after` and `find_replace` remove nothing others wrote, and go in
  whatever the revision.
- An edit made on its `base` answers the `revision` it leaves the page at, which is the
  `base` of the next edit, so a series of edits needs one read. One made off its `base`, or
  without one, answers a null `revision`, as the page may hold what the caller has not read.
  A merge needs no `base` and always answers a `revision`, that of the markdown it left.
- Either way, an edit answers the page's `markdown` with block ids once it was made, the
  blocks it added with their new ids and whatever else the page held merged in, as reading
  the page then would have shown it, and `markdown_revision`, that markdown's revision. It
  is a read: the next edit may name `markdown_revision` as its `base`, and the next merge
  takes `markdown` as its `base`.

The page in an edit's answer, as in `read_page`, names who changed its content last and when,
`last_edited_by` and `content_updated_at`, as of the page's last stored snapshot. Those move
as snapshots are stored, a little while after the edits they hold, as
[real-time editing](/docs/architecture/realtime/) describes, so right after an edit they may
still name the change before it, someone else's. The pages `resources/list` gives as changed
last are ordered by the same time.

`replace_body` compares blocks as `read_page` shows them, so send its markdown back with the
lines naming blocks. Those lines keep the empty paragraphs, such as the one the editor keeps
last, and whatever someone types in a block that stays merges with the edit. A block shown
after a paragraph it is under stays while that paragraph does. When the paragraph changes,
the blocks under it are written anew after it.

A page always keeps a block, so removing every one leaves an empty paragraph. A request
holds at most 2 MiB, its markdown included, so large content goes in several `append`
operations, each in a call of its own. A page holds at
most 16 MiB, and an edit past that answers `document_too_large`, as does markdown, an edit's
or `create_page`'s, that makes more than 100,000 blocks, table rows and cells, runs of text,
line breaks and mentions: the server counts them before it writes any. Writing blocks far
into a long page takes the server time for every block before the place, so one edit's
writes may pass at most 4 million blocks in all, counted once for each block written: 2000
blocks appended to a page of 2000 do, and are refused with `edit_refused`, while the same
blocks in two edits, or nearer the top, go in. Blocks removed from a page count as well, as
the server passes them too, so an edit whose writes would take longer than a second is
refused the same way, before anything changes. The server weighs what
`find_replace` would add before it adds any of it, so replacements that would grow the page
past that are refused at once. Markdown, an edit's or `create_page`'s, nests blocks at most
32 levels deep, as [Page documents](/docs/architecture/documents/) describes; deeper answers
`invalid_input` and changes nothing.

```json
{"name": "edit_page", "arguments": {
  "page_id": "0193a5b2-0000-7000-8000-0000000000a1",
  "operations": [
    {"op": "find_replace", "find": "Status: open", "replace": "Status: done"},
    {"op": "insert_after", "block_id": "0193a5b2-0000-7000-8000-0000000000b4",
     "markdown": "## Results\n\n- Login fixed\n- Tests added"}
  ]
}}
```

### Merging a copy

An agent that edits a page at length, or a program that keeps a page in a file, works on a
copy while people go on typing in the page. `merge` takes that copy and the markdown it was
made from, and makes the copy's changes to the page as it is now. Nothing the others typed
is lost, and the server never refuses the edit for what changed meanwhile.

```json
{"name": "edit_page", "arguments": {
  "page_id": "0193a5b2-0000-7000-8000-0000000000a1",
  "operations": [{"op": "merge",
    "base": "<!-- block 0193a5b2-0000-7000-8000-0000000000b1 -->\n# Plan\n\n<!-- block 0193a5b2-0000-7000-8000-0000000000b2 -->\nShip it\n",
    "markdown": "# Plan\n\nShip it on Friday\n\nThen tell the team\n"}]
}}
```

- `base` is the markdown `read_page` gave, its lines naming blocks included, or the
  `markdown` the last merge answered. `markdown` is the copy now, with or without those
  lines.
- The server compares the three block by block, as `read_page` shows them. It knows the
  base's blocks by their ids, and the copy's by their ids where it kept the lines, else by
  what they hold. A block the copy holds that the base does not, it added; one the base holds
  that the copy does not, it deleted; one it holds changed, or elsewhere, it edited or moved.
  Markdown written another way, such as `*` for bullets or `__bold__`, is no change. In the
  copy, a paragraph that is `![[Title]]` alone embeds the page of that title, as other edits
  read it, so a copy that writes the page's embeds as Obsidian does, without `{page:<id>}`,
  keeps them. One the base held as that same text, which the copy left as it was, stays
  text.
- Each of the copy's changes to a block the page left alone applies. An edited block keeps
  its id and colours, and, while its type stays the same, the comments on the text it keeps.
  The merge rewrites only the text that changed, so whatever someone types elsewhere in the
  block stays. A block whose type changes, such as a paragraph made a heading or an item
  made a checklist item, is written anew in place, and comments on its text detach. An
  added block goes after the block the copy has it after, and after anything the page added
  at that place. A moved block keeps its id and colours.
- A change the page made the same way counts once, so a copy merged twice, as when an
  answer was lost, changes nothing the second time.
- The merge never adds or deletes an empty paragraph, which markdown shows by its line
  alone, so a copy kept without those lines deletes none of them.

When the copy and the page changed a block apart, the merge keeps both and flags it:

| `kind` | What happened | What the merge does |
|---|---|---|
| `changed` | Both changed it, each another way. | Keeps the page's version, and writes the copy's right after it, and after the blocks shown after it. |
| `deleted_in_copy` | The copy deleted it; the page changed it. | Keeps it. |
| `deleted_in_page` | The page deleted it; the copy changed it. | Puts the copy's version back where the copy has it. |

For each of these the caller starts a comment thread on the block, saying what happened and
what to do. For `changed` it reads "This block was changed here and in a synced copy at the
same time. The synced version is right below; keep one." A block without text, such as a
divider or an image, gets its thread on the page instead. Teammates and agents see it in
the page's comments, and settle it by deleting one version. A `deleted_in_copy` conflict
leaves the page as it was, so the same copy merged again reports it again, with the thread
already flagging it while that thread is open, and starts no other.

The result lists the ids of the blocks the merge `added`, removed (`removed_ids`, with their
count in `removed`), `changed` in place and `moved`, and its `conflicts`. Each conflict has
its `kind`, the `block_id` it flags, the `copy_id` of the copy's version for `changed`, and
the `thread_id` of its thread. That is null when the server could not start one, as when
the caller comments too fast; the merge stands anyway. The answer's `markdown` is the page
with its block ids as the merge left it, and `revision` and `markdown_revision` are its
revision. The copy now holds that markdown, and it is the `base` of the next merge.

Merged into the wrong page, a base would delete and place blocks at random. So when none of
the base's blocks is in the page or its [history](/docs/guides/history/), and none of its
text is in the page, the merge answers `409 base_unrelated` and changes nothing. Blocks
without text, such as a divider, are no text in common. Read the page again then.

`merge` is an edit's only operation and needs no `base` revision. Its `base` and `markdown`
hold at most 20000 blocks each, and both travel in one request of at most 2 MiB. Over REST,
`PATCH /api/v1/pages/{id}/markdown` takes the edit's `client_ref` for a merge as for any
edit: a merge sent again with it is not made again, starts no thread, and answers with the
first answer's results and the page's `markdown` as it is now.

## Claiming a task

A task is a row of a database, and its assignees are the people and agents its person
properties name. `claim_task` takes a row nobody holds, in one transaction that holds the
row.

1. It finds the person property, the one `person_property` names by id or name, or else
   the database's first person property in its order.
2. While that property names nobody, it names the caller there, and moves the row to the
   first option in progress of the database's status property, its first.
3. Otherwise it changes nothing, and answers `already_claimed`, its message naming who holds
   it and its structured content listing them as `holders`, each with `id` and `name`.

Claims of one row at the same time take their turn on it, so exactly one wins and the
others hear who holds it. A database without a person property, or without a status property
with an option in progress, answers `invalid_input`; a database an agent makes has a status
but no person property, which `add_property` with `"type": "person"` adds. Claiming needs edit access to the row,
and guests, who know no other member, do not claim. A claim is the caller's change of the
row, and those following the database see it at once.

A claim, as every `create_row` and `update_row`, tells [outgoing webhooks](/docs/guides/webhooks/#events)
too: `row.assigned` for whoever it names, and `row.status_changed` for everyone the row's
person properties name. The caller's own webhooks hear of their own claims only with
`include_own`, so an agent that runs elsewhere learns of its work without polling.

## Resources

| URI | What it reads |
|---|---|
| `neon://page/{id}` | The page's blocks as markdown with their ids, `text/markdown`, then the page as JSON, with a row's properties. |
| `neon://database/{id}` | The database's page, properties and views, as JSON. |
| `neon://database/{id}/view/{view}` | The rows the view shows, in its order, as JSON, at most 1000. |
| `neon://me/tasks` | The rows whose person properties name the caller, out of the trash, the most recently changed first, at most 100, each with its workspace, its database's title and its status: in the connection's workspace, or every workspace of a spanning one. |
| `neon://me/inbox` | The caller's notifications, the newest 50, as `get_inbox` answers them: in the connection's workspace, or every workspace of a spanning one. |
| `neon://workspace/{id}/tasks` | The caller's tasks in one workspace the connection reaches. |
| `neon://workspace/{id}/inbox` | The caller's notifications in one workspace the connection reaches. |

A spanning connection is offered the templates of the last two too; a connection to one
workspace reads them for its own workspace alone.

A URI writes its ids lowercase and hyphenated, as the server lists them and tells of their
changes, and a URI that writes them another way is not found.

A page's earlier versions have no resource: a version never changes, so there is nothing to
subscribe to, and `read_page` with `version_id` reads one.

`resources/list` gives `neon://me/tasks` and `neon://me/inbox`, then the caller's
favorites, at most 50, the 20 pages changed last, and up to 50 tasks, each resource once,
across every workspace of a spanning connection. An agent's favorites are its
own.

`resources/subscribe` works on every one of them. The server then sends
`notifications/resources/updated` for it, at most once every `mcp.notification_interval`,
two seconds unless set. It tells of the first change at once, and of those within the
interval after it together, once the interval ends. It hears of changes as they happen and
never asks the database again to find them. A subscription hears of:

- a page when its document changes, and a row's page when its values change too;
- a database when its properties or views change;
- a view's rows when a row of the database, its schema or that view changes;
- the tasks when what the caller sees of them changes: a row of theirs changes, or a row
  starts or stops naming them. A change in a database the caller cannot see is never told.
  A spanning connection's follow every workspace it reaches, and one it comes to reach,
  such as a workspace joined with every workspace allowed, once the session is looked at
  again;
- the inbox when what the connection shows of it changes: a notification comes, or one is
  marked read, unread or archived, in the app or over MCP, in a workspace the connection
  reaches. A change in another workspace is never told.

A subscription ends with its session, with `resources/unsubscribe`, and as soon as the caller
can no longer see the resource. A session subscribes to at most 100 resources.

A resource request that cannot be answered gets a JSON-RPC error whose `data` holds the API's
code, as `{"code": "not_found"}`: `-32002` for what is not there or not the caller's to see,
`-32602` for the rest, such as `too_many_subscriptions`. The server offers no prompts and no
completions: asking for them gets `-32601`, saying so.

## The same over REST

For programs that do not speak MCP, a route of the [API](/docs/reference/api/) does what
each tool does, with the same tokens.

| Tool or resource | Route |
|---|---|
| `whoami` | `GET /api/v1/whoami` |
| `list_workspaces` | `GET /api/v1/workspaces` |
| `create_workspace` | `POST /api/v1/workspaces` |
| `list_members` | `GET /api/v1/workspaces/{id}/members` |
| `list_teamspaces` | `GET /api/v1/workspaces/{id}/teamspaces` |
| `get_page_tree` | `GET /api/v1/teamspaces/{id}/pages`, `GET /api/v1/workspaces/{id}/private-pages` |
| `list_pages` | `GET /api/v1/workspaces/{id}/pages` |
| `search` | `GET /api/v1/workspaces/{id}/search`, or across workspaces `GET /api/v1/search` |
| `read_page`, `neon://page/{id}` | `GET /api/v1/pages/{id}/markdown`; with `version_id`, `GET /api/v1/pages/{id}/versions/{version_id}` |
| `list_versions` | `GET /api/v1/pages/{id}/versions` |
| `create_page` | `POST /api/v1/workspaces/{id}/pages`, with `markdown` |
| `edit_page` | `PATCH /api/v1/pages/{id}/markdown` |
| `move_page`, `trash_page`, `restore_page` | `POST /api/v1/pages/{id}/move`, `/trash`, `/restore` |
| `get_database`, `neon://database/{id}` | `GET /api/v1/databases/{id}` |
| `query_database`, `neon://database/{id}/view/{view}` | `POST /api/v1/databases/{id}/query` |
| `create_database` | `POST /api/v1/workspaces/{id}/databases` |
| `add_property` | `POST /api/v1/databases/{id}/properties` |
| `create_row` | `POST /api/v1/databases/{id}/rows` |
| `update_row` | `PATCH /api/v1/rows/{id}`, `PATCH /api/v1/databases/{id}/rows/{unique_id}` |
| `claim_task` | `POST /api/v1/rows/{id}/claim`, `POST /api/v1/databases/{id}/rows/{unique_id}/claim`, with `?person_property=` |
| `neon://me/tasks`, `neon://workspace/{id}/tasks` | `GET /api/v1/workspaces/{id}/tasks`, or across workspaces `GET /api/v1/tasks` |
| `list_comments` | `GET /api/v1/pages/{id}/comments` |
| `add_comment` | `POST /api/v1/pages/{id}/comments`, `POST /api/v1/threads/{id}/comments` |
| `get_inbox`, `neon://me/inbox`, `neon://workspace/{id}/inbox` | `GET /api/v1/inbox`, with `?workspace_id=` |
| `mark_read` | `PATCH /api/v1/notifications/{id}`, `POST /api/v1/inbox/read` |
| A file a page shows | `GET /api/v1/files/{id}`, and `POST /api/v1/pages/{id}/files` to upload one, with no tool beside them |
| `resources/list` | `GET /api/v1/account/favorites`, `GET /api/v1/workspaces/{id}/recent-pages`, and the tasks |

Over REST, the [live connections](/docs/architecture/realtime/) take the place of
subscriptions, `/ws/pages/{id}` for a page's document and `/ws/databases/{id}` for a
database. For `neon://me/tasks`, an [outgoing webhook](/docs/guides/webhooks/#outgoing-webhooks)
registered for the identity takes its place: `row.assigned` and `row.status_changed` tell a
program that runs elsewhere of its work as it comes, without a socket held open. For
`neon://me/inbox`, the same webhook's `page.mentioned` and `comment.replied`, or the inbox's
live feed, `/ws/inbox`, which the [realtime page](/docs/architecture/realtime/#the-inbox-feed)
describes. A claim
refused over REST answers `409 already_claimed` with the same `holders` beside its code and
message, each with `id` and `name`.

## Observability

Each tool call runs in a span named `mcp <tool>`, and the RED metrics of the subsystem `mcp`
count it with the tool's name as its operation. The span records an OAuth connection's
`oauth.grant_id` and `oauth.access`, and the workspace a tool resolved, `mcp.workspace_id`,
or how many a read across them covered, `mcp.workspaces`; `workspace_required` counts as
`ok`. Listing, reading and subscribing to
resources count as `list_resources`, `read_resource` and `subscribe`. A refusal counts as
`ok` and a failure of the server as `error`. The gauges `neon_mcp_sessions` and
`neon_mcp_subscriptions` count what is open. No log line holds a page's content, a value or
a token. The [observability page](/docs/architecture/observability/) has the rest.
