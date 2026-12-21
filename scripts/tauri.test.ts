import { describe, expect, it } from "bun:test";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dir, "..");

/**
 * The version of each package of the apps' bun.lock, by its name. Tauri's packages are
 * nobody's dependency but the project's, so each has one.
 */
function packages(): Map<string, string> {
  const lock = Bun.JSONC.parse(readFileSync(join(repoRoot, "apps/shell/bun.lock"), "utf8")) as {
    packages: Record<string, [string, ...unknown[]]>;
  };
  return new Map(
    Object.entries(lock.packages).map(([name, [spec]]) => [name, spec.slice(name.length + 1)]),
  );
}

/** The version of each crate the apps' Cargo.lock takes from a registry, by its name. */
function crates(): Map<string, string> {
  const lock = Bun.TOML.parse(
    readFileSync(join(repoRoot, "apps/shell/src-tauri/Cargo.lock"), "utf8"),
  ) as { package: { name: string; version: string; source?: string }[] };
  return new Map(
    lock.package.filter((crate) => crate.source !== undefined).map((c) => [c.name, c.version]),
  );
}

const minor = (version: string) => version.split(".").slice(0, 2).join(".");

// Tauri's CLI refuses to build, `tauri build` and `tauri android build` alike, when the
// tauri crate and @tauri-apps/api, or a plugin's crate and its package, are on different
// minor releases. The CLI is held to the crate's minor release too, as it was released
// beside it. Dependabot bumps the packages and the crates in pull requests of their own, so
// the two move together by hand, and this test fails on the one that moves only one of them.
describe("the apps' Tauri packages", () => {
  const installed = packages();
  const locked = crates();
  const tauri = locked.get("tauri");

  it("are on the tauri crate's minor release", () => {
    expect(tauri).toBeDefined();
    for (const name of ["@tauri-apps/api", "@tauri-apps/cli"]) {
      const version = installed.get(name);
      expect(version, `${name} in apps/shell/bun.lock`).toBeDefined();
      expect(
        minor(version ?? ""),
        `${name} is ${version} and the tauri crate ${tauri}: move them together`,
      ).toBe(minor(tauri ?? ""));
    }
  });

  it("have each plugin's package on its crate's minor release", () => {
    for (const [name, version] of installed) {
      const plugin = /^@tauri-apps\/plugin-(.+)$/.exec(name)?.[1];
      if (plugin === undefined) {
        continue;
      }
      const crate = locked.get(`tauri-plugin-${plugin}`);
      if (crate === undefined) {
        continue;
      }
      expect(
        minor(version),
        `${name} is ${version} and tauri-plugin-${plugin} ${crate}: move them together`,
      ).toBe(minor(crate));
    }
  });
});
