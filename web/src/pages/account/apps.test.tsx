import { screen, waitFor, within } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { describe, expect, it } from "vitest";
import type { ConnectedApp, NarrowApp } from "@/api/oauth";
import { apiError } from "@/test/fixtures";
import { renderApp } from "@/test/render-app";
import { server } from "@/test/server";
import { asPerson, design, people, scout, studio } from "@/test/workspaces";

const OPS = "0193a5b2-0000-7000-8000-00000000a003";

/** Example CLI, connected by Ada as herself in Design. */
const asAda: ConnectedApp = {
  id: "0193a5b2-0000-7000-8000-00000000e001",
  client: { id: "0193a5b2-0000-7000-8000-00000000d001", name: "Example CLI" },
  workspace: { id: design().id, name: "Design", slug: "design" },
  access: {
    level: "workspaces",
    all_workspaces: false,
    workspaces: [{ id: design().id, name: "Design", slug: "design", connected_by_in: true }],
  },
  identity: people.ada,
  connected_by: { id: people.ada.id, display_name: "Ada" },
  scopes: ["read", "write"],
  resource: "mcp",
  created_at: "2026-11-20T09:00:00Z",
  updated_at: "2026-11-20T09:00:00Z",
  last_used_at: "2026-11-21T09:00:00Z",
  connected_by_in_workspace: true,
};

/** Example Editor, connected by Ada as her agent Scout, never used since. */
const asScout: ConnectedApp = {
  ...asAda,
  id: "0193a5b2-0000-7000-8000-00000000e002",
  client: { id: "0193a5b2-0000-7000-8000-00000000d002", name: "Example Editor" },
  identity: asPerson(scout),
  scopes: ["read"],
  last_used_at: null,
};

/** Example Desk, with full access and every scope. */
const withFull: ConnectedApp = {
  ...asAda,
  id: "0193a5b2-0000-7000-8000-00000000e003",
  client: { id: "0193a5b2-0000-7000-8000-00000000d003", name: "Example Desk" },
  workspace: null,
  access: { level: "full", all_workspaces: false, workspaces: [] },
  scopes: ["read", "write", "admin"],
};

/** Example Board, in every workspace of Ada's. */
const inAll: ConnectedApp = {
  ...withFull,
  id: "0193a5b2-0000-7000-8000-00000000e004",
  client: { id: "0193a5b2-0000-7000-8000-00000000d004", name: "Example Board" },
  access: { level: "workspaces", all_workspaces: true, workspaces: [] },
  scopes: ["read", "write"],
};

/** Example Notes, in Design, Ops, which Ada left, and Studio. */
const inSome: ConnectedApp = {
  ...withFull,
  id: "0193a5b2-0000-7000-8000-00000000e005",
  client: { id: "0193a5b2-0000-7000-8000-00000000d005", name: "Example Notes" },
  access: {
    level: "workspaces",
    all_workspaces: false,
    workspaces: [
      { id: design().id, name: "Design", slug: "design", connected_by_in: true },
      { id: OPS, name: "Ops", slug: "ops", connected_by_in: false },
      { id: studio.id, name: "Studio", slug: "studio", connected_by_in: true },
    ],
  },
  scopes: ["read", "write"],
};

/**
 * The account's connected apps on the server, which disconnecting removes and
 * narrowing changes, as the server would, with each change recorded.
 */
function apps(initial: ConnectedApp[]) {
  let list = initial;
  const removed: string[] = [];
  const narrowed: { id: string; body: NarrowApp }[] = [];
  server.use(
    http.get("/api/v1/account/connected-apps", () => HttpResponse.json({ apps: list })),
    http.get("/api/v1/workspaces", () =>
      HttpResponse.json({
        workspaces: [{ ...design("owner") }, studio],
        can_create: true,
      }),
    ),
    http.delete("/api/v1/account/connected-apps/:id", ({ params }) => {
      removed.push(String(params["id"]));
      list = list.filter((app) => app.id !== params["id"]);
      return new HttpResponse(null, { status: 204 });
    }),
    http.put("/api/v1/account/connected-apps/:id/access", async ({ params, request }) => {
      const id = String(params["id"]);
      const body = (await request.json()) as NarrowApp;
      narrowed.push({ id, body });
      const names: Record<string, string> = { [design().id]: "Design", [studio.id]: "Studio" };
      list = list.map((app) =>
        app.id === id
          ? {
              ...app,
              access: {
                level: body.access,
                all_workspaces: body.all_workspaces ?? false,
                workspaces: (body.workspace_ids ?? []).map((workspace) => ({
                  id: workspace,
                  name: names[workspace] ?? "Ops",
                  slug: (names[workspace] ?? "Ops").toLowerCase(),
                  connected_by_in: workspace in names,
                })),
              },
              scopes: body.scopes as ConnectedApp["scopes"],
            }
          : app,
      );
      return HttpResponse.json(list.find((app) => app.id === id));
    }),
  );
  return { removed, narrowed };
}

/** The apps' cards, each named after its app. */
async function cards() {
  const region = within(await screen.findByRole("region", { name: "Connected apps" }));
  return region.findAllByRole("listitem", { name: /./ });
}

/** The card of the app named `name`. */
async function cardOf(name: string) {
  return within(await screen.findByRole("listitem", { name }));
}

/** The value of a card's Access row. */
function accessOf(card: ReturnType<typeof within>) {
  const label = card.getByText("Access", { selector: "dt" });
  return label.nextElementSibling;
}

describe("connected apps", () => {
  it("lists each app with its workspace, whom it acts as, its scopes and its last use", async () => {
    apps([asAda, asScout]);
    renderApp("/account/apps");

    const [cli, editor, ...rest] = await cards();
    expect(rest).toEqual([]);
    const first = within(cli as HTMLElement);
    expect(first.getByText("Example CLI")).toBeInTheDocument();
    expect(accessOf(first)).toHaveTextContent(/^Design$/);
    expect(first.getByText("You")).toBeInTheDocument();
    expect(first.getByText("Read")).toBeInTheDocument();
    expect(first.getByText("Write")).toBeInTheDocument();
    const second = within(editor as HTMLElement);
    expect(second.getByText("Scout")).toBeInTheDocument();
    expect(second.getByText("· via Ada")).toBeInTheDocument();
    expect(second.getByText("Never")).toBeInTheDocument();
    expect(second.queryByText("Write")).toBeNull();
  });

  it("shows how far each app reaches: full access marked, all workspaces, or those it names", async () => {
    apps([withFull, inAll, inSome]);
    renderApp("/account/apps");

    const full = await cardOf("Example Desk");
    const chip = within(accessOf(full) as HTMLElement).getByText("Full access");
    expect(chip.className).toMatch(/border-destructive/);
    expect(chip.querySelector("svg")).not.toBeNull();
    expect(
      full.getByRole("button", { name: "Disconnect Example Desk, with full access, as You" }),
    ).toBeInTheDocument();
    const all = await cardOf("Example Board");
    expect(accessOf(all)).toHaveTextContent(/^All workspaces$/);
    expect(
      all.getByRole("button", { name: "Disconnect Example Board from all your workspaces as You" }),
    ).toBeInTheDocument();
    const some = await cardOf("Example Notes");
    expect(accessOf(some)).toHaveTextContent(/^Design, Ops \(you left it\), Studio$/);
    expect(
      some.getByRole("button", {
        name: "Change access of Example Notes in Design, Ops, Studio as You",
      }),
    ).toBeInTheDocument();
    // Each button's name starts with the words it shows, so whoever says them hits it.
    for (const card of [full, all, some]) {
      for (const shown of ["Change access", "Disconnect"]) {
        const button = card.getByRole("button", { name: new RegExp(`^${shown}`) });
        expect(button).toHaveTextContent(shown);
      }
    }
  });

  it("narrows full access to some of the person's workspaces, offering nothing wider", async () => {
    const { narrowed } = apps([withFull]);
    const { user } = renderApp("/account/apps");

    const card = await cardOf("Example Desk");
    await user.click(
      card.getByRole("button", {
        name: "Change access of Example Desk, with full access, as You",
      }),
    );
    const dialog = within(
      await screen.findByRole("dialog", { name: "Change what Example Desk may do" }),
    );
    expect(
      dialog.getByText(
        "To give it more, connect it again from the app, and choose on the page it opens.",
      ),
    ).toBeInTheDocument();
    expect(dialog.getByRole("radio", { name: "Full access" })).toBeChecked();
    expect(dialog.getByRole("radio", { name: "All workspaces" })).not.toBeChecked();
    await user.click(dialog.getByRole("radio", { name: "Some workspaces" }));

    const save = dialog.getByRole("button", { name: "Save" });
    expect(save).toBeDisabled();
    expect(save).toHaveAccessibleDescription("Choose at least one workspace.");
    await user.click(await dialog.findByRole("checkbox", { name: "Studio" }));
    await user.click(dialog.getByRole("checkbox", { name: "Admin" }));
    await user.click(save);

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(narrowed).toEqual([
      {
        id: withFull.id,
        body: { access: "workspaces", workspace_ids: [studio.id], scopes: ["read", "write"] },
      },
    ]);
    expect(await screen.findByText("Changed what Example Desk may do.")).toBeInTheDocument();
    expect(accessOf(await cardOf("Example Desk"))).toHaveTextContent(/^Studio$/);
  });

  it("narrows full access to every workspace", async () => {
    const { narrowed } = apps([withFull]);
    const { user } = renderApp("/account/apps");

    await user.click(await screen.findByRole("button", { name: /^Change access of Example Desk/ }));
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(dialog.getByRole("radio", { name: "All workspaces" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(narrowed).toHaveLength(1));
    expect(narrowed[0]?.body).toEqual({
      access: "workspaces",
      all_workspaces: true,
      scopes: ["read", "write", "admin"],
    });
  });

  it("narrows every workspace to some, and offers no full access", async () => {
    const { narrowed } = apps([inAll]);
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", { name: /^Change access of Example Board/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByRole("radio", { name: "Full access" })).toBeNull();
    expect(dialog.getByRole("radio", { name: "All workspaces" })).toBeChecked();
    await user.click(dialog.getByRole("radio", { name: "Some workspaces" }));
    await user.click(await dialog.findByRole("checkbox", { name: "Design" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(narrowed).toHaveLength(1));
    expect(narrowed[0]?.body).toEqual({
      access: "workspaces",
      workspace_ids: [design().id],
      scopes: ["read", "write"],
    });
  });

  it("narrows some workspaces to fewer of them, never adding another", async () => {
    const { narrowed } = apps([inSome]);
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", { name: /^Change access of Example Notes/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.queryByRole("radio")).toBeNull();
    const boxes = dialog.getAllByRole("checkbox", { name: /Design|Ops|Studio/ });
    expect(boxes.map((box) => box.getAttribute("aria-checked"))).toEqual(["true", "true", "true"]);
    expect(dialog.getByRole("checkbox", { name: "Ops (you left it)" })).toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Design" }));
    await user.click(dialog.getByRole("checkbox", { name: "Ops (you left it)" }));
    await user.click(dialog.getByRole("checkbox", { name: "Studio" }));
    expect(dialog.getByRole("button", { name: "Save" })).toBeDisabled();
    await user.click(dialog.getByRole("checkbox", { name: "Studio" }));
    await user.click(dialog.getByRole("checkbox", { name: "Write" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(narrowed).toHaveLength(1));
    expect(narrowed[0]?.body).toEqual({
      access: "workspaces",
      workspace_ids: [studio.id],
      scopes: ["read"],
    });
  });

  it("narrows an agent's app and an app in one workspace by their scopes alone", async () => {
    const { narrowed } = apps([asAda, { ...asScout, scopes: ["read", "write"] }]);
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", {
        name: "Change access of Example Editor in Design as Scout",
      }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.getByText("It works in Design alone.")).toBeInTheDocument();
    expect(dialog.queryByRole("group", { name: "Access" })).toBeNull();
    const read = dialog.getByRole("checkbox", { name: "Read" });
    expect(read).toBeChecked();
    expect(read).toBeDisabled();
    await user.click(dialog.getByRole("checkbox", { name: "Write" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));

    await waitFor(() => expect(narrowed).toHaveLength(1));
    expect(narrowed[0]).toEqual({
      id: asScout.id,
      body: { access: "workspaces", workspace_ids: [design().id], scopes: ["read"] },
    });

    await user.click(
      await screen.findByRole("button", {
        name: "Change access of Example CLI in Design as You",
      }),
    );
    const again = within(await screen.findByRole("dialog"));
    expect(again.getByText("It works in Design alone.")).toBeInTheDocument();
    expect(again.queryByRole("checkbox", { name: "Admin" })).toBeNull();
  });

  it("shows a refusal in the dialog and keeps it open", async () => {
    apps([inAll]);
    server.use(
      http.put("/api/v1/account/connected-apps/:id/access", () =>
        apiError(
          400,
          "invalid_access",
          "this is more than the app has: connect it again from the app to give it more",
        ),
      ),
    );
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", { name: /^Change access of Example Board/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Save" }));

    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "This is more than the app has: connect it again from the app to give it more.",
    );
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("closes the dialog unchanged with Cancel", async () => {
    const { narrowed } = apps([inAll]);
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", { name: /^Change access of Example Board/ }),
    );
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Cancel" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(narrowed).toEqual([]);
  });

  it("disconnects one once confirmed", async () => {
    const { removed } = apps([asAda, asScout]);
    const { user } = renderApp("/account/apps");

    await user.click(
      await screen.findByRole("button", { name: "Disconnect Example Editor from Design as Scout" }),
    );
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.getByText("Disconnect Example Editor?")).toBeInTheDocument();
    await user.click(dialog.getByRole("button", { name: "Disconnect" }));

    await waitFor(async () => expect(await cards()).toHaveLength(1));
    expect(removed).toEqual([asScout.id]);
    expect(await screen.findByText("Example Editor is disconnected.")).toBeInTheDocument();
  });

  it("says an app of a workspace the person left is stopped, and still disconnects it", async () => {
    apps([
      {
        ...asAda,
        connected_by_in_workspace: false,
        access: {
          ...asAda.access,
          workspaces: [{ id: design().id, name: "Design", slug: "design", connected_by_in: false }],
        },
      },
    ]);
    renderApp("/account/apps");

    const [cli] = await cards();
    const card = within(cli as HTMLElement);
    expect(card.getByText("Stopped")).toBeInTheDocument();
    expect(card.getByText(/You are no longer in this workspace/)).toBeInTheDocument();
    expect(accessOf(card)).toHaveTextContent(/^Design \(you left it\)$/);
    expect(
      card.getByRole("button", { name: "Disconnect Example CLI from Design as You" }),
    ).toBeEnabled();
  });

  it("says an app of several workspaces the person left them all is stopped", async () => {
    apps([
      {
        ...inSome,
        connected_by_in_workspace: false,
        access: {
          ...inSome.access,
          workspaces: [
            { id: design().id, name: "Design", slug: "design", connected_by_in: false },
            { id: OPS, name: "Ops", slug: "ops", connected_by_in: false },
            { id: studio.id, name: "Studio", slug: "studio", connected_by_in: false },
          ],
        },
      },
    ]);
    renderApp("/account/apps");

    const card = await cardOf("Example Notes");
    expect(card.getByText("Stopped")).toBeInTheDocument();
    expect(card.getByText(/You are in none of its workspaces any more/)).toBeInTheDocument();
  });

  it("says when none is connected", async () => {
    apps([]);
    renderApp("/account/apps");

    expect(await screen.findByText("No apps are connected.")).toBeInTheDocument();
  });

  it("is a tab of the account", async () => {
    apps([]);
    const { user, router } = renderApp("/account");

    await user.click(await screen.findByRole("link", { name: "Connected apps" }));

    expect(router.state.location.pathname).toBe("/account/apps");
  });
});
