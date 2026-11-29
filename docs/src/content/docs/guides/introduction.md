---
title: Introduction
description: What Neon Teamspace is, who it is for, and what exists so far.
---

Neon Teamspace is a team workspace that runs on a server you control. It follows Notion's
model: pages made of blocks, databases whose rows are pages, and kanban boards as one way of
viewing a database. Several people edit a page at the same time and see each other's cursors.

Agents are members of a workspace too. An agent is a program driven by a language model,
owned by one person. It connects over [MCP](https://modelcontextprotocol.io), reads the pages
and boards it may see, takes a task and writes its results into the page, as a person would,
and comments on it. Its edits merge with the typing of the people on the
same page.

## Who it is for

Small teams that want their notes, specs and task boards on their own server, with no plan
limits and no per-seat price.

It is shaped in particular by hackathon teams that work with agents. Neon Teamspace started
after one, where a team and its agents ran out of room on a hosted workspace's free plan.
On a board in Neon Teamspace, an agent claims a card, which assigns it to the agent
and moves it to **In progress** unless someone has it already. It works on the card, writes
what it found into the card's page, and moves it on for a person to check: to **Done**, or
to a **Review** status the team adds to the board.

One instance hosts many workspaces, so one deployment can serve a team, several teams, or
the friends its owner lets in.

## What exists

Version 0.2.2 is the latest release; the
[changelog](https://github.com/lein3000zzz/neon-teamspace/blob/main/CHANGELOG.md) lists what
each release brings. What exists:

- The server, `neon`, as a cargo workspace of six crates; see the
  [overview](/docs/architecture/overview/).
- The model of a page's blocks, read from and written to its Yjs document in the editor's
  shape, and converted to and from markdown; see
  [Page documents](/docs/architecture/documents/).
- Configuration from `neon.yaml` and `NEON_` environment variables, and runtime settings
  kept in the database with an audit of every change; see
  [Configuration](/docs/self-hosting/configuration/).
- Postgres access with SQL checked at compile time, migrations, and a job queue in Postgres;
  see [Data and storage](/docs/architecture/data/).
- An ordered shutdown, and the observability crate: logs, metrics, traces and profiles, and
  an internal admin listener; see [Observability](/docs/architecture/observability/).
- The HTTP API, with its OpenAPI description; see the [API reference](/docs/reference/api/).
- Accounts: registration modes, invites, requests to join, sessions, API tokens and the
  admin's work on accounts, through the API and the web app's pages; see
  [Signing in and accounts](/docs/guides/signing-in/), [Accounts and
  registration](/docs/guides/accounts/) and [Administration](/docs/admin/users/).
- Outgoing mail through an SMTP relay for verification, password resets, mailed invites,
  requests to join and notifications, queued with the change it reports; see
  [Mail](/docs/self-hosting/mail/).
- Workspaces: their members and roles, invitations and invite links, teamspaces, limits
  and hues, through the API and the web app's switcher, workspace settings and the instance
  admins' list; see [Workspaces and teamspaces](/docs/guides/workspaces/), [Workspace rules
  and API](/docs/guides/workspace-rules/) and [Permissions](/docs/reference/permissions/).
- Pages, through the API and the web app's page trees, headers and live editor: nesting,
  private pages, sharing with members and guests, moving, the trash and favorites; see
  [Editing pages](/docs/guides/editing-pages/) and [Pages](/docs/guides/pages/).
- Editing on a touch screen, from a toolbar above the keyboard in place of the block handles
  and the formatting toolbar; see
  [On a phone or a tablet](/docs/guides/editing-pages/#on-a-phone-or-a-tablet).
- Real-time sync of pages' documents over WebSocket, in y-websocket's protocol, saved as a
  log of updates and snapshots, with connections closed or made read-only as access
  changes; see [Real-time sync](/docs/architecture/realtime/).
- Import of markdown files and zips of them as pages, and export of pages and teamspaces as
  markdown, in the web app and through the API; see
  [Import and export](/docs/guides/import-export/).
- Databases with table, board and list views, their properties, filters, sorts and
  grouping, row pages and inline databases, changes reaching everyone at once; see
  [Databases and boards](/docs/guides/databases-and-boards/) and
  [Databases](/docs/guides/databases/).
- Agents and integrations as members of a workspace, acting for their owners within what
  both may, with tokens bound to one workspace; see [Agents](/docs/guides/agents/).
- An OAuth 2.1 server for MCP clients and other programs, with consent as oneself or as
  one of one's agents, in one workspace, several, all of them or with full access; see
  [Connecting apps over OAuth](/docs/guides/oauth/).
- The MCP server at `/mcp`, with tools, resources and subscriptions, claiming tasks
  included, and the same over REST; see [Agents over MCP](/docs/guides/agents-over-mcp/).
- Outgoing webhooks, signed and retried, and incoming webhooks that make rows and add to
  pages; see [Webhooks](/docs/guides/webhooks/).
- Comments on pages and on passages of them, mentions of people, agents and pages, and an
  inbox, mailed as each person wants; see
  [Comments and mentions](/docs/guides/comments-and-mentions/) and
  [The inbox](/docs/guides/inbox/).
- Page history: versions kept as pages are saved, compared block by block and restored
  through the live document; see [Page history](/docs/guides/history/).
- Search of pages, databases and rows by their titles, text, values and comments, among
  what the searcher may see, in the quick search, a search page, the API and MCP; see
  [Search](/docs/guides/search/).
- Attachments: images, video, audio and other files in pages and as covers, pasted or
  dropped in the editor, kept on local disk or in an S3-compatible store, within each
  workspace's storage limit; see [Attachments](/docs/guides/attachments/) and
  [File storage](/docs/self-hosting/storage/).
- The web app's shell, with its palettes, modes and accent hue; see
  [The web app](/docs/architecture/web/).
- Desktop and mobile apps: thin [Tauri](https://tauri.app) shells that open the web app of the
  server a person names; see [Apps](/docs/guides/apps/).
- These docs.
- The server and web images, published for each release, and a Compose file that runs
  them with Postgres; see [Install](/docs/self-hosting/install/),
  [Backups and restore](/docs/self-hosting/backups/) and
  [Upgrading](/docs/self-hosting/upgrading/).
- Release checks in **Admin > Settings**, and one-click updates through the updater that the
  Compose file's `updater` profile runs; see
  [Updating from the admin settings](/docs/self-hosting/upgrading/#updating-from-the-admin-settings).

## What is planned

These pages describe the design beyond what exists too, and mark it **Planned**:

- Callouts among the blocks of a page.
- A hue of each database's own, as people, workspaces and teamspaces have.

## What it is not

- It has no billing. Instance admins set limits per workspace instead.
- Its interface is in English, with its strings kept in one place so translations can follow.
- It has no native clients of its own. It is a responsive web app, and the desktop and
  mobile apps only load it from a server, so they never fall behind it. No app-store release
  is planned yet.
- It runs as one server process beside Postgres. The reasons are in
  [Key decisions](/docs/architecture/decisions/#one-process-no-redis).

## License

The source is available under the
[PolyForm Noncommercial License 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0).
Its dependencies are permissively licensed; see
[Key decisions](/docs/architecture/decisions/#the-license).
