---
title: Connecting apps over OAuth
description: The OAuth 2.1 server MCP clients and other programs connect through - discovery, registration, the code flow with PKCE, consent, identities and access levels, token lifetimes and rotation, revocation and connected apps.
---

MCP clients, and any other program, connect to Neon Teamspace with OAuth 2.1 instead of a
token someone copies by hand. The program registers itself, sends the person to a consent
page, and gets tokens that act as them or as one of their [agents](/docs/guides/agents/),
with the scopes they allowed. Acting as the person, it works in one workspace, in several,
in every workspace of theirs, or with full access, as they chose; acting as an agent, in the
agent's workspace. Everything the tokens do goes through the same rules as everything else:
a token never passes its person's own memberships and roles, and an agent may do only what
both it and its owner may.

## How a client connects

1. **Discovery.** A client that calls `/mcp` without a token gets `401` with
   `WWW-Authenticate: Bearer resource_metadata="<public URL>/.well-known/oauth-protected-resource"`.
   That document (RFC 9728) names the resource, `<public URL>/mcp`, and the authorization
   server, the public URL itself, whose metadata is at
   `/.well-known/oauth-authorization-server` (RFC 8414).
2. **Registration.** The client registers itself at the registration endpoint (RFC 7591)
   with its name and its redirect URIs, and gets a `client_id`. Every client is public, with
   no secret: PKCE stands in for one.
3. **Authorization.** The client sends the browser to the authorization endpoint with
   `response_type=code`, its `client_id`, one of its `redirect_uri`s, a PKCE
   `code_challenge` with `code_challenge_method=S256`, and optionally `scope`, `state` and
   `resource`. The endpoint checks them and sends the browser on to the consent page.
4. **Consent.** The person signs in if they have not, then chooses whom the client acts as,
   how far it reaches and its scopes, and allows or denies it. The browser goes back to the
   redirect URI with a `code`, or with `error=access_denied`, and with `state` and `iss`
   either way.
5. **Tokens.** The client exchanges the code at the token endpoint, with the
   `code_verifier`, for an access token and a refresh token, and sends the access token as
   `Authorization: Bearer nwo_…` to [`/mcp`](/docs/guides/agents-over-mcp/) or to the REST
   API. When it expires, the refresh token gets a new pair.

## Endpoints

| Endpoint | What it is |
|---|---|
| `GET /.well-known/oauth-authorization-server` | The authorization server's metadata (RFC 8414). |
| `GET /.well-known/oauth-protected-resource` | The MCP endpoint's metadata (RFC 9728), also at `/.well-known/oauth-protected-resource/mcp`. |
| `GET /.well-known/oauth-protected-resource/api/v1` | The REST API's metadata. |
| `POST /api/v1/oauth/register` | Dynamic client registration (RFC 7591), JSON. |
| `GET /api/v1/oauth/authorize` | The authorization endpoint, which sends the browser to the consent page. |
| `POST /api/v1/oauth/token` | The token endpoint, a form: `authorization_code` and `refresh_token`. |
| `POST /api/v1/oauth/revoke` | Token revocation (RFC 7009), a form. |

The metadata, the registration, the token endpoint and revocation allow CORS from any
origin, without credentials, so a client running in a browser can use them; nothing else
does. They answer errors in OAuth's own shape, `{"error": "invalid_grant",
"error_description": "…"}`, with:

| Status | When |
|---|---|
| `400` | Most refusals, such as `invalid_request`, `invalid_grant`, `invalid_scope` or `invalid_redirect_uri`. |
| `401` | `invalid_client`: the `client_id` names no client. |
| `403` | `registration_off`: clients do not register themselves while `oauth.registration` is off. |
| `413` | A body larger than the endpoint reads: 64 KiB for a registration, 16 KiB for a form. |
| `429` | `rate_limited`, with `Retry-After`; or `too_many_clients`, too many clients registered from the same place wait unconnected. |
| `503` | `temporarily_unavailable`: too many clients wait unconnected. |
| `500` | `server_error`: the server failed. |

A form holds each parameter once, and at most 16 of them. The routes the consent page and
the connected apps use answer in the API's own shape. The
[API reference](/docs/reference/api/) has every field.

Every URL the metadata names, and the `iss` of every answer, is below `server.public_url`.
Set it in production. Without it, the server names itself after the host each request was
sent to, over `https` when a trusted proxy says it forwarded https: enough on one machine,
but clients compare these URLs, and a public URL keeps them the same everywhere.

## Registering a client

```sh
curl -s https://neon.example.com/api/v1/oauth/register \
  -H 'Content-Type: application/json' \
  -d '{"client_name": "My agent", "redirect_uris": ["http://127.0.0.1:8976/callback"]}'
```

A client registers one to ten redirect URIs, each one of:

- `https`, to any host;
- `http` to this machine alone, `127.0.0.1`, `[::1]` or `localhost`, for a program that
  listens there (RFC 8252);
- a scheme of a native app's own, such as `com.example.app:/callback`, but never one that
  the browser or the system runs or reads itself, such as `javascript:`, `data:`, `file:`,
  `ms-…:` or `x-…:`.

None may hold a fragment, a user name or password, spaces or control characters. Its grant
types are `authorization_code` and `refresh_token`, its response type `code`, and its
`token_endpoint_auth_method` `none`; another method asked for is replaced by `none`, and the
answer says so. Its name, at most 100 characters, is kept without control characters or the
invisible ones that reorder text, and the consent page shows it as the client's own word.

Anyone may register a client, so registering is bounded by where it comes from: an IPv4
address, or the /64 network of an IPv6 address, as one machine, home or office picks its
IPv6 addresses within a /64 at will. Each registers a few at a time, the
`oauth-register:source:` rate limit, and has at most
`oauth.max_unused_clients_per_source` clients that nobody connected at once, past which it
gets `429 too_many_clients` while others still register. At most `oauth.max_unused_clients`
clients that nobody connected wait at once from everywhere together, past which registering
answers `503 temporarily_unavailable`. Either way, connecting one of them, or the hourly
cleanup removing some, makes room. A client nobody connected, or whose connections all
ended, is removed `oauth.unused_client_ttl` after it registered or was last used; it
registers again the next time it connects. With `oauth.registration` off, no client
registers, the metadata names no registration endpoint, and those registered keep working.

## The authorization request

The authorization endpoint checks, in order: the client, the redirect URI, which must be
one the client registered character for character but for the port of an `http` loopback
address, the response type, PKCE with `S256`, whose `plain` method is refused, the scopes,
`read`, `write` and `admin`, the state, at most 1024 printable ASCII characters, and the
resource. Each parameter may be sent once.

A request that does not hold sends the browser to the consent page with its problem, which
the page shows, such as `redirect_uri_mismatch` or `pkce_required`. It is never sent to the
client's redirect URI on its own: anyone may register a client with any redirect URI, and
the server would otherwise send people's browsers wherever a stranger chose (RFC 9700,
section 4.11.2). Only the person's own answer, allowing or denying, sends the browser back.

The `resource` (RFC 8707) is `<public URL>/mcp`, the default, or `<public URL>/api/v1`, the
REST API; anything else is `invalid_target`. Both are this server, which checks every token
itself, so a token issued for either works at both, within its access and scopes. The
token endpoint takes a `resource` too: exchanging a code, it must be the one the code was
given for; refreshing, the one the grant was last allowed for, as allowing again replaces
it with the grant's scopes. Another is `invalid_target`, and leaves the code or refresh
token as it was.

## Consent

The consent page is part of the web app, at `/oauth/consent`, and needs a browser session:
someone signed out signs in first and comes back to the same request. It shows the client's
name, with a warning that nobody checked it, and the scheme, host and port the browser goes
back to, with letters of other alphabets written in ASCII so that a lookalike shows as one.

The person chooses:

- **Whom the client acts as.** *Me* is offered while the setting
  [`mcp.identities`](/docs/reference/settings/) holds `user`. Each of their agents that
  works is offered by name with its workspace's, while `mcp.identities` holds `agent` and
  that workspace has its agents on; guests own no agents. Both are on by default.
- **How far it reaches**, acting as the person:
  - **Workspace access**, the default: the workspaces they tick, at least one, the one they
    came from ticked to start with, or **All my workspaces, now and later**. A person in no
    workspace yet may choose all of them, to connect for later. **Allow** waits until a
    workspace is ticked.
  - **Full access**, never the default and marked as the powerful choice: it acts as them
    anywhere in Neon Teamspace, as the next section says. Choosing it shows a warning that
    says what full access cannot do, and the button reads **Allow full access**. It is
    offered while `oauth.full_access` is on.

  An agent works in its own workspace alone, with workspace access, as an agent is a member
  of one workspace.
- **The scopes.** Every connection reads. `write` lets it change what it acts as may
  change. `admin` lets it do the admin work its person may do: with workspace access to
  some, offered when they own or administer a workspace they ticked; with every workspace
  and full access, always, as those reach the workspaces they may own later. An agent never
  gets it. The scopes the client asked for start ticked, read and write when it asked for
  none.

**Allow** and **Deny** are sent from the session alone, and like every request that changes
something with a cookie, only from the server's own origin; a token cannot approve
anything. Allowing makes a **grant**: the person's consent for that client and identity,
with how far it reaches and those scopes.

Allowing again replaces a grant:

- For **one workspace**, an agent's or the person's with one workspace ticked, the grant of
  the same client, identity and workspace: its scopes and resource are replaced, as they
  always were.
- For **several workspaces, all of them or full access**, the one wider grant of the same
  client acting as the person: its access, workspaces, scopes and resource are replaced. A
  wider consent leaves the same client's grants to one workspace as they are; connected apps
  shows both, and the hourly cleanup removes a grant once none of its tokens works.

Allowing fewer scopes or less access narrows every token of the grant at once, and the page
and database connections they hold open with them: one that edited and may now only read
goes read-only. The approval takes `workspace_id` for one workspace, as it always did,
`workspace_ids` for several, `all_workspaces: true`, or `access: "full"`; the
[API reference](/docs/reference/api/) has the errors, such as `invalid_access` and
`access_unavailable`.

## Access levels

| Level | Reaches |
|---|---|
| Workspace access to one workspace | That workspace, as every grant made before access levels and every agent's. |
| Workspace access to some | The workspaces ticked, and those alone. |
| Workspace access to all | Every workspace the person is in, now and later. |
| Full access | Every workspace the person is in, now and later, and their account: making workspaces, their inbox with invitations, their preferences, and an instance admin's admin pages with the `admin` scope. |

Whatever the level, a token acts in a workspace only while its person is in it, with their
role there, and without the `admin` scope it is a member at most: an owner's token with
`read write` manages nothing. A person removed from a workspace loses it in every
connection at once.

Full access is what the person may do in Neon Teamspace but for a short list that stays with
them, signed in at a browser, so that a token that leaked cannot take the account over or
keep itself alive. The consent page says so in a sentence: full access cannot change their
password or email, see or end their sessions, make or revoke API tokens or connected apps,
or delete their account, and it cannot delete or hand over a workspace or change the
server's secret settings.

| Action | Routes | Why it stays at a browser |
|---|---|---|
| Change the password | `POST /api/v1/account/password` | A token that sets the password owns the account for good. |
| Change the email | none yet | A new address takes password resets with it. |
| List the browser sessions | `GET /api/v1/account/sessions` | Where and on what the person signs in. API tokens, which the person makes at a browser for their own scripts, read it as before. |
| End sessions | `DELETE /api/v1/account/sessions`, `DELETE /api/v1/account/sessions/{id}` | Signing the person out lets a token act unseen. |
| Make or revoke API tokens | `POST /api/v1/account/tokens`, `DELETE /api/v1/account/tokens/{id}` | A token that makes tokens outlives its own revocation. |
| Make or revoke agents' tokens | `POST`, `DELETE /api/v1/workspaces/{id}/agents/{agent_id}/tokens…` | The same, through an agent. |
| Connect apps | `POST /api/v1/oauth/consent`, `/approve`, `/deny` | A token cannot grant access to itself or another client, nor widen. |
| Disconnect or narrow apps | `DELETE /api/v1/account/connected-apps/{id}`, `PUT …/{id}/access`, `DELETE /api/v1/workspaces/{id}/connected-apps/{app_id}` | A token cannot cut the person's other apps off. |
| Delete the account | none yet | It cannot be undone. |
| Delete a workspace | `DELETE /api/v1/workspaces/{id}` | It cannot be undone. |
| Hand a workspace over | `POST /api/v1/workspaces/{id}/transfer` | It gives a team's work away. |
| Make an account with a password | `POST /api/v1/admin/users` | An account its holder signs in to at a browser. |
| Change a role, disable or enable an account | `PATCH /api/v1/admin/users/{id}` | Making admins, or locking admins out. |
| Change a browser-only setting | `PATCH /api/v1/admin/settings` | Secrets, where they go, and what tokens may do, `oauth.full_access` among them. |
| Send a test mail to another address than the admin's own | `POST /api/v1/admin/mail/test` with `to` | A token that leaked would mail strangers from the instance. |
| Update the server | `POST /api/v1/admin/updates/apply` | It replaces the running server. |
| Delete any workspace as an instance admin | `DELETE /api/v1/admin/workspaces/{id}` | It cannot be undone. |

Each answers a full-access token `403 forbidden`, and the server logs `OAuth token refused a
browser-only action` with the grant's id, so a token probing them shows. No route turns a
token into a session cookie.

## Codes and tokens

| What | Lasts | Kept as |
|---|---|---|
| Authorization code | 60 seconds, once | SHA-256, bound to its client, redirect URI, PKCE challenge, grant, scopes and resource |
| Access token, `nwo_` and 43 characters | `oauth.access_token_ttl`, 1 hour by default | SHA-256 |
| Refresh token, `nwr_` and 43 characters | `oauth.refresh_token_ttl`, 30 days by default, once | SHA-256 |

Each is 32 random bytes, in base64url, shown once. The exchange of a code needs the client
it was given to, the redirect URI it was sent to and the PKCE verifier of its challenge; a
mistake in any of them is `invalid_grant`, and leaves the code to use within its minute.
Each refresh replaces the refresh token with a new one. A refresh may ask for fewer scopes
with `scope`, never more than its refresh token had, and never more than the grant has now.

A code or a refresh token used a second time means one of the two uses was a copy, and
which cannot be told: the grant is revoked, with every token issued from it, the thief's and
the client's alike, and the person connects the client again. So a refresh token spent is
kept until it would have expired, to catch a second use, and each grant exchanges a code or
refresh token a few at a time, 10 at once and then one every 30 seconds, the
`oauth-token:grant:` rate limit, which bounds how many one grant keeps. Past it the token
endpoint answers `429 rate_limited` with `Retry-After`, and the refresh token stays
unspent. A second use is never held back.

### Sending a refresh again

A client may send a refresh and never hear the answer: a phone suspends the app, or the
connection drops. Its next refresh then sends the old refresh token again. So for 30 seconds
after a refresh token's exchange, the same client sending it again, while neither token that
exchange gave was used, is given those same two tokens again, the access token with what is
left of its lifetime, and nothing is revoked. The grace ends at once:

- after 30 seconds: the token sent again ends the grant, as above;
- once the new access token authenticated a request, or the new refresh token was exchanged:
  the client had its answer, so the old token again is a copy's, and ends the grant;
- for any other client, at any time: the token sent by another `client_id` ends the grant.

The server keeps no token to give again. The exchange makes the new tokens' secrets from the
refresh token it spends and a random seed it keeps beside its hash, which makes nothing
without that refresh token, and the hourly cleanup forgets the seed once the 30 seconds
passed. A client still sends one refresh at a time, and keeps the new refresh token before it
uses the new access token.

## When tokens stop

A grant is read again with every request, so its tokens stop at once when:

- it is revoked, by the client, by the person or, for an agent, by the workspace's owners
  and admins;
- the person is disabled, or is in none of the workspaces it names: for one workspace, out
  of it; for some, out of every one of them. Every workspace and full access reach the
  workspaces they join later, and stop for neither;
- the agent it acts as is suspended, turned off or deleted, or handed to someone else, which
  revokes its grants as it does its tokens;
- `mcp.identities` no longer holds the mode it acts in;
- for full access, `oauth.full_access` is off. Its tokens work again once it is back on.

The page and database connections opened with them close as an API token's do when it
ends. A refresh refused for one of those reasons leaves the refresh token as it was, so a
client whose agent was suspended for a while carries on once it resumes. Meanwhile, an
access token that has not expired, whose grant stopped for its agent's status alone,
answers `403` with `agent_suspended`, `agents_off` or `agent_deleted`, as an
[agent's token](/docs/guides/agents/#tokens) does, rather than `401`, so the client waits
rather than connecting again.

## What a token reaches

A token reaches what it was given that its grant still has: narrowing a grant narrows every
token at once, and allowing more later widens no token issued before. A workspace outside
its reach, or one its person is not in, answers as one that does not exist, `404
not_found`, and so does every page, database, row, comment, file or notification in it.

- **One workspace** acts as a token bound to that workspace: another answers `404
  not_found`, and the account's routes, `/api/v1/me/notifications` among them, and the
  instance admins' answer `403 token_bound`. See [tokens bound to one
  workspace](/docs/guides/agents/#tokens-bound-to-one-workspace).
- **Some workspaces, or all of them**, act so in each workspace they reach. The account's
  routes answer `403 token_bound`, saying that they need full access.
- **Full access** acts as a person's API token across the instance: the account's routes
  take it, and an instance admin's with `admin` does the admin pages' work, but for the
  routes of [access levels](#access-levels).

| Routes | Workspace access, some or all | Full access |
|---|---|---|
| A workspace's routes and what is in it: pages, databases, rows, comments, files, history, teamspaces, members, agents, webhooks, `/workspaces/{id}/search`, `/ws/pages`, `/ws/databases` | the workspaces it reaches that the person is in; any other answers as missing | every workspace the person is in |
| `GET /api/v1/workspaces` | those it reaches; `can_create` false | all; `can_create` as `workspaces.creation` says |
| `POST /api/v1/workspaces` | `403 token_bound` | yes, with `write` |
| `/api/v1/account/me`, preferences, invitations, `/me/notifications`, invite links, the lists of tokens and connected apps | `403 token_bound` | yes |
| `GET /api/v1/account/sessions` | `403 token_bound` | `403 forbidden` |
| `/api/v1/account/favorites` | those of its workspaces | all |
| `/api/v1/inbox`, `/ws/inbox` | its workspaces, no invitations | all, with invitations |
| `/api/v1/admin/*` | `403 token_bound` | an instance admin with `admin`, but for the browser-only routes |
| `GET /api/v1/search`, `GET /api/v1/tasks` | its workspaces | all |
| `GET /api/v1/whoami` | yes, with `access` | yes, with `access` |

`GET /api/v1/search` and `GET /api/v1/tasks` cover at most 100 workspaces at once. A caller
in more of them that names none with `workspace_id` gets `400 workspace_required`, whose
`workspaces` names up to 20 of them to choose from, each with `id` and `name`.

`GET /api/v1/whoami` answers an OAuth token with its `access`: its `level`, `workspaces` or
`full`, whether it is `all_workspaces`, and the `workspace_ids` it names. Its `workspace` is
set for a token of one workspace. The [permissions](/docs/reference/permissions/) page has
the rules.

## Revoking and connected apps

A client signs out with the revocation endpoint, with the token and its `client_id`: the
grant of the token ends, with every token of it. A token that is unknown, or another
client's, changes nothing, and the answer is the same.

People see the apps they connected under **Account**, **Connected apps**: each one's
client, how far it reaches under **Access**, whom it acts as, scopes, and when it was
connected and last used, with **Change access** and **Disconnect** for each, at a browser.
Access reads **Full access**, marked as the powerful one with a warning glyph, **All
workspaces**, or the workspaces it names, each one they left marked *(you left it)*. An app
none of whose workspaces they are in any more shows as **Stopped**,
`connected_by_in_workspace` false in the API: its tokens are refused, and work again should
they come back, unless they disconnect it. Each workspace an app names says whether they
are in it, `connected_by_in`.

They may narrow an app at once, from a browser session: from full access to every workspace
or some, from every workspace to some of those they are in now, from some to fewer, and to
fewer scopes; an agent's app narrows its scopes alone. **Change access** offers only those
choices, with read always kept, and says how to give the app more. Every token of it keeps
to that at once, and a refresh keeps it too. Giving an app more, wider access or a scope it
does not have, is `400 invalid_access` or `invalid_scope`: connect it again from the app,
and choose on the consent page. Narrowing leaves when it was last consented to as it was.
The workspace's owners and admins see the apps that act as any of its agents under the
workspace's [Agents](/docs/workspace-settings/agents/) settings, and the other members those
of their own agents, with **Disconnect** too.

| Route | What it does |
|---|---|
| `GET /api/v1/account/connected-apps` | The person's grants, as themselves or as their agents, each with its `access`. `workspace` is set for a grant of one workspace, every agent's and every grant made before access levels, and null for the others. |
| `PUT /api/v1/account/connected-apps/{id}/access` | Narrows one, at a browser: the whole new state, `access`, `all_workspaces`, `workspace_ids` and `scopes`. |
| `DELETE /api/v1/account/connected-apps/{id}` | Revokes one, at a browser. |
| `GET /api/v1/workspaces/{id}/connected-apps` | The grants acting as the workspace's agents that the caller may see. |
| `DELETE /api/v1/workspaces/{id}/connected-apps/{app_id}` | Revokes one, for the agent's owner and the workspace's owners and admins, at a browser. |

The hourly cleanup removes codes and tokens once they expire, grants none of whose codes or
tokens works any more, grants of some workspaces all of which were deleted, and clients
nobody connected.

## Settings

| Setting | Default | What it does |
|---|---|---|
| `oauth.registration` | `true` | Clients may register themselves. |
| `oauth.full_access` | `true` | The consent page offers full access. Off, it does not, and the grants with full access stop until it is back on. Changes from a browser session alone. |
| `oauth.access_token_ttl` | `1h` | How long an access token works, 5 minutes to a day. |
| `oauth.refresh_token_ttl` | `30d` | How long a refresh token works, an hour to 90 days, and longer than an access token. |
| `oauth.max_unused_clients` | `1000` | The most clients nobody connected at once. |
| `oauth.max_unused_clients_per_source` | `20` | The most of those from one IPv4 address or IPv6 /64. |
| `oauth.unused_client_ttl` | `1d` | How long such a client is kept after it registered or was last used. |

The [settings reference](/docs/reference/settings/) describes each.

## Observability

The OAuth use cases run in spans named `oauth <operation>`, such as `oauth token` or
`oauth approve`, and are measured as RED metrics of the subsystem `oauth`; a refusal, such as
a reused code, counts as `ok`. No code, token, verifier or secret reaches a log line, a span
or an error message. A grant revoked because a code or refresh token was used twice is
logged as a warning with the grant's id.
