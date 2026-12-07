import type { BrowserContext, Locator, Page } from "@playwright/test";
import { account, callApi, clientAddress, makeAccounts, PASSWORD } from "./accounts";
import { ADMIN, expect, signIn, test } from "./fixtures";

test.skip(ADMIN === undefined, "needs the first admin that make e2e creates");

test.use({ extraHTTPHeaders: clientAddress(33) });

type Workspace = { id: string; slug: string };
type Teamspace = { id: string; access: string };

/** The editable content of the page's editor: its own textbox, before the fields blocks draw. */
function content(page: Page) {
  return page.getByRole("region", { name: "Page content" }).getByRole("textbox").first();
}

/** Waits until the page is in sync with the server, and so takes typing. */
async function live(page: Page) {
  await expect(page.locator("output").filter({ hasText: "Connected" })).toBeVisible();
  await expect(content(page)).toHaveAttribute("contenteditable", "true");
}

/** Picks an item of the slash menu by typing its name after `/`. */
async function slash(page: Page, typed: string, item: RegExp) {
  await page.keyboard.type(`/${typed}`);
  await page.getByRole("option", { name: item }).click();
}

/** Opens a callout's menu from its icon, and picks an item of it. */
async function fromCalloutMenu(page: Page, callout: Locator, kind: string, item: string) {
  await expect(page.getByRole("menu")).toHaveCount(0);
  await callout.getByRole("button", { name: `Callout: ${kind}` }).click();
  await page.getByRole("menuitemradio", { name: item }).click();
}

test("a callout, a highlight and an embedded page, made in the editor, are the page's markdown", async ({
  page,
  browser,
}) => {
  test.setTimeout(90_000);
  const run = String(Date.now());
  const writer = account("callouts", run);
  const contexts: BrowserContext[] = [];
  try {
    const adminContext = await browser.newContext();
    contexts.push(adminContext);
    await makeAccounts(await adminContext.newPage(), [writer]);

    await page.goto("/login");
    await signIn(page, writer.email, PASSWORD);
    await expect(page.getByRole("complementary")).toBeVisible();
    const workspace = await callApi<Workspace>(
      page,
      "POST",
      "/api/v1/workspaces",
      { name: `Callouts ${run}` },
      201,
    );
    const answer = await page.request.get(`/api/v1/workspaces/${workspace.id}/teamspaces`);
    const { teamspaces } = (await answer.json()) as { teamspaces: Teamspace[] };
    const general = teamspaces.find((teamspace) => teamspace.access === "default");
    const roadmap = await callApi<{ id: string }>(
      page,
      "POST",
      `/api/v1/workspaces/${workspace.id}/pages`,
      { teamspace_id: general?.id, title: "Roadmap", markdown: "Where we are going this year." },
      201,
    );
    const host = await callApi<{ id: string }>(
      page,
      "POST",
      `/api/v1/workspaces/${workspace.id}/pages`,
      { teamspace_id: general?.id, title: "Notes" },
      201,
    );
    await page.goto(`/w/${workspace.slug}/p/${host.id}`);
    await live(page);

    // "/callout" puts a note in, its text typed at once; part of it gets highlighted.
    await content(page).click();
    await slash(page, "callout", /^Callout/);
    const body = page.getByRole("region", { name: "Page content" });
    const callout = body.locator(".callout");
    await expect(callout).toHaveAttribute("data-callout", "note");
    await page.keyboard.type("Remember the demo");
    for (let i = 0; i < "demo".length; i += 1) {
      await page.keyboard.press("Shift+ArrowLeft");
    }
    await page.getByRole("button", { name: "Highlight" }).click();
    await expect(callout.locator('[data-style-type="backgroundColor"]')).toHaveText("demo");

    // Its menu makes it a warning, then one that starts folded: its text hides, and shows again.
    await fromCalloutMenu(page, callout, "Note", "Warning");
    await expect(callout).toHaveAttribute("data-callout", "warning");
    await fromCalloutMenu(page, callout, "Warning", "Folds, closed at first");
    await expect(callout.getByText("Remember the")).toBeHidden();
    await callout.getByRole("button", { name: "Show the callout's content" }).click();
    await expect(callout.getByText("Remember the")).toBeVisible();
    const title = callout.getByRole("textbox", { name: "Callout title" });
    await expect(title).toHaveAttribute("placeholder", "Warning");
    await title.fill("Mind the gap");
    await title.press("Enter");

    // After it, "/embedded" picks a page to show here as a card.
    await callout.getByText("Remember the").click();
    await page.keyboard.press("End");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await slash(page, "embedded", /^Embedded page/);
    await body.getByRole("textbox", { name: "Find a page to embed" }).fill("Road");
    await body.getByRole("button", { name: "Roadmap" }).click();
    const card = body.getByRole("link", { name: "Embedded page: Roadmap" });
    await expect(card).toContainText("Where we are going this year.");

    // The server keeps all of it, in markdown as Obsidian writes it.
    await expect
      .poll(async () => {
        const read = await page.request.get(`/api/v1/pages/${host.id}/markdown`);
        const { markdown } = (await read.json()) as { markdown: string };
        return markdown.replace(/^[ \t]*(> )?<!-- block .* -->\n/gm, "");
      })
      .toContain(
        `> [!warning]- Mind the gap\n> Remember the ==demo==\n\n![[Roadmap]]{page:${roadmap.id}}\n`,
      );

    // The card opens the page it shows.
    await card.click();
    await expect(page.getByRole("textbox", { name: "Page title" })).toHaveValue("Roadmap");
  } finally {
    for (const context of contexts) {
      await context.close();
    }
  }
});
