import { screen, waitFor, within } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "@/api/agents";
import type { ConsentInfo, ConsentOption, PersonAccessOffer } from "@/api/oauth";
import { rememberWorkspace } from "@/lib/last-workspace";
import { leaveFor } from "@/lib/leave";
import { ada, apiError, fakeSession, signedOut } from "@/test/fixtures";
import { renderApp } from "@/test/render-app";
import { server } from "@/test/server";
import { design, scout, studio } from "@/test/workspaces";

vi.mock("@/lib/leave", () => ({ leaveFor: vi.fn<(address: string) => void>() }));

const CLIENT = "0193a5b2-0000-7000-8000-00000000d001";
const REDIRECT = "http://127.0.0.1:43110/callback";

/** The request a client sent the browser with, as the authorization endpoint passes it on. */
const request = {
  response_type: "code",
  client_id: CLIENT,
  redirect_uri: REDIRECT,
  code_challenge: "c".repeat(43),
  code_challenge_method: "S256",
  scope: "read write",
  state: "opaque-state",
};
const consentPath = `/oauth/consent?${new URLSearchParams(request).toString()}`;

/** The exceptions of full access, as the page states them. */
const EXCEPTIONS =
  "Full access cannot change your password or email, see or end your sessions, make or revoke API tokens or connected apps, or delete your account, and it cannot delete or hand over a workspace or change the server's secret settings: those stay with you, signed in at a browser.";

/** Rover, Ada's agent in Studio. */
const rover: Agent = {
  ...scout,
  id: "0193a5b2-0000-7000-8000-00000000c0a2",
  workspace_id: studio.id,
  name: "Rover",
  hue: 30,
};

/** Design as the consent page offers it to Ada, a member there with her agent Scout. */
function option(patch: Partial<ConsentOption> = {}): ConsentOption {
  const workspace = design("member");
  return {
    id: workspace.id,
    name: workspace.name,
    slug: workspace.slug,
    icon: workspace.icon ?? null,
    hue: workspace.hue,
    role: "member",
    person_scopes: ["read", "write"],
    agents_on: true,
    agents: [scout],
    agent_scopes: ["read", "write"],
    ...patch,
  };
}

/** Studio, where Ada is a member with no agent. */
function studioOption(patch: Partial<ConsentOption> = {}): ConsentOption {
  return option({
    id: studio.id,
    name: studio.name,
    slug: studio.slug,
    icon: null,
    hue: studio.hue,
    agents: [],
    ...patch,
  });
}

/** What acting as the person may reach beyond one workspace, full access on. */
function personAccess(patch: Partial<PersonAccessOffer> = {}): PersonAccessOffer {
  return {
    all_workspaces_scopes: ["read", "write", "admin"],
    full_access_scopes: ["read", "write", "admin"],
    instance_admin: false,
    ...patch,
  };
}

function consentOf(workspaces: ConsentOption[], patch: Partial<ConsentInfo> = {}): ConsentInfo {
  return {
    client: { id: CLIENT, name: "Example CLI" },
    redirect_uri: REDIRECT,
    redirect_host: "http://127.0.0.1:43110",
    requested_scopes: ["read", "write"],
    resource: "mcp",
    workspaces,
    person_access: personAccess(),
    ...patch,
  };
}

/** The server's consent routes, answering with `consent`, recording what the page sent. */
function fakeConsent(consent: ConsentInfo) {
  const sent = { consent: [] as unknown[], approve: [] as unknown[], deny: [] as unknown[] };
  server.use(
    http.post("/api/v1/oauth/consent", async ({ request: asked }) => {
      sent.consent.push(await asked.json());
      return HttpResponse.json(consent);
    }),
    http.post("/api/v1/oauth/consent/approve", async ({ request: asked }) => {
      sent.approve.push(await asked.json());
      return HttpResponse.json({ redirect_to: `${REDIRECT}?code=c0de&state=opaque-state` });
    }),
    http.post("/api/v1/oauth/consent/deny", async ({ request: asked }) => {
      sent.deny.push(await asked.json());
      return HttpResponse.json({ redirect_to: `${REDIRECT}?error=access_denied` });
    }),
  );
  return sent;
}

/** The card of the consent page. */
async function card(name = "Connect Example CLI?") {
  return within(await screen.findByRole("region", { name }));
}

/** Allows the client, and answers what the page sent. */
async function allowed(
  sent: ReturnType<typeof fakeConsent>,
  user: ReturnType<typeof renderApp>["user"],
  page: Awaited<ReturnType<typeof card>>,
  button = "Allow",
) {
  await user.click(page.getByRole("button", { name: button }));
  await waitFor(() => expect(sent.approve).toHaveLength(1));
  return sent.approve[0];
}

beforeEach(() => {
  vi.mocked(leaveFor).mockClear();
});

describe("the consent page", () => {
  it("names the app and where the browser goes back to, acting as the person with workspace access to start", async () => {
    const sent = fakeConsent(consentOf([option()]));
    renderApp(consentPath);

    const page = await card();
    expect(page.getByText(/what the app calls itself: nobody checked it/)).toBeInTheDocument();
    expect(page.getByText("Then you go back to http://127.0.0.1:43110.")).toBeInTheDocument();
    expect(page.getByText("Signed in as ada@example.com.")).toBeInTheDocument();
    expect(page.getByRole("radio", { name: "Me, Ada" })).toBeChecked();
    expect(page.getByRole("radio", { name: "Scout, my agent in Design" })).not.toBeChecked();
    const access = within(page.getByRole("group", { name: "Access" }));
    expect(access.getByRole("radio", { name: "Workspace access" })).toBeChecked();
    expect(access.getByRole("radio", { name: "Full access" })).not.toBeChecked();
    expect(
      access.getByRole("checkbox", { name: "All my workspaces, now and later" }),
    ).not.toBeChecked();
    expect(access.getByRole("checkbox", { name: "Design" })).toBeChecked();
    const read = page.getByRole("checkbox", { name: "Read" });
    expect(read).toBeChecked();
    expect(read).toBeDisabled();
    expect(page.getByRole("checkbox", { name: "Write" })).toBeChecked();
    expect(page.queryByRole("checkbox", { name: "Admin" })).toBeNull();
    expect(page.queryByText(EXCEPTIONS)).toBeNull();
    expect(page.getByRole("button", { name: "Allow" })).toBeEnabled();
    expect(sent.consent).toEqual([request]);
  });

  it("ticks the workspace the person used last in this browser, and allows the workspaces ticked", async () => {
    rememberWorkspace(ada.id, studio.id);
    const sent = fakeConsent(consentOf([option(), studioOption()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    expect(page.getByRole("checkbox", { name: "Design" })).not.toBeChecked();
    expect(page.getByRole("checkbox", { name: "Studio" })).toBeChecked();
    await user.click(page.getByRole("checkbox", { name: "Design" }));

    expect(await allowed(sent, user, page)).toEqual({
      request,
      access: "workspaces",
      workspace_ids: [design().id, studio.id],
      scopes: ["read", "write"],
    });
    await waitFor(() =>
      expect(leaveFor).toHaveBeenCalledWith(`${REDIRECT}?code=c0de&state=opaque-state`),
    );
    expect(await screen.findByRole("heading", { name: "Back to the app" })).toBeVisible();
  });

  it("ticks the first workspace by name when the one used last is not among the person's", async () => {
    rememberWorkspace(ada.id, "0193a5b2-0000-7000-8000-00000000a0ff");
    fakeConsent(consentOf([option(), studioOption()]));
    renderApp(consentPath);

    const page = await card();
    expect(page.getByRole("checkbox", { name: "Design" })).toBeChecked();
    expect(page.getByRole("checkbox", { name: "Studio" })).not.toBeChecked();
  });

  it("asks for at least one workspace, and allows nothing until one is ticked", async () => {
    const sent = fakeConsent(consentOf([option(), studioOption()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("checkbox", { name: "Design" }));

    const allow = page.getByRole("button", { name: "Allow" });
    expect(allow).toBeDisabled();
    expect(allow).toHaveAccessibleDescription("Choose at least one workspace, or all of them.");
    expect(page.getByRole("group", { name: "Workspaces" })).toHaveAccessibleDescription(
      "Choose at least one workspace, or all of them.",
    );
    await user.click(page.getByRole("checkbox", { name: "Studio" }));
    expect(allow).toBeEnabled();
    expect(page.queryByText("Choose at least one workspace, or all of them.")).toBeNull();
    expect(await allowed(sent, user, page)).toMatchObject({ workspace_ids: [studio.id] });
  });

  it("ticks and locks every workspace with all of them, now and later, and allows all", async () => {
    const sent = fakeConsent(consentOf([option(), studioOption()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("checkbox", { name: "All my workspaces, now and later" }));

    for (const name of ["Design", "Studio"]) {
      const box = page.getByRole("checkbox", { name });
      expect(box).toBeChecked();
      expect(box).toBeDisabled();
    }
    const admin = page.getByRole("checkbox", { name: "Admin" });
    expect(admin).not.toBeChecked();
    expect(admin).toHaveAccessibleDescription(
      "Admin work in each workspace you own or administer, now and later.",
    );
    expect(await allowed(sent, user, page)).toEqual({
      request,
      access: "workspaces",
      all_workspaces: true,
      scopes: ["read", "write"],
    });
  });

  it("never chooses full access for the person, warns of what it does and cannot do, then allows it", async () => {
    const sent = fakeConsent(consentOf([option(), studioOption()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    const full = page.getByRole("radio", { name: "Full access" });
    expect(full).not.toBeChecked();
    expect(full).toHaveAccessibleDescription(
      "It acts as you anywhere on this instance: every workspace, now and later, making workspaces, your inbox, invitations and preferences.",
    );
    await user.click(full);

    const caution = page
      .getByText("Full access is the powerful choice")
      .closest("[data-slot=alert]");
    expect(caution).toHaveAttribute("role", "status");
    expect(caution).toHaveTextContent(EXCEPTIONS);
    expect(page.queryByText(/You are an instance admin/)).toBeNull();
    expect(page.queryByRole("group", { name: "Workspaces" })).toBeNull();
    expect(page.queryByRole("button", { name: "Allow" })).toBeNull();
    expect(page.getByRole("checkbox", { name: "Admin" })).toHaveAccessibleDescription(
      "Admin work in each workspace you own or administer.",
    );

    expect(await allowed(sent, user, page, "Allow full access")).toEqual({
      request,
      access: "full",
      scopes: ["read", "write"],
    });
  });

  it("tells an instance admin that full access with admin does the instance's admin work", async () => {
    const sent = fakeConsent(
      consentOf([option()], {
        requested_scopes: ["read", "write", "admin"],
        person_access: personAccess({ instance_admin: true }),
      }),
    );
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("radio", { name: "Full access" }));

    expect(
      page.getByText(
        "You are an instance admin: with Admin ticked, it does the instance's admin work too.",
      ),
    ).toBeInTheDocument();
    const admin = page.getByRole("checkbox", { name: "Admin" });
    expect(admin).toBeChecked();
    expect(admin).toHaveAccessibleDescription(
      "Admin work in each workspace you own or administer, and the instance's admin work.",
    );
    expect(await allowed(sent, user, page, "Allow full access")).toEqual({
      request,
      access: "full",
      scopes: ["read", "write", "admin"],
    });
  });

  it("goes back from full access to workspace access with the workspaces as they were ticked", async () => {
    rememberWorkspace(ada.id, studio.id);
    const sent = fakeConsent(consentOf([option(), studioOption()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("radio", { name: "Full access" }));
    await user.click(page.getByRole("radio", { name: "Workspace access" }));

    expect(page.queryByText(EXCEPTIONS)).toBeNull();
    expect(page.getByRole("checkbox", { name: "Studio" })).toBeChecked();
    expect(await allowed(sent, user, page)).toMatchObject({ workspace_ids: [studio.id] });
  });

  it("offers no full access while it is turned off", async () => {
    fakeConsent(
      consentOf([option()], { person_access: personAccess({ full_access_scopes: null }) }),
    );
    renderApp(consentPath);

    const page = await card();
    expect(page.getByRole("radio", { name: "Workspace access" })).toBeChecked();
    expect(page.queryByRole("radio", { name: "Full access" })).toBeNull();
  });

  it("offers admin once a ticked workspace is one the person owns or administers", async () => {
    rememberWorkspace(ada.id, studio.id);
    fakeConsent(
      consentOf(
        [option({ role: "owner", person_scopes: ["read", "write", "admin"] }), studioOption()],
        { requested_scopes: ["read", "write", "admin"] },
      ),
    );
    const { user } = renderApp(consentPath);

    const page = await card();
    expect(page.queryByRole("checkbox", { name: "Admin" })).toBeNull();
    await user.click(page.getByRole("checkbox", { name: "Design" }));
    const admin = page.getByRole("checkbox", { name: "Admin" });
    expect(admin).toBeChecked();
    expect(admin).toHaveAccessibleDescription(
      "Admin work in the ticked workspaces you own or administer.",
    );
    await user.click(page.getByRole("radio", { name: "Scout, my agent in Design" }));
    expect(page.queryByRole("checkbox", { name: "Admin" })).toBeNull();
    expect(page.getByRole("checkbox", { name: "Write" })).toBeChecked();
  });

  it("approves as an agent in its own workspace, with no access to choose", async () => {
    const sent = fakeConsent(consentOf([option(), studioOption({ agents: [rover] })]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("radio", { name: "Rover, my agent in Studio" }));
    expect(page.queryByRole("group", { name: "Access" })).toBeNull();
    expect(page.queryByRole("radio", { name: "Full access" })).toBeNull();
    await user.click(page.getByRole("checkbox", { name: "Write" }));

    expect(await allowed(sent, user, page)).toEqual({
      request,
      workspace_id: studio.id,
      agent_id: rover.id,
      scopes: ["read"],
    });
  });

  it("starts the scopes again when the identity or the access changes", async () => {
    fakeConsent(consentOf([option()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("checkbox", { name: "Write" }));
    await user.click(page.getByRole("radio", { name: "Full access" }));
    expect(page.getByRole("checkbox", { name: "Write" })).toBeChecked();
    await user.click(page.getByRole("checkbox", { name: "Write" }));
    await user.click(page.getByRole("radio", { name: "Scout, my agent in Design" }));
    expect(page.getByRole("checkbox", { name: "Write" })).toBeChecked();
  });

  it("offers agents alone while acting as the person is off", async () => {
    const sent = fakeConsent(
      consentOf([option({ person_scopes: null }), studioOption({ person_scopes: null })], {
        person_access: null,
      }),
    );
    const { user } = renderApp(consentPath);

    const page = await card();
    expect(page.queryByRole("radio", { name: "Me, Ada" })).toBeNull();
    expect(page.getByRole("radio", { name: "Scout, my agent in Design" })).toBeChecked();
    expect(page.queryByRole("group", { name: "Access" })).toBeNull();
    expect(await allowed(sent, user, page)).toEqual({
      request,
      workspace_id: design().id,
      agent_id: scout.id,
      scopes: ["read", "write"],
    });
  });

  it("says when acting as an agent is turned off", async () => {
    fakeConsent(consentOf([option({ agents_on: false, agents: [] })]));
    renderApp(consentPath);

    const page = await card();
    expect(page.getByRole("radio", { name: "Me, Ada" })).toBeChecked();
    expect(page.getByRole("group", { name: "Act as" })).toHaveAccessibleDescription(
      "Acting as an agent is turned off, in your workspaces or on the whole instance.",
    );
  });

  it("tells a guest that guests own no agents, rather than that agents are off", async () => {
    fakeConsent(consentOf([option({ role: "guest", agents_on: false, agents: [] })]));
    renderApp(consentPath);

    const page = await card();
    expect(page.getByRole("radio", { name: "Me, Ada" })).toBeChecked();
    expect(
      page.getByText("Guests own no agents, so the app can act only as you."),
    ).toBeInTheDocument();
    expect(page.queryByText(/turned off/)).toBeNull();
  });

  it("says when the person has no agent that works", async () => {
    fakeConsent(consentOf([option({ agents: [] }), studioOption()]));
    renderApp(consentPath);

    const page = await card();
    expect(
      page.getByText("You have no agent that works. Make one in a workspace's settings."),
    ).toBeInTheDocument();
  });

  it("connects a person in no workspace yet for later, with all of them or full access", async () => {
    const sent = fakeConsent(consentOf([]));
    const { user } = renderApp(consentPath);

    const page = await card();
    expect(page.getByText("You are in no workspace yet.")).toBeInTheDocument();
    expect(page.getByRole("checkbox", { name: "All my workspaces, now and later" })).toBeChecked();
    expect(page.getByRole("radio", { name: "Full access" })).toBeInTheDocument();
    expect(await allowed(sent, user, page)).toEqual({
      request,
      access: "workspaces",
      all_workspaces: true,
      scopes: ["read", "write"],
    });
  });

  it("scrolls a long list of workspaces inside the card", async () => {
    const many = Array.from({ length: 10 }, (_, index) =>
      studioOption({
        id: `0193a5b2-0000-7000-8000-0000000a10${index}`,
        name: `Workspace ${index}`,
      }),
    );
    fakeConsent(consentOf(many));
    renderApp(consentPath);

    const page = await card();
    const list = page.getByRole("checkbox", { name: "Workspace 9" }).closest(".overflow-y-auto");
    expect(list).not.toBeNull();
    expect(page.getByRole("button", { name: "Allow" })).toBeVisible();
  });

  it("says when there is nowhere to connect it, and denies from there", async () => {
    const sent = fakeConsent(
      consentOf([option({ person_scopes: null, agents_on: false, agents: [] })], {
        person_access: null,
      }),
    );
    const { user } = renderApp(consentPath);

    const page = await card("Nowhere to connect it");
    await user.click(page.getByRole("button", { name: "Deny" }));

    await waitFor(() => expect(leaveFor).toHaveBeenCalledWith(`${REDIRECT}?error=access_denied`));
    expect(sent.deny).toEqual([{ request }]);
  });

  it("denies, sending the browser back with access_denied", async () => {
    const sent = fakeConsent(consentOf([option()]));
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("button", { name: "Deny" }));

    await waitFor(() => expect(leaveFor).toHaveBeenCalledWith(`${REDIRECT}?error=access_denied`));
    expect(sent.deny).toEqual([{ request }]);
    expect(sent.approve).toEqual([]);
  });

  it("reports a refused approval and stays", async () => {
    fakeConsent(consentOf([option()]));
    server.use(
      http.post("/api/v1/oauth/consent/approve", () =>
        apiError(403, "identity_unavailable", "clients do not act as agents in this workspace"),
      ),
    );
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("radio", { name: "Scout, my agent in Design" }));
    await user.click(page.getByRole("button", { name: "Allow" }));

    expect(await page.findByRole("alert")).toHaveTextContent(
      "Clients do not act as agents in this workspace.",
    );
    expect(leaveFor).not.toHaveBeenCalled();
  });

  it("reports full access turned off since the page opened", async () => {
    fakeConsent(consentOf([option()]));
    server.use(
      http.post("/api/v1/oauth/consent/approve", () =>
        apiError(403, "access_unavailable", "full access is turned off on this server"),
      ),
    );
    const { user } = renderApp(consentPath);

    const page = await card();
    await user.click(page.getByRole("radio", { name: "Full access" }));
    await user.click(page.getByRole("button", { name: "Allow full access" }));

    expect(await page.findByRole("alert")).toHaveTextContent(
      "Full access is turned off on this server.",
    );
    expect(leaveFor).not.toHaveBeenCalled();
  });

  it("sends someone signed out to sign in, and back to the request", async () => {
    const session = fakeSession(ada, "correct horse battery");
    server.use(...session.handlers);
    fakeConsent(consentOf([option()]));
    const { user, router } = renderApp(consentPath);

    expect(await screen.findByRole("heading", { level: 1, name: "Sign in" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/login");
    await user.type(screen.getByLabelText("Email"), "ada@example.com");
    await user.type(screen.getByLabelText("Password"), "correct horse battery");
    await user.click(screen.getByRole("button", { name: "Sign in" }));

    expect(await card()).toBeTruthy();
    expect(router.state.location.pathname).toBe("/oauth/consent");
    expect(router.state.location.search).toMatchObject(request);
  });

  it("shows the problem the authorization endpoint found, to anyone, asking nothing", async () => {
    server.use(signedOut);
    const sent = fakeConsent(consentOf([option()]));
    renderApp("/oauth/consent?error=redirect_uri_mismatch");

    const page = await card("This connection request does not work");
    expect(
      page.getByText(
        "The request would go back to an address the app did not register, so it goes nowhere.",
      ),
    ).toBeInTheDocument();
    expect(sent.consent).toEqual([]);
  });

  it("shows the problem the server finds in the request", async () => {
    server.use(
      http.post("/api/v1/oauth/consent", () =>
        apiError(400, "pkce_required", "PKCE is required, with the S256 method"),
      ),
    );
    renderApp(consentPath);

    const page = await card("This connection request does not work");
    expect(
      page.getByText("The request lacks PKCE with the S256 method, which this server requires."),
    ).toBeInTheDocument();
  });
});
