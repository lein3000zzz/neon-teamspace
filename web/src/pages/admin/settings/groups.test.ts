import { describe, expect, it } from "vitest";
import type { Setting } from "@/api/admin";
import { bestFound, findSettings, groupSettings } from "./groups";

function setting(key: string, label = key, description = `What ${label} does.`): Setting {
  return {
    key,
    label,
    kind: "string",
    description,
    summary: description,
    value: "",
    default: "",
    source: "default",
    pinned: false,
    browser_only: false,
    env_var: "",
  };
}

describe("groupSettings", () => {
  it("puts each group in the menu's order, its settings in the order they read best", () => {
    const groups = groupSettings(
      [
        "mail.username",
        "history.keep_all",
        "mail.host",
        "pages.trash_retention",
        "mail.enabled",
      ].map((key) => setting(key)),
    );

    expect(groups.map((group) => [group.slug, group.title])).toEqual([
      ["mail", "Mail"],
      ["pages", "Pages and history"],
    ]);
    expect(groups[0]?.settings.map((entry) => entry.key)).toEqual([
      "mail.enabled",
      "mail.host",
      "mail.username",
    ]);
    expect(groups[1]?.settings.map((entry) => entry.key)).toEqual([
      "pages.trash_retention",
      "history.keep_all",
    ]);
  });

  it("starts the OAuth page with who may connect and how far, then the lifetimes", () => {
    const groups = groupSettings(
      [
        "oauth.max_unused_clients",
        "oauth.access_token_ttl",
        "oauth.full_access",
        "oauth.registration",
      ].map((key) => setting(key)),
    );

    expect(groups.map((group) => [group.slug, group.title])).toEqual([["oauth", "OAuth"]]);
    expect(groups[0]?.settings.map((entry) => entry.key)).toEqual([
      "oauth.registration",
      "oauth.full_access",
      "oauth.access_token_ttl",
      "oauth.max_unused_clients",
    ]);
  });

  it("gives a setting under a prefix no group holds a group of its own, last", () => {
    const groups = groupSettings([setting("zebra.stripes"), setting("instance.name")]);

    expect(groups.map((group) => [group.slug, group.title])).toEqual([
      ["instance", "Instance"],
      ["zebra", "Zebra"],
    ]);
  });
});

describe("findSettings", () => {
  const groups = groupSettings([
    setting("mail.enabled", "Send mail", "Sends mail through the mail server."),
    setting("mail.host", "Mail server"),
    setting("mail.port", "Port"),
    setting("auth.registration", "Registration"),
  ]);
  const found = (query: string) =>
    findSettings(groups, query).map(({ group, settings }) => [
      group.title,
      settings.map(({ setting: entry }) => entry.label),
    ]);

  it("wants every word somewhere in the label, key, descriptions or group", () => {
    expect(found("mail port")).toEqual([["Mail", ["Port"]]]);
    expect(found("accounts")).toEqual([["Accounts", ["Registration"]]]);
    expect(found("auth.reg")).toEqual([["Accounts", ["Registration"]]]);
    expect(found("nowhere")).toEqual([]);
  });

  it("lists the settings it names first, and opens the best of them", () => {
    // Send mail comes first on its page, but only its description says "mail server".
    expect(found("mail server")).toEqual([["Mail", ["Mail server", "Send mail"]]]);
    expect(bestFound(findSettings(groups, "mail server"))?.setting.key).toBe("mail.host");
    expect(found("mail")).toEqual([["Mail", ["Send mail", "Mail server", "Port"]]]);
    expect(found("does")).toEqual([
      ["Accounts", ["Registration"]],
      ["Mail", ["Mail server", "Port"]],
    ]);
    expect(bestFound(findSettings(groups, "port mail"))?.setting.key).toBe("mail.port");
    expect(bestFound(findSettings(groups, "mail.host"))?.setting.key).toBe("mail.host");
    expect(bestFound(findSettings(groups, "nowhere"))).toBeUndefined();
  });

  it("lists the group with the best answer first, which Enter opens", () => {
    // Workspaces comes before Mail in the menu, but only its description says "port".
    const withStorage = groupSettings([
      setting("mail.port", "Port"),
      setting(
        "workspaces.limits.storage_bytes",
        "Storage per workspace (bytes)",
        "Counts what uploads and imports take.",
      ),
    ]);

    expect(
      findSettings(withStorage, "port").map(({ group, settings }) => [
        group.title,
        settings.map(({ setting: entry }) => entry.label),
      ]),
    ).toEqual([
      ["Mail", ["Port"]],
      ["Workspaces", ["Storage per workspace (bytes)"]],
    ]);
    expect(bestFound(findSettings(withStorage, "port"))?.setting.key).toBe("mail.port");
  });
});
