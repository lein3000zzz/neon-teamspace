import { screen, waitFor, within } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it, vi } from "vitest";
import type { MailStatus, Setting, SettingChange, SettingList } from "@/api/admin";
import type { Updates } from "@/api/updates";
import { formatDateTime } from "@/lib/format";
import { apiError, grace, signedInAs } from "@/test/fixtures";
import { renderApp } from "@/test/render-app";
import { server, testUpdates } from "@/test/server";

/** A setting as the server lists it: at its default, from no layer, unless said otherwise. */
function setting(
  fields: Pick<Setting, "key" | "label" | "kind" | "value" | "default"> & Partial<Setting>,
): Setting {
  const env = `NEON_SETTINGS__${fields.key.toUpperCase().replaceAll(".", "__")}`;
  return {
    description: `${fields.label}, in full.`,
    summary: `${fields.label}, in short.`,
    source: "default",
    pinned: false,
    browser_only: false,
    env_var: env,
    ...fields,
  };
}

const registration = setting({
  key: "auth.registration",
  label: "Registration",
  kind: "enum",
  options: ["open", "invite", "closed"],
  value: "invite",
  default: "invite",
});

const requestsSetting = setting({
  key: "auth.requests",
  label: "Requests to join",
  kind: "bool",
  value: false,
  default: false,
});

const minLength = setting({
  key: "auth.min_password_length",
  label: "Shortest password",
  kind: "integer",
  value: 14,
  default: 12,
  source: "database",
});

const idle = setting({
  key: "auth.session_idle_ttl",
  label: "Idle sign-out",
  kind: "duration",
  summary: "A browser session unused this long signs out.",
  value: "7d",
  default: "7d",
});

const name = setting({
  key: "instance.name",
  label: "Instance name",
  kind: "string",
  value: "Neon E2E",
  default: "Neon Teamspace",
  source: "env",
  pinned: true,
});

const mailHost = setting({
  key: "mail.host",
  label: "Mail server",
  kind: "string",
  summary: "The SMTP server mail goes through.",
  description: "The SMTP server mail goes through, such as smtp.example.com.",
  value: "",
  default: "",
  browser_only: true,
});

const fromName = setting({
  key: "mail.from_name",
  label: "From name",
  kind: "string",
  value: "Acme",
  default: "",
  source: "yaml",
  pinned: true,
});

const smtpPassword = setting({
  key: "mail.password",
  label: "Password",
  kind: "secret",
  value: "[redacted]",
  default: "",
  source: "database",
  browser_only: true,
});

const identities = setting({
  key: "mcp.identities",
  label: "MCP clients act as",
  kind: "set",
  options: ["user", "agent"],
  value: ["user", "agent"],
  default: ["user", "agent"],
});

const updaterToken = setting({
  key: "updates.updater_token",
  label: "Updater token",
  kind: "secret",
  value: "",
  default: "",
  browser_only: true,
});

const ALL = [
  minLength,
  registration,
  requestsSetting,
  idle,
  name,
  fromName,
  mailHost,
  smtpPassword,
  identities,
  updaterToken,
];

/** Mail as the server starts without it. */
const NO_MAIL: MailStatus = { configured: false, problem: "mail.enabled is off" };

function list(entries: Setting[], mail: MailStatus): SettingList {
  return { settings: entries, mail, secret_key_configured: true };
}

/** The server's settings, answering each save as it would, and the changes saved. */
function settings(all: Setting[] = ALL, mail: MailStatus = NO_MAIL) {
  const patches: Record<string, unknown>[] = [];
  server.use(
    signedInAs(grace),
    http.get("/api/v1/admin/settings", () => HttpResponse.json(list(all, mail))),
    http.patch("/api/v1/admin/settings", async ({ request }) => {
      const { changes } = (await request.json()) as { changes: Record<string, unknown> };
      patches.push(changes);
      return HttpResponse.json(
        list(
          all.map((entry) =>
            entry.key in changes
              ? {
                  ...entry,
                  value: changes[entry.key] ?? entry.default,
                  source: changes[entry.key] === null ? "default" : "database",
                }
              : entry,
          ),
          mail,
        ),
      );
    }),
  );
  return patches;
}

/** Opens a page of the settings, once its panel shows. */
async function renderSettings(path = "/admin/settings/accounts", region = "Accounts") {
  const app = renderApp(path);
  await screen.findByRole("region", { name: region });
  return app;
}

const menu = () => within(screen.getByRole("navigation", { name: "Settings pages" }));

describe("the settings' navigation", () => {
  it("opens on the overview, with each group's page and the history after them", async () => {
    settings();
    await renderSettings("/admin/settings", "At a glance");

    const links = menu()
      .getAllByRole("link")
      .map((link) => link.textContent);
    expect(links).toEqual([
      "Overview",
      "Instance",
      "Accounts",
      "Mail",
      "MCP",
      "Updates",
      "History",
    ]);
    expect(menu().getByRole("link", { name: "Overview" })).toHaveAttribute("aria-current", "page");
    expect(
      within(screen.getByRole("navigation", { name: "Admin" })).getByRole("link", {
        name: "Settings",
      }),
    ).toHaveAttribute("aria-current", "page");
  });

  it("puts the group in the address, so a link opens it and a reload keeps it", async () => {
    settings();
    const { user, router } = await renderSettings("/admin/settings/mail", "Mail");

    expect(menu().getByRole("link", { name: "Mail" })).toHaveAttribute("aria-current", "page");
    expect(
      within(screen.getByRole("navigation", { name: "Admin" })).getByRole("link", {
        name: "Settings",
      }),
    ).toHaveAttribute("aria-current", "page");

    await user.click(menu().getByRole("link", { name: "Accounts" }));
    expect(await screen.findByRole("region", { name: "Accounts" })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/admin/settings/accounts");
    expect(screen.queryByRole("region", { name: "Mail" })).toBeNull();
  });

  it("offers the pages as a select, for a phone", async () => {
    settings();
    const { user, router } = await renderSettings();

    const select = screen.getByRole("combobox", { name: "Settings page" });
    expect(select).toHaveValue("accounts");
    await user.selectOptions(select, "History");

    expect(await screen.findByRole("region", { name: "History" })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/admin/settings/history");
  });

  it("leads an address no group has back to the overview", async () => {
    settings();
    const { router } = renderApp("/admin/settings/no-such-group");

    expect(await screen.findByRole("region", { name: "At a glance" })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/admin/settings");
  });
});

describe("the settings' search", () => {
  it("is reached with /, and finds settings by label, key and description in every group", async () => {
    settings();
    const { user } = await renderSettings("/admin/settings", "At a glance");

    await user.keyboard("/");
    const search = screen.getByRole("searchbox", { name: "Search settings" });
    expect(search).toHaveFocus();

    await user.type(search, "password");
    const found = within(screen.getByRole("navigation", { name: "Matching settings" }));
    expect(found.getAllByRole("link").map((link) => link.textContent)).toEqual([
      "Shortest password",
      "Password",
    ]);
    expect(found.getByText("Accounts")).toBeInTheDocument();
    expect(found.getByText("Mail")).toBeInTheDocument();
    expect(screen.getByText("2 settings match.")).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "session_idle");
    expect(
      within(screen.getByRole("navigation", { name: "Matching settings" }))
        .getAllByRole("link")
        .map((link) => link.textContent),
    ).toEqual(["Idle sign-out"]);

    await user.clear(search);
    await user.type(search, "smtp example");
    expect(
      within(screen.getByRole("navigation", { name: "Matching settings" }))
        .getAllByRole("link")
        .map((link) => link.textContent),
    ).toEqual(["Mail server"]);
  });

  it("tells screen readers how many match, in a live region there before the first query", async () => {
    settings();
    const { user } = await renderSettings();

    const search = screen.getByRole("searchbox", { name: "Search settings" });
    const live = screen.getAllByRole("status");
    await user.type(search, "password");

    const count = screen.getByText("2 settings match.");
    expect(live).toContain(count);
    expect(search).toHaveAccessibleDescription("2 settings match.");
  });

  it("opens the setting that answers best on Enter, with its field focused", async () => {
    settings();
    const { user, router } = await renderSettings();

    await user.type(
      screen.getByRole("searchbox", { name: "Search settings" }),
      "mail server{Enter}",
    );

    await waitFor(() => expect(screen.getByLabelText("Mail server")).toHaveFocus());
    expect(router.state.location.pathname).toBe("/admin/settings/mail");
    expect(router.state.location.hash).toBe("mail.host");
  });

  it("says when nothing matches, and Escape clears it", async () => {
    settings();
    const { user } = await renderSettings();

    const search = screen.getByRole("searchbox", { name: "Search settings" });
    await user.type(search, "nothing like it");
    expect(screen.getByText("No settings match “nothing like it”.")).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();

    await user.keyboard("{Escape}");
    expect(search).toHaveValue("");
    expect(menu().getByRole("link", { name: "Accounts" })).toBeInTheDocument();
  });

  it("leaves / typed into a field there", async () => {
    settings();
    const { user } = await renderSettings();

    const field = screen.getByLabelText("Idle sign-out");
    await user.type(field, "1/2");

    expect(field).toHaveValue("1/2");
    expect(screen.getByRole("searchbox", { name: "Search settings" })).not.toHaveFocus();
  });
});

describe("a setting", () => {
  it("reads by its label, with its key beside it, a short description and where its value comes from", async () => {
    settings();
    await renderSettings();

    const accounts = within(screen.getByRole("region", { name: "Accounts" }));
    expect(accounts.getByLabelText("Registration")).toHaveValue("invite");
    expect(accounts.getByText("auth.registration")).toBeInTheDocument();
    expect(accounts.getByText("Registration, in short.")).toBeInTheDocument();
    expect(accounts.queryByText(/in full/)).toBeNull();
    expect(accounts.getByLabelText("Shortest password")).toHaveValue("14");
    expect(accounts.getAllByText("Default")).toHaveLength(3);
    expect(accounts.getByText("Saved")).toBeInTheDocument();
  });

  it("says its default beside it while it is not at it", async () => {
    settings();
    const { user } = await renderSettings();

    const accounts = within(screen.getByRole("region", { name: "Accounts" }));
    expect(accounts.getByText("Default: 12")).toBeInTheDocument();
    // At the default, the placeholder, the select or the switch shows it already.
    expect(accounts.queryByText("Default: 7d")).toBeNull();
    expect(accounts.queryByText("Default: invite")).toBeNull();
    expect(accounts.queryByText("Default: Off")).toBeNull();

    await user.selectOptions(accounts.getByLabelText("Registration"), "open");
    expect(accounts.getByText("Default: invite")).toBeInTheDocument();
    await user.click(
      screen.getByRole("button", { name: "Reset Shortest password to its default" }),
    );
    expect(accounts.queryByText("Default: 12")).toBeNull();

    await user.click(menu().getByRole("link", { name: "Instance" }));
    const instance = within(await screen.findByRole("region", { name: "Instance" }));
    expect(instance.getByText("Default: Neon Teamspace")).toBeInTheDocument();
  });

  it("shows the default as its field's placeholder", async () => {
    settings();
    await renderSettings();

    const field = screen.getByLabelText("Idle sign-out");
    expect(field).toHaveValue("");
    expect(field).toHaveAttribute("placeholder", "Default: 7d");
    expect(field).toHaveAccessibleDescription(
      "A browser session unused this long signs out. Like 30m, 12h or 7d.",
    );
  });

  it("shows a pinned setting read-only, saying where it is set and where to change it", async () => {
    settings();
    const { user } = await renderSettings("/admin/settings/instance", "Instance");

    const instance = within(screen.getByRole("region", { name: "Instance" }));
    expect(instance.getByLabelText("Instance name")).toBeDisabled();
    expect(instance.getByLabelText("Instance name")).toHaveValue("Neon E2E");
    expect(instance.getByText("Set in the environment")).toBeInTheDocument();
    expect(instance.getByText("Change it with NEON_SETTINGS__INSTANCE__NAME.")).toBeInTheDocument();
    expect(instance.queryByRole("button", { name: /Reset/ })).toBeNull();

    await user.click(menu().getByRole("link", { name: "Mail" }));
    const mail = within(await screen.findByRole("region", { name: "Mail" }));
    expect(mail.getByLabelText("From name")).toBeDisabled();
    expect(mail.getByText("Set in the config file")).toBeInTheDocument();
    expect(mail.getByText("Change it in the config file.")).toBeInTheDocument();
  });

  it("resets a saved setting to its default", async () => {
    const patches = settings();
    const { user } = await renderSettings();

    await user.click(
      screen.getByRole("button", { name: "Reset Shortest password to its default" }),
    );
    const field = screen.getByLabelText("Shortest password");
    expect(field).toHaveFocus();
    expect(field).toHaveValue("");
    expect(field).toHaveAttribute("placeholder", "Default: 12");
    expect(screen.getByText(/Goes back to the default when saved/)).toBeInTheDocument();
    expect(screen.getByText("Unsaved")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Reset Shortest password/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(patches).toEqual([{ "auth.min_password_length": null }]));
  });

  it("goes back to the default once its field is emptied", async () => {
    const patches = settings();
    const { user } = await renderSettings();

    await user.clear(screen.getByLabelText("Shortest password"));
    expect(screen.getByText("1 unsaved change")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(patches).toEqual([{ "auth.min_password_length": null }]));
  });

  it("picks some of a set's options, in the listed order", async () => {
    const patches = settings();
    const { user } = await renderSettings("/admin/settings/mcp", "MCP");

    const mcp = within(screen.getByRole("region", { name: "MCP" }));
    const people = mcp.getByRole("button", { name: "user" });
    const agent = mcp.getByRole("button", { name: "agent" });
    expect(people).toHaveAttribute("aria-pressed", "true");
    expect(agent).toHaveAttribute("aria-pressed", "true");
    await user.click(agent);
    expect(agent).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText("1 unsaved change")).toBeInTheDocument();
    await user.click(agent);
    expect(screen.queryByText("1 unsaved change")).toBeNull();
    await user.click(people);
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(patches).toEqual([{ "mcp.identities": ["agent"] }]));
  });
});

describe("a secret", () => {
  it("never shows its value, and says it is saved", async () => {
    settings();
    await renderSettings("/admin/settings/mail", "Mail");

    const secret = screen.getByLabelText("Password");
    expect(secret).toHaveAttribute("type", "password");
    expect(secret).toHaveValue("");
    expect(secret).toHaveAttribute("placeholder", "Saved. Type a new value to replace it.");
    expect(secret).toHaveAccessibleDescription(
      "Password, in short. Kept encrypted, and never shown again.",
    );
    expect(screen.queryByDisplayValue("[redacted]")).toBeNull();
    expect(screen.queryByText("[redacted]")).toBeNull();
  });

  it("is replaced by a value typed in", async () => {
    const patches = settings();
    const { user } = await renderSettings("/admin/settings/mail", "Mail");

    await user.type(screen.getByLabelText("Password"), "s3cret");
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(patches).toEqual([{ "mail.password": "s3cret" }]));
  });

  it("is cleared with Clear", async () => {
    const patches = settings();
    const { user } = await renderSettings("/admin/settings/mail", "Mail");

    expect(screen.queryByRole("button", { name: "Reset Password to its default" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Clear Password" }));
    expect(screen.getByLabelText("Password")).toHaveFocus();
    expect(screen.getByText(/Cleared when saved/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => expect(patches).toEqual([{ "mail.password": null }]));
  });

  it("says when none is set, with nothing to clear", async () => {
    settings();
    await renderSettings("/admin/settings/updates", "Updates");

    const updates = within(screen.getByRole("region", { name: "Updates" }));
    expect(updates.getByLabelText("Updater token")).toHaveAttribute("placeholder", "Not set");
    expect(updates.getByText("Not set")).toBeInTheDocument();
    expect(updates.queryByRole("button", { name: /Clear/ })).toBeNull();
  });

  it("set in the environment, says it is set there and shows read-only, saved nowhere here", async () => {
    const pinnedToken = setting({
      key: "updates.updater_token",
      label: "Updater token",
      kind: "secret",
      value: "[redacted]",
      default: "",
      source: "env",
      pinned: true,
      browser_only: true,
    });
    settings(ALL.map((entry) => (entry.key === pinnedToken.key ? pinnedToken : entry)));
    await renderSettings("/admin/settings/updates", "Updates");

    const updates = within(screen.getByRole("region", { name: "Updates" }));
    const field = updates.getByLabelText("Updater token");
    expect(field).toBeDisabled();
    expect(field).toHaveValue("");
    expect(field).toHaveAttribute("placeholder", "Set");
    expect(field).toHaveAccessibleDescription("Updater token, in short. Never shown.");
    expect(updates.getByText("Set in the environment")).toBeInTheDocument();
    expect(
      updates.getByText("Change it with NEON_SETTINGS__UPDATES__UPDATER_TOKEN."),
    ).toBeInTheDocument();
    expect(updates.queryByRole("button", { name: /Clear/ })).toBeNull();
  });
});

describe("saving", () => {
  it("saves the changes of every page together, the menu marking those that hold some", async () => {
    const patches = settings();
    const { user } = await renderSettings();

    await user.selectOptions(screen.getByLabelText("Registration"), "open");
    await user.click(
      within(screen.getByRole("radiogroup", { name: "Requests to join" })).getByRole("radio", {
        name: "On",
      }),
    );
    const ttl = screen.getByLabelText("Idle sign-out");
    await user.type(ttl, "12h");
    await user.click(menu().getByRole("link", { name: "Mail" }));
    await user.type(await screen.findByLabelText("Mail server"), "smtp.example.com");
    await user.type(screen.getByLabelText("Password"), "s3cret");

    expect(menu().getByRole("link", { name: "Accounts, 3 unsaved" })).toBeInTheDocument();
    expect(menu().getByRole("link", { name: "Mail, 2 unsaved" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(screen.getByText("5 unsaved changes")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    expect(await screen.findByText("Saved.")).toBeInTheDocument();
    expect(patches).toEqual([
      {
        "auth.registration": "open",
        "auth.requests": true,
        "auth.session_idle_ttl": "12h",
        "mail.host": "smtp.example.com",
        "mail.password": "s3cret",
      },
    ]);
    expect(menu().getByRole("link", { name: "Accounts" })).toBeInTheDocument();
  });

  it("sends whole numbers as numbers, and refuses anything else before sending", async () => {
    const patches = settings();
    const { user } = await renderSettings();

    const field = screen.getByLabelText("Shortest password");
    await user.clear(field);
    await user.type(field, "twelve");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(field).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Nothing was saved: fix the settings marked below.",
    );
    expect(patches).toEqual([]);

    await user.clear(field);
    await user.type(field, "16");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(patches).toEqual([{ "auth.min_password_length": 16 }]));
  });

  const needsMail = "needs mail set up first: mail.enabled on, with mail.host and mail.from";
  const hostAlone = "want a host alone, such as smtp.example.com";

  /**
   * Turns requests to join on, on Accounts, types a host with a port on Mail, and saves:
   * the server refuses both, and the Mail page stays open.
   */
  async function saveTwoRefused() {
    settings();
    server.use(
      http.patch("/api/v1/admin/settings", () =>
        apiError(400, "invalid_settings", "nothing was saved: some settings are invalid", {
          problems: [
            { key: "auth.requests", message: needsMail },
            { key: "mail.host", message: hostAlone },
          ],
        }),
      ),
    );
    const app = await renderSettings();

    await app.user.click(
      within(screen.getByRole("radiogroup", { name: "Requests to join" })).getByRole("radio", {
        name: "On",
      }),
    );
    await app.user.click(menu().getByRole("link", { name: "Mail" }));
    const host = await screen.findByLabelText("Mail server");
    await app.user.type(host, "smtp.example.com:25");
    await app.user.click(screen.getByRole("button", { name: "Save changes" }));
    return { ...app, host, alert: await screen.findByRole("alert") };
  }

  it("shows the server's problem at each setting it refused, and links those on other pages", async () => {
    const { user, router, host, alert } = await saveTwoRefused();

    expect(alert).toHaveTextContent(
      "Nothing was saved: fix the settings marked here and on these pages:",
    );
    expect(host).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByText(hostAlone)).toBeInTheDocument();
    expect(screen.getByText("2 unsaved changes")).toBeInTheDocument();
    expect(menu().getByRole("link", { name: "Accounts, 1 unsaved, needs a fix" })).toBeVisible();

    await user.click(within(alert).getByRole("link", { name: "Requests to join, in Accounts" }));
    expect(await screen.findByRole("region", { name: "Accounts" })).toBeInTheDocument();
    expect(router.state.location.hash).toBe("auth.requests");
    expect(screen.getByText(needsMail)).toBeInTheDocument();
  });

  it("keeps the other refusals while one refused setting is changed", async () => {
    const { user, host } = await saveTwoRefused();

    await user.type(host, "{Backspace}{Backspace}{Backspace}");
    expect(host).not.toHaveAttribute("aria-invalid");
    expect(screen.queryByText(hostAlone)).toBeNull();
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(
      "Nothing was saved: fix the settings marked here and on these pages:",
    );
    expect(
      within(alert).getByRole("link", { name: "Requests to join, in Accounts" }),
    ).toBeInTheDocument();
    expect(menu().getByRole("link", { name: "Accounts, 1 unsaved, needs a fix" })).toBeVisible();
    expect(menu().getByRole("link", { name: "Mail, 1 unsaved" })).toBeVisible();

    await user.click(menu().getByRole("link", { name: /^Accounts/ }));
    const requests = within(await screen.findByRole("region", { name: "Accounts" }));
    expect(requests.getByText(needsMail)).toBeInTheDocument();
  });

  it("discards the changes", async () => {
    const patches = settings();
    const { user } = await renderSettings();

    await user.selectOptions(screen.getByLabelText("Registration"), "closed");
    await user.click(screen.getByRole("button", { name: "Discard" }));

    expect(screen.getByLabelText("Registration")).toHaveValue("invite");
    expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
    expect(patches).toEqual([]);
  });

  it("drops a change typed back to the saved value", async () => {
    settings();
    const { user } = await renderSettings();

    await user.selectOptions(screen.getByLabelText("Registration"), "open");
    expect(screen.getByText("1 unsaved change")).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("Registration"), "invite");
    expect(screen.queryByText(/unsaved change/)).toBeNull();
  });
});

const adminTabs = () => within(screen.getByRole("navigation", { name: "Admin" }));

describe("leaving with changes not saved", () => {
  it("asks first: Cancel stays with the changes, Leave goes", async () => {
    settings();
    const { user, router } = await renderSettings();

    await user.selectOptions(screen.getByLabelText("Registration"), "open");
    await user.click(adminTabs().getByRole("link", { name: "Users" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Leave without saving?" });
    expect(dialog).toHaveTextContent("You lose 1 unsaved change to the settings.");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));

    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(router.state.location.pathname).toBe("/admin/settings/accounts");
    expect(screen.getByLabelText("Registration")).toHaveValue("open");

    await user.click(adminTabs().getByRole("link", { name: "Users" }));
    await user.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Leave" }),
    );
    await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/admin\/?$/));
  });

  it("moves between the settings' pages without asking, and leaves freely once saved", async () => {
    settings();
    server.use(
      http.get("/api/v1/admin/settings/history", () =>
        HttpResponse.json({ changes: [], next: null }),
      ),
    );
    const { user, router } = await renderSettings();

    await user.selectOptions(screen.getByLabelText("Registration"), "open");
    await user.click(menu().getByRole("link", { name: /^Mail/ }));
    expect(await screen.findByRole("region", { name: "Mail" })).toBeInTheDocument();
    await user.click(menu().getByRole("link", { name: "History" }));
    expect(await screen.findByRole("region", { name: "History" })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved.");
    await user.click(adminTabs().getByRole("link", { name: "Users" }));
    await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/admin\/?$/));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
});

describe("the overview", () => {
  it("sums up mail, the secret key, sign-ups and each group", async () => {
    settings();
    server.use(
      http.get("/api/v1/admin/settings", () =>
        HttpResponse.json({ ...list(ALL, NO_MAIL), secret_key_configured: false }),
      ),
    );
    const { user, router } = await renderSettings("/admin/settings", "At a glance");

    const glance = within(screen.getByRole("region", { name: "At a glance" }));
    expect(glance.getByText("Not set up")).toBeInTheDocument();
    expect(glance.getByText("Mail cannot go yet: mail.enabled is off.")).toBeInTheDocument();
    expect(glance.getByText(/^Not set: secret settings cannot be saved/)).toBeInTheDocument();
    expect(glance.getByText("By invite")).toBeInTheDocument();
    expect(glance.getByText("2 settings")).toBeInTheDocument();

    const groups = within(screen.getByRole("region", { name: "Settings" }));
    expect(groups.getByRole("link", { name: /^Accounts/ })).toHaveTextContent(
      "Accounts4 settings · 1 saved",
    );
    await user.click(glance.getByRole("link", { name: "Mail settings" }));
    expect(await screen.findByRole("region", { name: "Mail" })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe("/admin/settings/mail");
  });

  it("shows the version and updates as the settings just saved make them", async () => {
    const newer: Updates = {
      ...testUpdates,
      latest: {
        version: "0.2.0",
        prerelease: false,
        url: "https://github.com/lein3000zzz/neon-teamspace/releases/tag/v0.2.0",
        published_at: "2026-11-27T18:30:00Z",
      },
      newer: true,
      checked_at: "2026-11-28T09:00:00Z",
    };
    const patches = settings();
    server.use(
      http.get("/api/v1/admin/updates", () =>
        HttpResponse.json(
          patches.length === 0
            ? newer
            : {
                ...newer,
                updater: {
                  set_up: true,
                  status: { state: "idle", updater_version: "0.2.0" },
                  error: null,
                },
              },
        ),
      ),
    );
    const { user } = await renderSettings("/admin/settings", "At a glance");
    expect(
      await within(screen.getByRole("region", { name: "Version and updates" })).findByLabelText(
        "Commands",
      ),
    ).toBeInTheDocument();

    await user.click(menu().getByRole("link", { name: "Updates" }));
    await user.type(
      await screen.findByLabelText("Updater token"),
      "fake-updater-token-for-the-settings-test",
    );
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved.");
    await user.click(screen.getByRole("link", { name: "overview" }));

    const panel = within(await screen.findByRole("region", { name: "Version and updates" }));
    expect(await panel.findByRole("button", { name: "Update to 0.2.0" })).toBeEnabled();
    expect(panel.queryByLabelText("Commands")).toBeNull();
  });
});

/** A change the history lists: Grace renamed the instance, unless said otherwise. */
function change(fields: Partial<SettingChange> & Pick<SettingChange, "id">): SettingChange {
  return {
    key: "instance.name",
    label: "Instance name",
    secret: false,
    old_value: "Neon Teamspace",
    new_value: "Acme",
    changed_at: "2026-11-28T10:00:00Z",
    changed_by: { id: grace.id, email: grace.email, display_name: grace.display_name },
    ...fields,
  };
}

describe("the history", () => {
  it("lists who changed which setting and when, a secret's values hidden, a page at a time", async () => {
    settings();
    const asked: (string | null)[] = [];
    server.use(
      http.get("/api/v1/admin/settings/history", ({ request }) => {
        const after = new URL(request.url).searchParams.get("after");
        asked.push(after);
        return HttpResponse.json(
          after === null
            ? {
                changes: [
                  change({
                    id: "c3",
                    key: "mail.password",
                    label: "Password",
                    secret: true,
                    old_value: "",
                    new_value: "[redacted]",
                  }),
                  change({ id: "c2" }),
                ],
                next: "c2",
              }
            : {
                changes: [
                  change({
                    id: "c1",
                    key: "auth.registration",
                    label: "Registration",
                    old_value: "invite",
                    new_value: "open",
                    changed_at: "2026-11-27T09:00:00Z",
                    changed_by: null,
                  }),
                  change({
                    id: "c0",
                    key: "removed.setting",
                    label: "removed.setting",
                    old_value: true,
                    new_value: false,
                    changed_by: { id: "gone", email: null, display_name: null },
                  }),
                ],
                next: null,
              },
        );
      }),
    );
    const { user } = await renderSettings("/admin/settings/history", "History");

    const history = within(screen.getByRole("region", { name: "History" }));
    const entries = await history.findAllByRole("listitem");
    expect(entries).toHaveLength(2);
    const [password, instance] = entries.map((entry) => within(entry));
    expect(password?.getByRole("link", { name: "Password" })).toHaveAttribute(
      "href",
      "/admin/settings/mail#mail.password",
    );
    expect(password?.getByText("Changed")).toBeInTheDocument();
    expect(history.queryByText("[redacted]")).toBeNull();
    expect(instance?.getByText("Neon Teamspace")).toBeInTheDocument();
    expect(instance?.getByText("Acme")).toBeInTheDocument();
    expect(instance?.getByText("By Grace (grace@example.com)", { exact: false })).toBeVisible();
    expect(instance?.getByText(formatDateTime("2026-11-28T10:00:00Z"))).toBeInTheDocument();

    await user.click(history.getByRole("button", { name: "Load more" }));
    expect(await history.findByText(/By the server/)).toBeInTheDocument();
    expect(history.getByText(/By a deleted account/)).toBeInTheDocument();
    expect(history.getByText("removed.setting", { selector: "span" })).toBeInTheDocument();
    expect(history.getByText("On")).toBeInTheDocument();
    expect(history.queryByRole("button", { name: "Load more" })).toBeNull();
    expect(asked).toEqual([null, "c2"]);
  });

  it("says when nothing was changed yet", async () => {
    settings();
    server.use(
      http.get("/api/v1/admin/settings/history", () =>
        HttpResponse.json({ changes: [], next: null }),
      ),
    );
    await renderSettings("/admin/settings/history", "History");

    expect(await screen.findByText("No changes yet.")).toBeInTheDocument();
  });
});

const mailRegion = () => within(screen.getByRole("region", { name: "Mail" }));

async function renderMail() {
  return renderSettings("/admin/settings/mail", "Mail");
}

describe("the mail status", () => {
  const ready: MailStatus = { configured: true };

  it("says what mail is missing, and offers a test only once mail can go", async () => {
    settings();
    await renderMail();

    const mail = mailRegion();
    expect(mail.getByText("Not set up")).toBeInTheDocument();
    expect(mail.getByText("Mail cannot go yet: mail.enabled is off.")).toBeInTheDocument();
    expect(mail.getByRole("button", { name: "Send a test mail" })).toBeDisabled();
  });

  it("sends a test mail to the admin's own address, then shows the mail server took it", async () => {
    const sentAt = "2026-11-21T10:00:00Z";
    let status = ready;
    const bodies: unknown[] = [];
    settings();
    server.use(
      http.get("/api/v1/admin/settings", () => HttpResponse.json(list(ALL, status))),
      http.post("/api/v1/admin/mail/test", async ({ request }) => {
        bodies.push(await request.json());
        status = { ...ready, last_sent_at: sentAt };
        return HttpResponse.json({ queued: true, to: grace.email }, { status: 202 });
      }),
    );
    const { user } = await renderMail();

    const mail = mailRegion();
    expect(mail.getByText("Set up")).toBeInTheDocument();
    expect(mail.getAllByText("None since the server started")).toHaveLength(2);
    const to = mail.getByRole("textbox", { name: "Send a test mail to" });
    expect(to).toHaveValue(grace.email);
    expect(to).toHaveAccessibleDescription(
      "Your address, or any other. The mail says it is a test from this instance, sent by you.",
    );
    await user.click(mail.getByRole("button", { name: "Send a test mail" }));

    expect(
      await mail.findByText(/A test mail to grace@example.com is in the queue/),
    ).toBeInTheDocument();
    expect(await mail.findByText(formatDateTime(sentAt))).toBeInTheDocument();
    expect(bodies).toEqual([{ to: grace.email }]);
  });

  it("sends a test mail to any address typed in, with Enter too", async () => {
    const bodies: unknown[] = [];
    settings(ALL, ready);
    server.use(
      http.post("/api/v1/admin/mail/test", async ({ request }) => {
        const body = (await request.json()) as { to: string };
        bodies.push(body);
        return HttpResponse.json({ queued: true, to: body.to }, { status: 202 });
      }),
    );
    const { user } = await renderMail();

    const to = mailRegion().getByRole("textbox", { name: "Send a test mail to" });
    await user.clear(to);
    await user.type(to, "  postmaster@example.org {Enter}");

    expect(
      await mailRegion().findByText(/A test mail to postmaster@example.org is in the queue/),
    ).toBeInTheDocument();
    expect(bodies).toEqual([{ to: "postmaster@example.org" }]);
    expect(to).not.toHaveAttribute("aria-invalid");
  });

  it("says at the address what is wrong with it, and sends nothing", async () => {
    let tests = 0;
    settings(ALL, ready);
    server.use(
      http.post("/api/v1/admin/mail/test", () => {
        tests += 1;
        return HttpResponse.json({ queued: true, to: grace.email }, { status: 202 });
      }),
    );
    const { user } = await renderMail();

    const to = mailRegion().getByRole("textbox", { name: "Send a test mail to" });
    const send = mailRegion().getByRole("button", { name: "Send a test mail" });
    await user.clear(to);
    await user.click(send);
    expect(to).toHaveAttribute("aria-invalid", "true");
    expect(to).toHaveAccessibleDescription(expect.stringContaining("Fill this in."));
    expect(to).toHaveFocus();

    await user.type(to, "grace at example");
    expect(to).not.toHaveAttribute("aria-invalid");
    await user.click(send);
    expect(mailRegion().getByRole("alert")).toHaveTextContent(
      "Enter an address like name@example.com.",
    );
    expect(to).toHaveAccessibleDescription(
      expect.stringContaining("Enter an address like name@example.com."),
    );
    expect(tests).toBe(0);
  });

  it("says at the address why the server refused it, calling it wrong only when it is", async () => {
    settings(ALL, ready);
    server.use(
      http.post("/api/v1/admin/mail/test", () =>
        apiError(400, "invalid_email", "not an email address like name@example.com"),
      ),
    );
    const { user } = await renderMail();

    const to = mailRegion().getByRole("textbox", { name: "Send a test mail to" });
    const send = mailRegion().getByRole("button", { name: "Send a test mail" });
    await user.clear(to);
    await user.type(to, "ops@intranet");
    await user.click(send);

    expect(await mailRegion().findByRole("alert")).toHaveTextContent(
      "Not an email address like name@example.com.",
    );
    expect(to).toHaveAttribute("aria-invalid", "true");
    expect(to).toHaveAccessibleDescription(
      expect.stringContaining("Not an email address like name@example.com."),
    );
    await user.type(to, "s");
    expect(mailRegion().queryByRole("alert")).toBeNull();
    expect(to).not.toHaveAttribute("aria-invalid");

    server.use(
      http.post("/api/v1/admin/mail/test", () =>
        apiError(429, "rate_limited", "too many attempts: try again in 20s", { retryAfter: 20 }),
      ),
    );
    await user.click(send);
    expect(await mailRegion().findByRole("alert")).toHaveTextContent(
      "Too many attempts. Try again in 20 seconds.",
    );
    expect(to).toHaveAccessibleDescription(
      expect.stringContaining("Too many attempts. Try again in 20 seconds."),
    );
    expect(to).not.toHaveAttribute("aria-invalid");
  });

  it("asks again how a test mail went until the status changes, then stops", async () => {
    vi.useFakeTimers({
      toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"],
      shouldAdvanceTime: true,
    });
    const sentAt = "2026-11-21T10:00:00Z";
    let delivered = false;
    let reads = 0;
    settings();
    server.use(
      http.get("/api/v1/admin/settings", () => {
        reads += 1;
        const mail = delivered ? { ...ready, last_sent_at: sentAt } : ready;
        return HttpResponse.json(list(ALL, mail));
      }),
      http.post("/api/v1/admin/mail/test", () =>
        HttpResponse.json({ queued: true, to: grace.email }, { status: 202 }),
      ),
    );
    const { user } = await renderMail();

    await user.click(mailRegion().getByRole("button", { name: "Send a test mail" }));
    await mailRegion().findByText(/is in the queue/);
    delivered = true;
    await vi.advanceTimersByTimeAsync(2000);
    expect(await mailRegion().findByText(formatDateTime(sentAt))).toBeInTheDocument();

    const settled = reads;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(reads).toBe(settled);
  });

  it("shows the last failure with what the mail server answered", async () => {
    const failure = {
      at: "2026-11-21T10:00:00Z",
      kind: "password_reset",
      error: "permanent error (535): 5.7.8 Authentication credentials invalid",
      permanent: true,
    };
    settings(ALL, { ...ready, last_failure: failure });
    await renderMail();

    const mail = mailRegion();
    expect(mail.getByText(`Password reset, ${formatDateTime(failure.at)}:`)).toBeInTheDocument();
    expect(mail.getByText(failure.error)).toBeInTheDocument();
    expect(mail.getByText(/Not tried again/)).toBeInTheDocument();
  });

  it("says why a test mail was refused", async () => {
    settings(ALL, ready);
    server.use(
      http.post("/api/v1/admin/mail/test", () =>
        apiError(409, "mail_not_set_up", "mail is not set up: mail.host is not set"),
      ),
    );
    const { user } = await renderMail();

    await user.click(mailRegion().getByRole("button", { name: "Send a test mail" }));
    expect(await mailRegion().findByRole("alert")).toHaveTextContent(
      "Mail is not set up: mail.host is not set.",
    );
  });
});
