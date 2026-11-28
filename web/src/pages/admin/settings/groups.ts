import type { Setting } from "@/api/admin";
import { strings } from "@/lib/strings";

const copy = strings.admin.settings;

/** A page of the settings: a group of them, at /admin/settings/{slug}. */
export type SettingsGroup = { slug: string; title: string; settings: Setting[] };

/** The address of the history page, which no group takes. */
export const HISTORY = "history";

type Layout = {
  slug: string;
  /** The parts of the keys before the first dot that it holds. */
  prefixes: readonly string[];
  /** Its settings in the order they read best; the rest follow in key order. */
  order?: readonly string[];
};

/** The groups in the menu's order. */
const LAYOUT: readonly Layout[] = [
  { slug: "instance", prefixes: ["instance"] },
  {
    slug: "accounts",
    prefixes: ["auth"],
    order: [
      "auth.registration",
      "auth.verify_email",
      "auth.requests",
      "auth.request_denied_mail",
      "auth.invite_ttl",
      "auth.invite_email",
      "auth.password_reset",
      "auth.min_password_length",
      "auth.session_idle_ttl",
      "auth.session_absolute_ttl",
    ],
  },
  {
    slug: "workspaces",
    prefixes: ["workspaces"],
    order: [
      "workspaces.creation",
      "workspaces.limits.members",
      "workspaces.limits.storage_bytes",
      "workspaces.limits.agents",
    ],
  },
  {
    slug: "mail",
    prefixes: ["mail"],
    order: [
      "mail.enabled",
      "mail.host",
      "mail.port",
      "mail.tls",
      "mail.username",
      "mail.password",
      "mail.from",
      "mail.from_name",
      "mail.notifications",
    ],
  },
  {
    slug: "notifications",
    prefixes: ["notifications"],
    order: ["notifications.mail", "notifications.mail_delay", "notifications.digest_interval"],
  },
  {
    slug: "pages",
    prefixes: ["pages", "history"],
    order: ["pages.trash_retention", "history.keep_all", "history.keep_daily"],
  },
  {
    slug: "attachments",
    prefixes: ["attachments"],
    order: [
      "attachments.storage",
      "attachments.max_file_bytes",
      "attachments.orphan_grace",
      "attachments.s3.endpoint",
      "attachments.s3.bucket",
      "attachments.s3.region",
      "attachments.s3.access_key_id",
      "attachments.s3.secret_access_key",
    ],
  },
  {
    slug: "mcp",
    prefixes: ["mcp"],
    order: [
      "mcp.identities",
      "mcp.max_sessions",
      "mcp.max_sessions_per_person",
      "mcp.max_sessions_per_identity",
    ],
  },
  {
    slug: "oauth",
    prefixes: ["oauth"],
    order: [
      "oauth.registration",
      "oauth.full_access",
      "oauth.access_token_ttl",
      "oauth.refresh_token_ttl",
    ],
  },
  { slug: "webhooks", prefixes: ["webhooks"] },
  {
    slug: "updates",
    prefixes: ["updates"],
    order: ["updates.check", "updates.prereleases", "updates.updater_url"],
  },
];

function prefixOf(key: string): string {
  return key.split(".")[0] ?? key;
}

/** Where a key falls in its group's order: listed ones first, in their place. */
function rank(layout: Layout | undefined, key: string): number {
  const at = layout?.order?.indexOf(key) ?? -1;
  return at === -1 ? Number.MAX_SAFE_INTEGER : at;
}

/**
 * The settings in their groups, in the menu's order. A setting under a prefix no group
 * holds, as from a newer server, gets a group of its own after the rest, titled by its
 * prefix, so nothing the server lists goes missing.
 */
export function groupSettings(settings: readonly Setting[]): SettingsGroup[] {
  const groups = new Map<string, { layout?: Layout; group: SettingsGroup }>();
  for (const layout of LAYOUT) {
    groups.set(layout.slug, {
      layout,
      group: { slug: layout.slug, title: copy.groups[layout.slug] ?? layout.slug, settings: [] },
    });
  }
  for (const setting of settings) {
    const prefix = prefixOf(setting.key);
    const layout = LAYOUT.find((candidate) => candidate.prefixes.includes(prefix));
    const slug = layout?.slug ?? (prefix === HISTORY ? `${prefix}-settings` : prefix);
    const entry = groups.get(slug) ?? {
      group: { slug, title: prefix.charAt(0).toUpperCase() + prefix.slice(1), settings: [] },
    };
    entry.group.settings.push(setting);
    groups.set(slug, entry);
  }
  const filled = [...groups.values()].filter(({ group }) => group.settings.length > 0);
  for (const { layout, group } of filled) {
    group.settings.sort(
      (a, b) => rank(layout, a.key) - rank(layout, b.key) || a.key.localeCompare(b.key),
    );
  }
  return filled.map(({ group }) => group);
}

/** A query's words, in lower case. */
function wordsOf(query: string): string[] {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter((word) => word !== "");
}

function hasEvery(text: string, words: readonly string[]): boolean {
  const lower = text.toLowerCase();
  return words.every((word) => lower.includes(word));
}

/**
 * How well a setting answers a query, 0 for not at all: every word of it in the label is
 * best, then in the key, then anywhere in the label, key, descriptions and group's title.
 */
export function relevance(setting: Setting, group: SettingsGroup, query: string): number {
  const words = wordsOf(query);
  if (words.length === 0) {
    return 0;
  }
  if (hasEvery(setting.label, words)) {
    return 3;
  }
  if (hasEvery(setting.key, words)) {
    return 2;
  }
  const text = [setting.label, setting.key, setting.summary, setting.description, group.title];
  return hasEvery(text.join(" "), words) ? 1 : 0;
}

/** What a search found: a group, and its settings that answer the query, best first. */
export type Found = { group: SettingsGroup; settings: { setting: Setting; relevance: number }[] };

/**
 * What a search finds: the groups with settings that answer it, that with the best answer
 * first, in the menu's order where alike, so the setting listed first answers it best.
 */
export function findSettings(groups: readonly SettingsGroup[], query: string): Found[] {
  const found: Found[] = [];
  for (const group of groups) {
    const settings = group.settings
      .map((setting) => ({ setting, relevance: relevance(setting, group, query) }))
      .filter((entry) => entry.relevance > 0)
      .toSorted((a, b) => b.relevance - a.relevance);
    if (settings.length > 0) {
      found.push({ group, settings });
    }
  }
  return found.toSorted(
    (a, b) => (b.settings[0]?.relevance ?? 0) - (a.settings[0]?.relevance ?? 0),
  );
}

/** The setting that answers a search best: the one it lists first. */
export function bestFound(
  found: readonly Found[],
): { group: SettingsGroup; setting: Setting } | undefined {
  const first = found[0];
  const top = first?.settings[0];
  return first === undefined || top === undefined
    ? undefined
    : { group: first.group, setting: top.setting };
}

/** The group a setting is in. */
export function groupOf(groups: readonly SettingsGroup[], key: string): SettingsGroup | undefined {
  return groups.find((group) => group.settings.some((setting) => setting.key === key));
}

/** The id of a setting's row, which a link to #{key} on its page brings into view. */
export function rowId(key: string): string {
  return `setting-${key}`;
}
