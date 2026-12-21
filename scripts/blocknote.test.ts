import { describe, expect, it } from "bun:test";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dir, "..");

/** The dependencies a project's package.json names, with the versions it asks for. */
function dependencies(project: string): Record<string, string> {
  const manifest = JSON.parse(readFileSync(join(repoRoot, project, "package.json"), "utf8")) as {
    dependencies?: Record<string, string>;
  };
  return manifest.dependencies ?? {};
}

// tools/blocknote-fixtures tests neon-blocks against BlockNote, and the server reads what the
// web app's editor writes only as far as those tests go. So the editor runs the BlockNote the
// fixtures were written with: a pull request that moves either alone, as one bumping the web
// app's packages and not the tool's, fails here, until the fixtures are written again with
// the new version and EDITOR_SCHEMA is looked at again.
describe("the web app's editor", () => {
  const web = dependencies("web");
  const tool = dependencies("tools/blocknote-fixtures");

  for (const [name, pinned] of [
    ["@blocknote/core", "@blocknote/core"],
    ["@blocknote/react", "@blocknote/react"],
    // The editor's shadcn variant, which the tool needs none of, is released with the core.
    ["@blocknote/shadcn", "@blocknote/core"],
    ["yjs", "yjs"],
    ["y-prosemirror", "y-prosemirror"],
  ] as const) {
    it(`takes the ${name} the block fixtures were written with`, () => {
      const version = tool[pinned];
      expect(version, `tools/blocknote-fixtures pins ${pinned} to one version`).toMatch(
        /^\d+\.\d+\.\d+$/,
      );
      expect(
        web[name],
        `web/package.json's ${name}, against tools/blocknote-fixtures' ${pinned}: bump both, then make blocks-fixtures`,
      ).toBe(version);
    });
  }
});
