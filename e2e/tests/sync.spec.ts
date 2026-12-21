import { account, clientAddress, makeAccounts, PASSWORD, runOf } from "./accounts";
import { ADMIN, type ApiErrorBody, expect, signIn, test } from "./fixtures";

test.use({
  extraHTTPHeaders: async ({}, use, testInfo) => use(clientAddress(24, testInfo.repeatEachIndex)),
});

/** A page id no page has. */
const NO_PAGE = "0193a5b2-0000-7000-8000-0000000000a1";

/** The version of the blocks the web app's editor knows: its `EDITOR_SCHEMA`. */
const EDITOR_SCHEMA = 1;

test("Caddy passes /ws on to the server, which wants a session first", async ({ request }) => {
  const response = await request.get(`/ws/pages/${NO_PAGE}`);

  expect(response.status()).toBe(401);
  expect(response.headers()["content-type"]).toContain("application/json");
  const body = (await response.json()) as ApiErrorBody;
  expect(body.error.code).toBe("unauthenticated");
});

test("a page's document opens over a WebSocket through Caddy, within the app's policy", async ({
  page,
  browser,
}) => {
  test.skip(ADMIN === undefined, "needs the first admin that make e2e creates");
  // An account of the run's own, as a workspace of the first admin's would follow them into
  // every other spec.
  const run = runOf();
  const writer = account("syncer", run);
  const adminContext = await browser.newContext();
  try {
    await makeAccounts(await adminContext.newPage(), [writer]);
  } finally {
    await adminContext.close();
  }
  await page.goto("/login");
  await signIn(page, writer.email, PASSWORD);
  await expect(page.getByRole("complementary")).toBeVisible();
  const origin = new URL(page.url()).origin;
  const headers = { Origin: origin };

  const workspace = await page.request.post("/api/v1/workspaces", {
    headers,
    data: { name: `Sync ${run}` },
  });
  expect(workspace.status()).toBe(201);
  const { id: workspaceId } = (await workspace.json()) as { id: string };
  const teamspaces = await page.request.get(`/api/v1/workspaces/${workspaceId}/teamspaces`);
  const { teamspaces: list } = (await teamspaces.json()) as {
    teamspaces: { id: string }[];
  };
  const created = await page.request.post(`/api/v1/workspaces/${workspaceId}/pages`, {
    headers,
    data: { teamspace_id: list[0]?.id, title: "Notes" },
  });
  expect(created.status()).toBe(201);
  const { id: pageId } = (await created.json()) as { id: string };

  // The browser opens it as the web app's y-websocket does, with the session cookie and the
  // version of its editor, and the server starts the sync: its first message is sync step 1,
  // tagged 0 and 0. Without the version, as an editor older than the server's, it is closed
  // with 4426 instead, before anything of the document.
  const opened = (path: string) =>
    page.evaluate(async (path) => {
      const url = `${location.origin.replace(/^http/, "ws")}${path}`;
      const socket = new WebSocket(url);
      socket.binaryType = "arraybuffer";
      return new Promise<number[] | number>((resolve) => {
        socket.addEventListener("message", (event) => {
          resolve(Array.from(new Uint8Array(event.data as ArrayBuffer).slice(0, 2)));
          socket.close();
        });
        socket.addEventListener("close", (event) => resolve(event.code));
      });
    }, path);
  expect(await opened(`/ws/pages/${pageId}?schema=${EDITOR_SCHEMA}`)).toEqual([0, 0]);
  expect(await opened(`/ws/pages/${pageId}`)).toBe(4426);
});
