import type {
  APIRequestContext,
  APIResponse,
  BrowserContext,
  Locator,
  Page,
  PlaywrightWorkerArgs,
} from "@playwright/test";
import { account, callApi, clientAddress, makeAccounts, PASSWORD, runOf } from "./accounts";
import { ADMIN, expect, signIn, test } from "./fixtures";
import { McpClient } from "./mcp-client";
import { allow, pkce, REDIRECT, type Tokens } from "./oauth-client";

test.skip(ADMIN === undefined, "needs the first admin that make e2e creates");

/**
 * The address the browsers and clients of the test in `slot` say they come from: each test
 * signs people in several times, so each takes a /64 of the spec's own.
 */
function addressOf(slot: number): Record<string, string> {
  return clientAddress(32, slot * 0x10 + test.info().repeatEachIndex);
}

test.use({ extraHTTPHeaders: clientAddress(32) });

type Workspace = { id: string; slug: string; name: string };
type Access = { level: string; all_workspaces: boolean; workspace_ids: string[] };

/** The things a test opens, closed however it ends. */
type Opened = { contexts: BrowserContext[]; requests: APIRequestContext[] };

/** Signs `email` in on `page` and answers the stack's origin. */
async function signInAt(page: Page, email: string): Promise<string> {
  await page.goto("/login");
  await signIn(page, email, PASSWORD);
  await expect(page.getByRole("complementary")).toBeVisible();
  return new URL(page.url()).origin;
}

/** Workspaces of these names, made by whoever is signed in on `page`. */
async function makeWorkspaces(page: Page, names: string[]): Promise<Workspace[]> {
  const made: Workspace[] = [];
  for (const name of names) {
    made.push(await callApi<Workspace>(page, "POST", "/api/v1/workspaces", { name }, 201));
  }
  return made;
}

/** A client of the stack's API, with `token` when given, from the spec's address. */
async function client(
  playwright: PlaywrightWorkerArgs["playwright"],
  origin: string,
  opened: Opened,
  address: Record<string, string>,
  token?: string,
): Promise<APIRequestContext> {
  const context = await playwright.request.newContext({
    baseURL: origin,
    extraHTTPHeaders: {
      ...address,
      ...(token === undefined ? {} : { Authorization: `Bearer ${token}` }),
    },
  });
  opened.requests.push(context);
  return context;
}

/**
 * Registers a client named `app`, has `email` allow it at the consent page with what `choose`
 * ticks, signing in there first, and exchanges the code for tokens for `resource`, the API's
 * unless given. Answers the client's id and its tokens.
 */
async function connect(
  http: APIRequestContext,
  consent: Page,
  app: string,
  choose: (card: Locator) => Promise<void>,
  email: string,
  options: { resource?: string; allowLabel?: string } = {},
): Promise<{ clientId: string; tokens: Tokens }> {
  const registered = await http.post("/api/v1/oauth/register", {
    data: { client_name: app, redirect_uris: [REDIRECT] },
  });
  expect(registered.status(), await registered.text()).toBe(201);
  const clientId = ((await registered.json()) as { client_id: string }).client_id;
  const { verifier, challenge } = pkce();
  const resource = options.resource === undefined ? {} : { resource: options.resource };
  const answer = await allow(
    consent,
    new URLSearchParams({
      response_type: "code",
      client_id: clientId,
      redirect_uri: REDIRECT,
      code_challenge: challenge,
      code_challenge_method: "S256",
      scope: "read write",
      state: "e2e-state",
      ...resource,
    }),
    app,
    choose,
    email,
    options.allowLabel,
  );
  const issued = await http.post("/api/v1/oauth/token", {
    form: {
      grant_type: "authorization_code",
      client_id: clientId,
      code: answer.searchParams.get("code") ?? "",
      redirect_uri: REDIRECT,
      code_verifier: verifier,
      ...resource,
    },
  });
  expect(issued.status(), await issued.text()).toBe(200);
  return { clientId, tokens: (await issued.json()) as Tokens };
}

/** The ids of the workspaces a token lists, in order. */
async function listed(asApp: APIRequestContext): Promise<string[]> {
  const response = await asApp.get("/api/v1/workspaces");
  expect(response.status()).toBe(200);
  const { workspaces } = (await response.json()) as { workspaces: Workspace[] };
  return workspaces.map((workspace) => workspace.id);
}

async function closeAll({ contexts, requests }: Opened) {
  await Promise.all(requests.map((request) => request.dispose()));
  await Promise.all(contexts.map((context) => context.close()));
}

test("a client given workspace access to two of three workspaces reaches those alone, and loses one at once when narrowed", async ({
  page: ownerPage,
  browser,
  playwright,
}) => {
  test.setTimeout(120_000);
  const run = runOf();
  const owner = account("chooser", run);
  const address = addressOf(0);
  await ownerPage.setExtraHTTPHeaders(address);
  const app = `E2E several ${run}`;
  const opened: Opened = { contexts: [], requests: [] };
  try {
    const adminContext = await browser.newContext({ extraHTTPHeaders: address });
    const consentContext = await browser.newContext({ extraHTTPHeaders: address });
    opened.contexts.push(adminContext, consentContext);
    await makeAccounts(await adminContext.newPage(), [owner]);
    const origin = await signInAt(ownerPage, owner.email);
    const [alpha, beta, gamma] = await makeWorkspaces(
      ownerPage,
      ["Alpha", "Beta", "Gamma"].map((name) => `${name} ${run}`),
    );
    if (alpha === undefined || beta === undefined || gamma === undefined) {
      throw new Error("three workspaces");
    }

    // The owner gives the client workspace access to Alpha, ticked to start with as the first
    // by name, and Beta.
    const http = await client(playwright, origin, opened, address);
    const { clientId, tokens } = await connect(
      http,
      await consentContext.newPage(),
      app,
      async (card) => {
        await expect(card.getByRole("radio", { name: `Me, ${owner.name}` })).toBeChecked();
        await expect(card.getByRole("radio", { name: "Workspace access" })).toBeChecked();
        await expect(card.getByRole("radio", { name: "Full access" })).not.toBeChecked();
        await expect(card.getByRole("checkbox", { name: alpha.name, exact: true })).toBeChecked();
        await expect(
          card.getByRole("checkbox", { name: gamma.name, exact: true }),
        ).not.toBeChecked();
        await card.getByRole("checkbox", { name: beta.name, exact: true }).click();
      },
      owner.email,
    );
    expect(tokens.scope).toBe("read write");

    // Its token reads in both, and the third answers as one that is not there.
    const asApp = await client(playwright, origin, opened, address, tokens.access_token);
    const teamspaces = (workspace: Workspace): Promise<APIResponse> =>
      asApp.get(`/api/v1/workspaces/${workspace.id}/teamspaces`);
    expect((await teamspaces(alpha)).status()).toBe(200);
    expect((await teamspaces(beta)).status()).toBe(200);
    const missing = await teamspaces(gamma);
    expect(missing.status()).toBe(404);
    const random = await asApp.get(
      "/api/v1/workspaces/0193a5b2-0000-7000-8000-0000000000ff/teamspaces",
    );
    expect(await missing.json()).toEqual(await random.json());
    expect(await listed(asApp)).toEqual([alpha.id, beta.id]);
    const whoami = (await (await asApp.get("/api/v1/whoami")).json()) as {
      workspace: unknown;
      access: Access;
    };
    expect(whoami.workspace ?? null).toBeNull();
    expect(whoami.access.level).toBe("workspaces");
    expect(whoami.access.all_workspaces).toBe(false);
    expect([...whoami.access.workspace_ids].sort()).toEqual([alpha.id, beta.id].sort());
    expect((await asApp.get("/api/v1/account/me")).status()).toBe(403);

    // The owner narrows it to Alpha under Connected apps, and the same token loses Beta at once.
    await ownerPage.goto("/account/apps");
    const card = ownerPage.getByRole("listitem", { name: app });
    await expect(card).toContainText(`${alpha.name}, ${beta.name}`);
    await card.getByRole("button", { name: /^Change access of/ }).click();
    const dialog = ownerPage.getByRole("dialog", { name: `Change what ${app} may do` });
    await expect(
      dialog.getByText("To give it more, connect it again from the app", { exact: false }),
    ).toBeVisible();
    await expect(dialog.getByRole("checkbox", { name: gamma.name, exact: true })).toHaveCount(0);
    await dialog.getByRole("checkbox", { name: beta.name, exact: true }).click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(ownerPage.getByText(`Changed what ${app} may do.`)).toBeVisible();
    await expect(card).not.toContainText(beta.name);
    expect((await teamspaces(beta)).status()).toBe(404);
    expect((await teamspaces(alpha)).status()).toBe(200);

    // A refresh keeps to Alpha.
    const refreshed = await http.post("/api/v1/oauth/token", {
      form: {
        grant_type: "refresh_token",
        client_id: clientId,
        refresh_token: tokens.refresh_token,
      },
    });
    expect(refreshed.status(), await refreshed.text()).toBe(200);
    const fresh = (await refreshed.json()) as Tokens;
    const asAppAgain = await client(playwright, origin, opened, address, fresh.access_token);
    expect(await listed(asAppAgain)).toEqual([alpha.id]);
    expect((await asAppAgain.get(`/api/v1/workspaces/${beta.id}/teamspaces`)).status()).toBe(404);
  } finally {
    await closeAll(opened);
  }
});

test("a client given every workspace reaches one made after it was connected, and not the account", async ({
  page: ownerPage,
  browser,
  playwright,
}) => {
  test.setTimeout(120_000);
  const run = runOf();
  const owner = account("allower", run);
  const address = addressOf(1);
  await ownerPage.setExtraHTTPHeaders(address);
  const app = `E2E all ${run}`;
  const opened: Opened = { contexts: [], requests: [] };
  try {
    const adminContext = await browser.newContext({ extraHTTPHeaders: address });
    const consentContext = await browser.newContext({ extraHTTPHeaders: address });
    opened.contexts.push(adminContext, consentContext);
    await makeAccounts(await adminContext.newPage(), [owner]);
    const origin = await signInAt(ownerPage, owner.email);
    const [first] = await makeWorkspaces(ownerPage, [`First ${run}`]);
    if (first === undefined) {
      throw new Error("a workspace");
    }

    const http = await client(playwright, origin, opened, address);
    const { tokens } = await connect(
      http,
      await consentContext.newPage(),
      app,
      async (card) => {
        const all = card.getByRole("checkbox", { name: "All my workspaces, now and later" });
        await all.click();
        await expect(all).toBeChecked();
        await expect(card.getByRole("checkbox", { name: first.name, exact: true })).toBeDisabled();
      },
      owner.email,
    );

    const asApp = await client(playwright, origin, opened, address, tokens.access_token);
    expect((await asApp.get(`/api/v1/workspaces/${first.id}/teamspaces`)).status()).toBe(200);
    const [later] = await makeWorkspaces(ownerPage, [`Later ${run}`]);
    if (later === undefined) {
      throw new Error("a workspace");
    }
    expect((await asApp.get(`/api/v1/workspaces/${later.id}/teamspaces`)).status()).toBe(200);
    expect(await listed(asApp)).toEqual([first.id, later.id]);
    const accountRoute = await asApp.get("/api/v1/account/me");
    expect(accountRoute.status()).toBe(403);
    expect(((await accountRoute.json()) as { error: { code: string } }).error.code).toBe(
      "token_bound",
    );
    const made = await asApp.post("/api/v1/workspaces", { data: { name: `Refused ${run}` } });
    expect(made.status()).toBe(403);

    await ownerPage.goto("/account/apps");
    const card = ownerPage.getByRole("listitem", { name: app });
    await expect(card.getByText("All workspaces", { exact: true })).toBeVisible();
  } finally {
    await closeAll(opened);
  }
});

test("an MCP client with full access lists workspaces and makes one, but never changes the password", async ({
  page: ownerPage,
  browser,
  playwright,
}) => {
  test.setTimeout(120_000);
  const run = runOf();
  const owner = account("trusting", run);
  const address = addressOf(2);
  await ownerPage.setExtraHTTPHeaders(address);
  const app = `E2E full ${run}`;
  const opened: Opened = { contexts: [], requests: [] };
  try {
    const adminContext = await browser.newContext({ extraHTTPHeaders: address });
    const consentContext = await browser.newContext({ extraHTTPHeaders: address });
    opened.contexts.push(adminContext, consentContext);
    await makeAccounts(await adminContext.newPage(), [owner]);
    const origin = await signInAt(ownerPage, owner.email);
    const [home] = await makeWorkspaces(ownerPage, [`Home ${run}`]);
    if (home === undefined) {
      throw new Error("a workspace");
    }

    const http = await client(playwright, origin, opened, address);
    const { tokens } = await connect(
      http,
      await consentContext.newPage(),
      app,
      async (card) => {
        await expect(card.getByText("Full access is the powerful choice")).toHaveCount(0);
        await card.getByRole("radio", { name: "Full access" }).check();
        await expect(card.getByText("Full access is the powerful choice")).toBeVisible();
        await expect(
          card.getByText("Full access cannot change your password or email", { exact: false }),
        ).toBeVisible();
      },
      owner.email,
      { resource: `${origin}/mcp`, allowLabel: "Allow full access" },
    );

    const mcp = new McpClient(http, tokens.access_token);
    const opening = await mcp.initialize();
    expect(String(opening["instructions"])).toContain("create_workspace");
    const { tools } = (await mcp.send("tools/list", {})) as { tools: { name: string }[] };
    expect(tools.map((tool) => tool.name).slice(0, 3)).toEqual([
      "whoami",
      "list_workspaces",
      "create_workspace",
    ]);
    const before = await mcp.tool<{ workspaces: Workspace[] }>("list_workspaces", {});
    expect(before.workspaces.map((workspace) => workspace.id)).toEqual([home.id]);
    const made = await mcp.tool<Workspace>("create_workspace", { name: `Made by MCP ${run}` });
    expect(made.name).toBe(`Made by MCP ${run}`);
    const after = await mcp.tool<{ workspaces: Workspace[] }>("list_workspaces", {});
    expect(after.workspaces.map((workspace) => workspace.id)).toContain(made.id);

    // The same token is refused what stays at a browser.
    const asApp = await client(playwright, origin, opened, address, tokens.access_token);
    const password = await asApp.post("/api/v1/account/password", {
      data: { current_password: PASSWORD, new_password: "another passphrase long enough" },
    });
    expect(password.status()).toBe(403);
    expect((await asApp.get("/api/v1/account/sessions")).status()).toBe(403);
    expect((await asApp.get("/api/v1/account/me")).status()).toBe(200);

    // The app shows as the powerful one, and the password is as it was.
    await ownerPage.goto("/account/apps");
    const card = ownerPage.getByRole("listitem", { name: app });
    await expect(card.getByText("Full access", { exact: true })).toBeVisible();
    const again = await browser.newContext({ extraHTTPHeaders: address });
    opened.contexts.push(again);
    await signInAt(await again.newPage(), owner.email);
  } finally {
    await closeAll(opened);
  }
});

test("on a phone, the consent page keeps Allow and Deny within reach of a long list of workspaces", async ({
  page: ownerPage,
  browser,
  playwright,
}) => {
  test.setTimeout(120_000);
  const run = runOf();
  const owner = account("busy", run);
  const address = addressOf(3);
  await ownerPage.setExtraHTTPHeaders(address);
  const app = `E2E phone ${run}`;
  const opened: Opened = { contexts: [], requests: [] };
  try {
    const adminContext = await browser.newContext({ extraHTTPHeaders: address });
    const phone = await browser.newContext({
      extraHTTPHeaders: address,
      viewport: { width: 375, height: 667 },
      isMobile: true,
      hasTouch: true,
    });
    opened.contexts.push(adminContext, phone);
    await makeAccounts(await adminContext.newPage(), [owner]);
    const origin = await signInAt(ownerPage, owner.email);
    const names = Array.from({ length: 12 }, (_, index) => `Team ${index + 10} ${run}`);
    await makeWorkspaces(ownerPage, names);

    const http = await client(playwright, origin, opened, address);
    const registered = await http.post("/api/v1/oauth/register", {
      data: { client_name: app, redirect_uris: [REDIRECT] },
    });
    expect(registered.status()).toBe(201);
    const clientId = ((await registered.json()) as { client_id: string }).client_id;
    const consent = await phone.newPage();
    const back = new Promise<URL>((resolve) => {
      void consent.route(`${REDIRECT}**`, async (route) => {
        resolve(new URL(route.request().url()));
        await route.fulfill({ status: 200, contentType: "text/plain", body: "denied" });
      });
    });
    await consent.goto(
      `/api/v1/oauth/authorize?${new URLSearchParams({
        response_type: "code",
        client_id: clientId,
        redirect_uri: REDIRECT,
        code_challenge: pkce().challenge,
        code_challenge_method: "S256",
        scope: "read write",
        state: "e2e-state",
      }).toString()}`,
    );
    await signIn(consent, owner.email, PASSWORD);
    const card = consent.getByRole("region", { name: `Connect ${app}?` });
    await expect(card).toBeVisible();

    // The list scrolls inside the card, and the page never scrolls sideways.
    const last = card.getByRole("checkbox", { name: names.at(-1) ?? "", exact: true });
    const list = last.locator("xpath=ancestor::div[contains(@class, 'overflow-y-auto')][1]");
    const sizes = await list.evaluate((element) => ({
      scroll: element.scrollHeight,
      client: element.clientHeight,
    }));
    expect(sizes.scroll).toBeGreaterThan(sizes.client);
    const width = await consent.evaluate(() => ({
      scroll: document.documentElement.scrollWidth,
      client: document.documentElement.clientWidth,
    }));
    expect(width.scroll).toBeLessThanOrEqual(width.client);

    for (const name of ["Allow", "Deny"]) {
      const button = card.getByRole("button", { name, exact: true });
      await button.scrollIntoViewIfNeeded();
      await expect(button).toBeInViewport();
      const box = await button.boundingBox();
      expect(box?.height ?? 0).toBeGreaterThanOrEqual(36);
    }
    await last.scrollIntoViewIfNeeded();
    await last.tap();
    await expect(last).toBeChecked();
    await card.getByRole("button", { name: "Deny", exact: true }).tap();
    expect((await back).searchParams.get("error")).toBe("access_denied");
  } finally {
    await closeAll(opened);
  }
});
