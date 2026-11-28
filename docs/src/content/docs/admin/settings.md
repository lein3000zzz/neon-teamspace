---
title: Settings
description: The runtime settings on the admin page, their groups and search, the overview with the server's version and updates, where each value comes from, pinned settings, secrets, saving changes and the problems the server names, and the history of changes.
---

**Settings** is a page of its own beside the other admin tabs. A menu on the left lists the
[overview](#overview), a page for each group of settings, such as **Accounts**, **Mail** and
**Updates**, and, after them, the [history](#history). Each page has its own address, such as
`/admin/settings/mail`, so a link opens it and a reload keeps it. On a phone, the menu is a
list to pick the page from, above it.

Each setting reads by its name, such as **Mail server**, with its key, `mail.host`, beside it:
the key is what the [settings reference](/docs/reference/settings/), the environment variables
and the config file use. Under its control, a line or two says what it does; the reference
describes each setting in full. A saved change applies without a restart.

## Search

**Search settings**, at the top of the menu, finds settings in every group by their name, key
and description, and lists each under its group, those whose name the search matches first,
then those whose key it matches, and the group with the best match before the rest. **/**
reaches it from anywhere on the page but a field. Each match links to the setting on its page,
and **Enter** opens the first one listed with its control focused. **Escape** clears the
search, which brings the menu back.

## Overview

The overview opens with the server's [version and updates](#version-and-updates). Below them,
**At a glance** says whether mail can go, and if not what is missing; whether a
[secret key](/docs/self-hosting/configuration/#secret-keys) is set, without which secret
settings cannot be saved and mail cannot go; who may sign up; where uploaded files are kept;
and how many settings are saved here or pinned. Then a card for each group says how many
settings it holds, how many of them are saved and pinned, and how many changes on it are not
saved yet.

## Version and updates

The panel shows the release the server runs and the newest release on GitHub, linked to its
notes, with when the server last checked and why a check failed. **Check now** asks GitHub
again. While a newer release is out, it offers **Update to** that release where an updater is
set up, and otherwise the commands that update by hand; the **Admin** entry of the sidebar is
marked meanwhile. Where an updater is set up, an **Updater** row says whether it is ready,
with its version, how its latest update went, or why the server cannot reach it. The
**Updates** group holds its settings: whether the server checks, whether pre-releases count,
and where the updater is.
[Updating from the admin settings](/docs/self-hosting/upgrading/#updating-from-the-admin-settings)
covers an update from start to end, and [Release checks](/docs/self-hosting/upgrading/#release-checks)
what a check sends GitHub and how to turn it off.

## Where a value comes from

Each setting says where its value comes from:

| Status | The value |
|---|---|
| **Set in the environment** | Its `NEON_SETTINGS__` variable. |
| **Set in the config file** | Its key under `settings:` in `neon.yaml`. |
| **Saved** | Saved from this page. |
| **Default** | Nothing sets it. A secret that nothing sets says **Not set**. |

A setting from the environment or the config file is pinned: the page shows its value but
cannot change it, and says where to change it instead, naming the variable. [Pinned
settings](/docs/self-hosting/configuration/#pinned-settings) explains why.

## Changing settings

Each kind of setting has its control: **On** and **Off** for a switch, a list for one of
several options, a button for each option of a set, such as `mcp.identities`, pressed for
those it holds, a number, a duration such as `30m`, `12h` or `7d`, or text. A number, a
duration or text at its default leaves its field empty and shows the default in it, such as
**Default: 587**; emptying the field takes the setting back to its default. A setting that is
not at its default says its default beside it, and one saved here has **Reset to default**,
which goes back to it.

Changes collect across the pages, each marked **Unsaved** and counted in the menu beside its
group, until **Save changes**, at the foot of the page, sends them together, or **Discard**
drops them. Leaving the settings, or reloading the page, while changes are not saved asks
first. The server saves all of them or none. When it refuses any, the page says nothing
was saved and shows each refusal beside its setting, such as a number out of its bounds, or
verifying addresses turned on while mail is not set up; a refusal on another page is listed at
the foot, linked to its setting, and its group is marked in the menu. The changes stay, to fix
and save again, and each refusal shows until its setting changes.

## Secrets

A secret setting never shows its value: its field stays empty, and says whether one is saved.
Typing in it replaces the value when saved, and **Clear** empties it. The server keeps secrets
sealed with the [secret keys](/docs/self-hosting/configuration/#secret-keys), and refuses to
save one while none is set. A secret pinned by the environment or the config file says only
that it is set: the server reads it from there and keeps no copy.

## Mail

The **Mail** group starts with the mail status: whether mail can go, and if not, what is
missing, such as `mail.host is not set`. Under it, as the server has seen since it started,
when the mail server last took a mail, and the last delivery that failed: which mail, when,
what the mail server answered, and whether it is tried again. [Mail](/docs/self-hosting/mail/)
explains the settings and what each failure means.

**Send a test mail** queues a test mail with the saved settings, once mail can go. It goes to
the address in **Send a test mail to**, which starts as the signed-in admin's own. Type another
address to test delivery to a mailbox you read, such as one at a large mail provider. The mail
says it is a test from this instance, gives the instance's address, and names the admin who
sent it, so someone who never asked for it knows where it came from. The status then follows
how it goes for a minute, without reloading the page.

The server takes a bare address, such as `name@example.com`, as it does for an invite. Under
the field, the page says why a test did not go: the address is not one, mail is not set up, or
the admin sent too many. Each admin gets 3 tests at once, then one more every 20 seconds. The
server's log line for a test names the admin and says whether the mail went to their own
address. It never holds the address.

## History

**History** lists every change saved to the settings, newest first: the setting, linked to it,
when, its value before and after, and who saved it, or that their account is deleted since. A
secret's change says only that it changed. `GET /api/v1/admin/settings/history` lists the
same, for instance admins.
