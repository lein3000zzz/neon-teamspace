/**
 * The page editor's own blocks, beside BlockNote's defaults, as BlockNote block
 * configs: each type's name, its props with their defaults, and its content.
 * The config decides how a block is kept in the page's Yjs document, which
 * neon-blocks reads and writes on the server, so it is defined here once.
 *
 * The module imports nothing, so tools/blocknote-fixtures imports it too, by
 * its path, without this app's packages: it writes and checks the fixtures
 * that test neon-blocks with the same configs the editor has. Each project
 * makes its block specs from them with its own BlockNote: the editor draws the
 * blocks (database-block.tsx, callout-block.tsx, embed-block.tsx), and the
 * fixtures tool only converts them.
 */

/**
 * The version of the blocks this editor knows, their types and their props:
 * neon-blocks' `EDITOR_SCHEMA`, which is the same. It goes up whenever a block
 * type or a prop is added, or the editor comes to write a structure an older
 * one's schema does not allow. An editor that lacks a type deletes such blocks
 * from the shared document as it loads it, and one that does not allow a
 * structure rewrites it, as BlockNote before 0.58 rewrites a table with a row
 * without cells, which 0.58 leaves where merged cells cover a whole row, adding
 * cells that make it wider. So the server closes a connection that names an
 * older version with 4426, and the editor loads the page again. 2 since
 * BlockNote 0.58.
 */
export const EDITOR_SCHEMA = 2;

/**
 * A database shown in the page: the database's id, empty for a block not given
 * one yet, and the id of the view it is shown in, when the block names one.
 * It has no content of its own.
 */
export const databaseBlockConfig = {
  type: "database",
  propSchema: {
    databaseId: { default: "" },
    viewId: { default: undefined, type: "string" },
  },
  content: "none",
} as const;

/** Obsidian's callout kinds, in its order; neon-blocks has the same. */
export const calloutKinds = [
  "note",
  "abstract",
  "info",
  "todo",
  "tip",
  "success",
  "question",
  "warning",
  "failure",
  "danger",
  "bug",
  "example",
  "quote",
] as const;

export type CalloutKind = (typeof calloutKinds)[number];

/**
 * Whether a callout folds: not at all, or open or closed to start with, as
 * Obsidian's `+` and `-` have it.
 */
export const calloutFolds = ["none", "open", "closed"] as const;

export type CalloutFold = (typeof calloutFolds)[number];

/** Obsidian's other names for callout kinds, each with the kind it names; neon-blocks has the same. */
const calloutAliases = new Map<string, CalloutKind>([
  ["summary", "abstract"],
  ["tldr", "abstract"],
  ["hint", "tip"],
  ["important", "tip"],
  ["check", "success"],
  ["done", "success"],
  ["help", "question"],
  ["faq", "question"],
  ["caution", "warning"],
  ["attention", "warning"],
  ["fail", "failure"],
  ["missing", "failure"],
  ["error", "danger"],
  ["cite", "quote"],
]);

/**
 * The kind a callout shows as, whatever its `kind` holds: BlockNote does not
 * check a prop's value against its `values` when it reads pasted HTML or
 * another client's change, so the editor and neon-blocks both read another
 * of Obsidian's names for a kind, in any case, as that kind, and anything
 * else as a note.
 */
export function calloutKindOf(value: unknown): CalloutKind {
  const name = typeof value === "string" ? value.toLowerCase() : "";
  const known = calloutKinds.find((kind) => kind === name);
  return known ?? calloutAliases.get(name) ?? "note";
}

/** How a callout folds, whatever its `fold` holds: as one that does not, unless it is one of the three. */
export function calloutFoldOf(value: unknown): CalloutFold {
  return calloutFolds.find((fold) => fold === value) ?? "none";
}

/**
 * A callout: a box of one of Obsidian's kinds, with an optional title, which
 * may fold. Its content is its text, and its children are inside it.
 */
export const calloutBlockConfig = {
  type: "callout",
  propSchema: {
    kind: { default: "note", values: calloutKinds },
    title: { default: "" },
    fold: { default: "none", values: calloutFolds },
  },
  content: "inline",
} as const;

/**
 * Another page shown in this one, as a card: the page's id, empty for a block
 * not given one yet, and its title when it was embedded, which markdown shows.
 * It has no content of its own.
 */
export const embedBlockConfig = {
  type: "embed",
  propSchema: {
    pageId: { default: "" },
    title: { default: "" },
  },
  content: "none",
} as const;

/**
 * A mention, the editor's own inline content: of a person, an agent or an
 * integration (`user`), or of a page (`page`), by its id, with the name or
 * title it had when it was written, which shows wherever the live one cannot
 * be read. It has no content of its own, and takes no styles.
 */
export const mentionInlineConfig = {
  type: "mention",
  propSchema: {
    kind: { default: "user", values: ["user", "page"] },
    target: { default: "" },
    label: { default: "" },
  },
  content: "none",
} as const;
