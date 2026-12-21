---
title: Attachments
description: Images, video, audio and other files in pages and as covers, what each block takes, the limits on uploads and storage, how files are served and kept safe, and when they are deleted.
---

A page holds files in its image, video, audio and file blocks, and may have an image of its own
as its cover. Each one is uploaded to the page, and the server keeps it in the
[store the instance uses](/docs/self-hosting/storage/), a directory on its disk or a bucket of
an S3-compatible store. A file belongs to the page it was uploaded to. Whoever sees the page
sees its files.

## In the editor

| How | What it does |
|---|---|
| Paste an image, such as a screenshot | Adds an image block where the cursor is, and uploads the image into it. |
| Drop files onto the page | Adds a block for each where it lands: an image, video or audio block for those, a file block for anything else. |
| **Upload** in an image, video, audio or file block's panel | Uploads the file you pick into that block. |
| **Embed** in the same panel | Puts a file's URL in the block, without uploading it. |

An embedded image, video or audio from another site does not show in the Docker image, whose
Content-Security-Policy lets the app load images and media only from its own origin, so that a
page cannot make its readers' browsers call other sites. A file block with an embedded URL
links to it all the same.

While a file uploads, its block says **Loading...** to the person uploading it. Others with the
page open see the block at once, empty, with its **Add image** or **Add file** button, and the
file in it when the upload ends. When the server refuses a file, its block stays empty and the
editor says why, naming the type, the size or the full workspace.

Images, video and audio show in their blocks and play in place. A file block shows the file's
name. Selecting a block opens its toolbar, whose download button, labelled **Download file**,
**Download image** and so on, downloads the file.

### Covers

**Add cover**, or **Change cover** on a page with one, offers the theme's presets and
**Upload an image**. The editor uploads the image to the page like any other file, and the page
shows it across its top in place of a preset. Picking a preset later replaces it, and
**Remove cover** takes either kind off. A cover image counts against the workspace's storage
like the page's other files.

## What each block takes

The server tells what a file is from its bytes alone, never from its name or the type the
browser says it is. Each kind of block takes the types it can show:

| Block | Types |
|---|---|
| Image, and covers | PNG, JPEG, GIF, WebP, AVIF, SVG |
| Video | MP4, WebM, Ogg, QuickTime |
| Audio | MP3, WAV, Ogg, FLAC, AAC, M4A, and WebM and MP4 recordings |
| File | Any file |

The server refuses a file of another type with `415 unsupported_type`, which names the type it
found. It reads an image's width and height from its header as it uploads.

## Limits

| Limit | Value | Set by |
|---|---|---|
| One file | 50 MiB | [`attachments.max_file_bytes`](/docs/reference/settings/), from 1 KiB to 5 GiB |
| A workspace's files together | No limit | [`workspaces.limits.storage_bytes`](/docs/reference/settings/), and an instance admin's limit for the workspace |
| Uploads by one person or agent | 60 at once, then one more a second | |
| Uploads running at once | 4 for one person, their agents' included, 32 on the server | |
| How long one upload may take | 15 minutes | |
| How long an upload may send nothing | 30 seconds | |

An upload streams to the store as it comes, so the server never holds a whole file in memory:
at most a part of it, 256 KiB on local disk and 5 MiB for an S3 store, and the parts on their
way. One that sends nothing for 30 seconds is given up on, with what it held, and one more
than may run at once is refused with `503 busy` until one ends.
It stops as soon as the bytes pass the largest file, whether or not the client declared their
size. A client that declares its upload's size, as browsers do, gets the refusal of one too
large before the server reads any of it. The form's file must start within its first 64 KiB,
after its boundary and part headers, so a form that never gets to its file stops there.

A workspace at its storage limit refuses uploads, and imports that bring files. Nothing in it
is removed, and its pages stay editable. An upload that would take the workspace past its
limit fails once its size is known, and the server keeps nothing of it. The workspace's
settings show the storage it uses against its limit, and the instance admins' page shows it
beside the other limits.

## How files are served

Each file is read at `/api/v1/files/{id}`, the path its block keeps. The server checks every
request against the file's page, as it would a read of the page. Members of its teamspace,
people and guests it is shared with, and agents whose owners may see it too, read the file.
Anyone else gets `404 not_found`, the same answer as for a file that does not exist. A file of
a page in the trash shows to those who could edit the page, as the page does.

The answer keeps the file in a sandbox of its own:

- `Content-Type` is the type its bytes said, and `X-Content-Type-Options: nosniff` keeps
  browsers to it.
- `Content-Disposition: inline` for images, video and audio that run nothing; `attachment`,
  a download, for everything else, PDFs, HTML and SVG among them.
- `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; sandbox`. A file a
  browser opens as a page anyway runs no script, and it is no page of the app's origin.
- `Cross-Origin-Resource-Policy: same-origin`, so other sites cannot embed it.
- `Cache-Control: private, no-cache` with an `ETag`, the file's SHA-256. Only the browser that
  read the file may keep it, and it asks again each time, so the rules answer every read. The
  answer is `304`, without the bytes, while the file is the one the browser kept.
- `Accept-Ranges: bytes`. Video and audio players ask for a part at a time as they seek, and
  get `206` with that part.

SVG counts as an image. Its block shows it with `<img>`, where browsers run none of its script.
Opened at its own URL, it downloads.

## In markdown and over MCP

Markdown writes an image block as `![name](url)` and the others as links in the
[extension's](/docs/architecture/documents/#the-extension) `:::file`, `:::video` and
`:::audio`. A file kept on the server is linked by its path, `/api/v1/files/{id}`:

```markdown
![Team photo](/api/v1/files/0193a5b2-0000-7000-8000-0000000000f1)

:::file [Quarterly report.pdf](/api/v1/files/0193a5b2-0000-7000-8000-0000000000f3)
```

A link in the text to a file's path, `[the report](/api/v1/files/{id})`, shows the file too:
it keeps the file from the cleanup, and an export takes the file along, as a block would.

An agent's [`read_page`](/docs/guides/agents-over-mcp/#pages) shows files the same way, and
the agent reads one with `GET` on the server it connected to, with the same token. MCP could
carry a file's bytes only as text inside a tool's arguments, held whole in memory, so there
is no tool to upload one. Agents upload through the API instead, with the same token, and put
the answer's `url` in the markdown they write.

## The API

`POST /api/v1/pages/{id}/files?kind=image|video|audio|file` takes a `multipart/form-data` form
with one part, `file`, whose name the file keeps. It needs edit access to the page, and the page
out of the trash. It answers `201` with the file:

```sh
curl -X POST \
  -H "Authorization: Bearer $NEON_TOKEN" \
  -F "file=@diagram.png" \
  "https://neon.example.com/api/v1/pages/$PAGE/files?kind=image"
```

```json
{
  "id": "0193a5b2-0000-7000-8000-0000000000f1",
  "page_id": "0193a5b2-0000-7000-8000-0000000000a3",
  "url": "/api/v1/files/0193a5b2-0000-7000-8000-0000000000f1",
  "kind": "image",
  "name": "diagram.png",
  "content_type": "image/png",
  "size": 48213,
  "sha256": "…",
  "width": 1280,
  "height": 720,
  "created_at": "2026-11-26T12:00:00Z"
}
```

With `&client_ref=` and a key of the client's own, an upload is safe to send again: the same
file, with the same name, sent again within a day is read and compared, kept nowhere, and
answered as the first upload was, with `Idempotent-Replayed: true`, as
[Sending a request again](/docs/guides/pages/#sending-a-request-again) describes. Sent again,
it is let in and read as an upload is: it counts against the caller's rate and the uploads
they run at once, a declared size past the largest file is refused before it is read, and
one that sends nothing for 30 seconds is given up on.

`PATCH /api/v1/pages/{id}` with `{"cover_image": "<file id>"}` makes an image of the page its
cover, and `null` takes it off. `GET /api/v1/files/{id}` reads a file, with `Range`,
`If-None-Match` and `If-Range` as above.

| Status | Code | When |
|---|---|---|
| `400` | `invalid_input` | The form's first part is not `file`, a cover image that is not an image of the page, or a `client_ref` that is not 1 to 64 printable ASCII characters. |
| `400` | `invalid_body` | A form that cannot be read, or stopped short. |
| `403` | `forbidden` | The caller views the page and does not edit it, or it is in the trash. |
| `404` | `not_found` | No such page or file, or none the caller sees. |
| `409` | `storage_limit` | The workspace has no room for the file. |
| `409` | `client_ref_reused` | The `client_ref` was sent with another file, name, page or kind. |
| `409` | `client_ref_in_progress` | The upload first sent with the `client_ref` still runs; wait for `Retry-After`. |
| `413` | `file_too_large` | Past `attachments.max_file_bytes`. |
| `413` | `payload_too_large` | A form whose file does not start within its first 64 KiB. |
| `415` | `unsupported_type` | A type the kind does not take. |
| `416` | `range_not_satisfiable` | A `Range` that starts past the file's end. |
| `429` | `rate_limited` | Too many uploads; wait for `Retry-After`. |
| `503` | `storage_unavailable` | The file store did not answer. |
| `503` | `busy` | The caller's person runs 4 uploads already, their agents' included, or the server 32; wait for `Retry-After`. |

## When files are deleted

- **With their page.** A page's files go to the trash with it, readable by those who could
  edit it, and come back when it is restored. When the page leaves the trash for good, by hand
  or once [`pages.trash_retention`](/docs/reference/settings/) is over, its files go with it.
- **With their workspace.** Deleting a workspace deletes all its files.
- **Once nothing shows them.** The hourly cleanup keeps every file that any page's document or
  cover shows, in a block or as a link of its text, and every file that a version the
  [page history](/docs/guides/history/) keeps shows, so restoring a version brings back its
  files with its blocks. It marks a file nothing shows, and deletes it once it has stayed that
  way for [`attachments.orphan_grace`](/docs/reference/settings/), 30 days unless set. A file
  shown again within that time, after an undo or a paste of its block, stays and starts over.
  A file taken out of a page goes only once the history has thinned out every version that
  shows it, as the [`history.*` settings](/docs/guides/history/#how-long-versions-are-kept)
  say, and its grace has passed since; until then it counts against the workspace's storage.

A file belongs to the page it was uploaded to. A block copied into another page shows the file
to those who may see the page it came from, and the cleanup keeps the file while the copy shows
it. The file still goes when its own page goes.

The cleanup deletes a file's bytes from the store after its row, however the row went. An
upload cut off while the server runs, by its client, its time limit or a refusal, leaves
nothing behind: the server deletes what it wrote at once. One cut short by a server that
stopped mid-way leaves bytes behind, which the cleanup deletes half an hour after the upload
began, except the parts of a large file's upload to an S3 store, which
[File storage](/docs/self-hosting/storage/#what-the-server-deletes) covers.

## Search and comments

[Search](/docs/guides/search/) finds a page by the names and captions of its image, video,
audio and file blocks, and by the text of its links, as they are written in the page: not by
what is inside a file, nor by its path.

Comments take no files. A comment is inline markdown, so it may link to a page's file, but
that link does not keep the file: only the page's blocks, its cover and its kept versions do.

## Import and export

An exported zip holds the files its pages show, those the exporter may read, in each page's
folder, and the pages link to them by relative paths. Importing the zip brings them back as
files of the new pages. [Import and export](/docs/guides/import-export/#files) has the details.
