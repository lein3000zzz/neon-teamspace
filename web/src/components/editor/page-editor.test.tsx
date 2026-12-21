import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { http } from "msw";
import { Awareness, encodeAwarenessUpdate } from "y-protocols/awareness";
import * as Y from "yjs";
import { beforeAll, describe, expect, it, vi } from "vitest";
import { reloadPage } from "@/lib/reload";
import { fakeComments } from "@/test/comments";
import { databasePages, DB, fakeDatabase, fakeFeed } from "@/test/databases";
import { renderApp } from "@/test/render-app";
import { fakePages, page, PAGE_IDS, samplePages } from "@/test/pages";
import { server, syncLink } from "@/test/server";
import { authMessage, awarenessMessage, fakeSync } from "@/test/sync";
import { fakeWorkspaces, people, TEAMSPACE_IDS } from "@/test/workspaces";
import { afterClose, FRAGMENT, syncServer } from "./connection";
import { collaborator } from "./cursor";
import { EDITOR_SCHEMA } from "./custom-blocks";
import blockNoteTables from "../../../../crates/blocks/tests/fixtures/blocknote/tables.yjs?inline";
import neonBlocksTables from "../../../../crates/blocks/tests/fixtures/rust-out/tables.yjs?inline";

vi.mock("@/lib/reload", () => ({ reloadPage: vi.fn<() => void>() }));

const PATH = `/w/design/p/${PAGE_IDS.roadmap}`;
/** A database no database is: deleted, or never shared with the user. */
const NO_DATABASE = "0193a5b2-0000-7000-8000-0000000000d9";

/** The connection's state, as the page says it. */
async function indicator(text: string, timeout = 1000) {
  return screen.findByText(text, { selector: "output" }, { timeout });
}

/**
 * The page's content, once the editor is up: the one element in it without a name of its
 * own, a textbox while it takes input and a document while it does not.
 */
async function content() {
  const region = within(await screen.findByRole("region", { name: "Page content" }));
  return waitFor(() => {
    const [field, ...others] = [
      ...region.queryAllByRole("textbox", { name: "" }),
      ...region.queryAllByRole("document", { name: "" }),
    ];
    expect(others).toHaveLength(0);
    if (field === undefined) {
      throw new Error("the editor is not up yet");
    }
    return field;
  });
}

describe("the live editor", () => {
  // The page loads the editor on demand; loaded once here, so no test waits on it.
  beforeAll(async () => {
    await import("./page-editor");
  });

  it("connects to the page's document on this origin, and edits once it is in sync", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    renderApp(PATH);

    expect(await indicator("Connected")).toBeInTheDocument();
    // It names the blocks this editor knows, for the server to turn away an older one.
    expect(sync.urls).toEqual([
      `ws://localhost:3000/ws/pages/${PAGE_IDS.roadmap}?comments=true&schema=${EDITOR_SCHEMA}`,
    ]);
    await waitFor(async () => expect(await content()).toHaveAttribute("contenteditable", "true"));
  });

  it("undoes what was typed once the page came, as it turned editable", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [paragraph("block-1", "Kick-off on Monday")]);
    const { user } = renderApp(PATH);
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    await waitFor(() => expect(editor).toHaveTextContent("Kick-off on Monday"));

    await user.click(editor);
    await user.keyboard("Agenda and ");
    expect(editor).toHaveTextContent("Agenda and");
    await user.keyboard("{Control>}z{/Control}");
    expect(editor).toHaveTextContent("Kick-off on Monday");
    expect(editor).not.toHaveTextContent("Agenda and");
  });

  it("opens the emoji menu for a name after a colon that starts a word, not in a time", async () => {
    fakeWorkspaces();
    fakePages();
    fakeSync();
    const { user } = renderApp(PATH);
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    // What `:` opens marks the colon in the text, as soon as it is typed.
    const opened = () => editor.querySelector(".bn-suggestion-decorator");

    await user.click(editor);
    await user.keyboard("Meet at 15:");
    expect(opened()).toBeNull();
    await user.keyboard("00, see https:");
    expect(opened()).toBeNull();

    // At a word's start it opens, and closes once what follows is no letter.
    await user.keyboard(" :");
    expect(opened()).toHaveTextContent(":");
    await user.keyboard("0");
    await waitFor(() => expect(opened()).toBeNull());

    await user.keyboard(" :ro");
    expect(opened()).toHaveTextContent(":");
  });

  it("takes no input before the document came from the server", async () => {
    fakeWorkspaces();
    fakePages();
    fakeSync({ answers: false });
    renderApp(PATH);

    expect(await indicator("Connecting")).toBeInTheDocument();
    expect(await content()).toHaveAttribute("contenteditable", "false");
  });

  it("shows what the server holds, and what others change as they change it", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [paragraph("block-1", "Kick-off on Monday")]);
    renderApp(PATH);

    await waitFor(async () => expect(await content()).toHaveTextContent("Kick-off on Monday"));
    blocks.insert(1, [paragraph("block-2", "Retro on Friday")]);
    await waitFor(async () => expect(await content()).toHaveTextContent("Retro on Friday"));
  });

  it("shows a database block's database in the page, in its views", async () => {
    fakeWorkspaces();
    fakePages();
    fakeDatabase();
    fakeFeed();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [database("block-1", DB.tasks), database("block-2", NO_DATABASE)]);
    renderApp(PATH);

    const region = within(await screen.findByRole("region", { name: "Page content" }));
    const embedded = within(await region.findByRole("region", { name: "Database Tasks" }));
    expect(await embedded.findByRole("tab", { name: "Table", selected: true })).toBeInTheDocument();
    expect(await embedded.findByRole("rowheader", { name: /Write docs/ })).toBeInTheDocument();
    expect(region.getByRole("textbox", { name: "Database title" })).toHaveValue("Tasks");
    // A database the user may not see, or that is gone, says so where it was.
    expect(await region.findByText("This database is not available here.")).toBeInTheDocument();
  });

  it("keeps the view picked in an embedded database in its block", async () => {
    fakeWorkspaces();
    fakePages();
    fakeDatabase();
    fakeFeed();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [database("block-1", DB.tasks)]);
    const { user } = renderApp(PATH);

    const embedded = within(await screen.findByRole("region", { name: "Database Tasks" }));
    await waitFor(async () => expect(await content()).toHaveAttribute("contenteditable", "true"));
    await user.click(await embedded.findByRole("tab", { name: "Board" }));

    expect(await embedded.findByRole("region", { name: "In progress" })).toBeInTheDocument();
    await waitFor(() => expect(blockAttribute(blocks, 0, "viewId")).toBe(DB.board));
  });

  it("names an embedded database as its title is typed, in the sidebar too, and saves it", async () => {
    fakeWorkspaces();
    const pages = fakePages({ pages: databasePages(samplePages()) });
    fakeDatabase();
    fakeFeed();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [database("block-1", DB.tasks)]);
    const { user } = renderApp(PATH);

    const sidebar = within(await screen.findByRole("complementary"));
    expect(await sidebar.findByRole("link", { name: "Tasks" })).toBeInTheDocument();
    const title = await screen.findByRole("textbox", { name: "Database title" });
    await user.clear(title);
    await user.type(title, "Sprint tasks");

    expect(sidebar.getByRole("link", { name: "Sprint tasks" })).toBeInTheDocument();
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(pages.changes.at(-1)).toEqual({
        method: "PATCH",
        path: `/api/v1/pages/${DB.tasks}`,
        body: { title: "Sprint tasks" },
      }),
    );
    expect(sidebar.getByRole("link", { name: "Sprint tasks" })).toBeInTheDocument();
  });

  it("makes a database for a block that names none, inside the page", async () => {
    fakeWorkspaces();
    fakePages();
    const db = fakeDatabase();
    fakeFeed();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [database("block-1", "")]);
    const { user } = renderApp(PATH);

    const region = within(await screen.findByRole("region", { name: "Page content" }));
    expect(await region.findByText("No database chosen yet.")).toBeInTheDocument();
    await waitFor(async () => expect(await content()).toHaveAttribute("contenteditable", "true"));
    await user.click(region.getByRole("button", { name: "Make a database here" }));

    expect(await region.findByRole("region", { name: "Database Untitled" })).toBeInTheDocument();
    expect(db.changes).toEqual([
      {
        method: "POST",
        path: "/api/v1/workspaces/0193a5b2-0000-7000-8000-00000000a001/databases",
        body: { parent_id: PAGE_IDS.roadmap, inline: true },
      },
    ]);
    await waitFor(() =>
      expect(blockAttribute(blocks, 0, "databaseId")).toBe(db.created[0]?.page.id),
    );
  });

  it("draws a callout in its kind, folds it, and changes its kind, fold and title", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [
      callout("block-1", { kind: "tip", title: "", fold: "closed" }, "Hidden text"),
    ]);
    const { user } = renderApp(PATH);
    await waitFor(async () => expect(await content()).toHaveAttribute("contenteditable", "true"));

    const region = within(await screen.findByRole("region", { name: "Page content" }));
    await waitFor(() => expect(region.getByText("Hidden text")).toBeInTheDocument());
    const box = () => region.getByText("Hidden text").closest(".callout");
    // With no title, it shows its kind's name; folded closed, it hides its content.
    expect(region.getByRole("textbox", { name: "Callout title" })).toHaveAttribute(
      "placeholder",
      "Tip",
    );
    expect(box()).toHaveAttribute("data-callout", "tip");
    expect(box()).not.toHaveAttribute("data-open");
    await user.click(region.getByRole("button", { name: "Show the callout's content" }));
    expect(box()).toHaveAttribute("data-open");
    await user.click(region.getByRole("button", { name: "Hide the callout's content" }));
    expect(box()).not.toHaveAttribute("data-open");

    await user.click(region.getByRole("button", { name: "Callout: Tip" }));
    await user.click(await screen.findByRole("menuitemradio", { name: "Warning" }));
    await waitFor(() => expect(blockAttribute(blocks, 0, "kind")).toBe("warning"));
    await user.click(region.getByRole("button", { name: "Callout: Warning" }));
    await user.click(await screen.findByRole("menuitemradio", { name: "Always open" }));
    await waitFor(() => expect(blockAttribute(blocks, 0, "fold")).toBe("none"));
    expect(box()).toHaveAttribute("data-open");
    expect(region.queryByRole("button", { name: /callout's content/ })).toBeNull();

    const title = region.getByRole("textbox", { name: "Callout title" });
    await user.type(title, "Mind the gap{Enter}");
    await waitFor(() => expect(blockAttribute(blocks, 0, "title")).toBe("Mind the gap"));
    await user.type(title, " too{Escape}");
    expect(title).toHaveValue("Mind the gap");
    expect(blockAttribute(blocks, 0, "title")).toBe("Mind the gap");
  });

  it("draws a callout of a kind or fold it does not know as Obsidian reads it", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [
      callout("block-1", { kind: "bogus", title: "", fold: "sideways" }, "Unknown"),
      callout("block-2", { kind: "TLDR", title: "", fold: "closed" }, "Another name"),
      callout("block-3", { kind: "constructor", title: "", fold: "none" }, "Not a kind"),
    ]);
    renderApp(PATH);
    const region = within(await screen.findByRole("region", { name: "Page content" }));
    await waitFor(() => expect(region.getByText("Unknown")).toBeInTheDocument());

    const box = (text: string) => region.getByText(text).closest(".callout");
    expect(box("Unknown")).toHaveAttribute("data-callout", "note");
    expect(box("Unknown")).toHaveAttribute("data-fold", "none");
    expect(box("Unknown")).toHaveAttribute("data-open");
    expect(box("Not a kind")).toHaveAttribute("data-callout", "note");
    expect(box("Another name")).toHaveAttribute("data-callout", "abstract");
    expect(region.getAllByRole("button", { name: "Callout: Note" })).toHaveLength(2);
    expect(region.getByRole("button", { name: "Callout: Abstract" })).toBeInTheDocument();
  });

  it("puts a callout and an embedded page in from the slash menu", async () => {
    // The slash menu keeps where its trigger is as a DOMRect's JSON, which jsdom's lack.
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(() => new DOMRect());
    fakeWorkspaces();
    fakePages();
    fakeComments({ pages: samplePages().filter((each) => each.id === PAGE_IDS.q1) });
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [paragraph("block-1", "")]);
    const { user } = renderApp(PATH);
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));

    await user.click(editor);
    // The menu's first item is the one picked: what was typed matches it alone.
    await user.keyboard("/callout");
    await waitFor(() =>
      expect(document.querySelector("[role='option'][aria-selected='true']")).toHaveTextContent(
        "Callout",
      ),
    );
    await user.keyboard("{Enter}");
    await waitFor(() => expect(blockType(blocks, 0)).toBe("callout"));
    expect(blockAttribute(blocks, 0, "kind")).toBe("note");

    // Enter in its text starts a block inside it; Enter in that empty block leaves it.
    await user.keyboard("Inside{Enter}");
    await waitFor(() => expect(childCount(blocks, 0)).toBe(1));
    await user.keyboard("{Enter}/embedded");
    await waitFor(() =>
      expect(document.querySelector("[role='option'][aria-selected='true']")).toHaveTextContent(
        "Embedded page",
      ),
    );
    await user.keyboard("{Enter}");
    const search = await screen.findByRole("textbox", { name: "Find a page to embed" });
    await user.type(search, "Q1");
    await user.click(await screen.findByRole("button", { name: "Q1" }));
    await waitFor(() => expect(blockType(blocks, 1)).toBe("embed"));
    expect(blockAttribute(blocks, 1, "pageId")).toBe(PAGE_IDS.q1);
    expect(await screen.findByRole("link", { name: "Embedded page: Q1" })).toBeInTheDocument();
  });

  it("shows an embedded page as a card that opens it, and No access for one the user may not see", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [
      embed("block-1", PAGE_IDS.q1, "An old title"),
      embed("block-2", "0193a5b2-0000-7000-8000-0000000000e9", "Somebody's secret"),
    ]);
    const { user, router } = renderApp(PATH);

    const card = await screen.findByRole("link", { name: "Embedded page: Q1" });
    expect(await within(card).findByText("The Q1 page.")).toBeInTheDocument();
    expect(await screen.findByText("No access")).toBeInTheDocument();
    expect(screen.queryByText("Somebody's secret")).toBeNull();
    await user.click(card);
    await waitFor(() => expect(router.state.location.pathname).toBe(`/w/design/p/${PAGE_IDS.q1}`));
  });

  it("says when the connection dropped, and when it is back", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    renderApp(PATH);
    await indicator("Connected");

    // A close the server means as passing: tried again at once.
    sync.close(4500, "restarting");
    expect(await indicator("Reconnecting")).toBeInTheDocument();
    expect(await indicator("Connected")).toBeInTheDocument();
  });

  it("tries again after a pause when the server says the client fell behind, keeping what was typed", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const { user } = renderApp(PATH);
    await indicator("Connected");
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));

    sync.close(4408, "the connection fell too far behind");
    expect(await indicator("Reconnecting")).toBeInTheDocument();
    // Still editable: what is typed now is kept, and sent once the connection is back.
    expect(editor).toHaveAttribute("contenteditable", "true");
    await user.click(editor);
    await user.keyboard("Typed meanwhile");
    expect(sync.urls).toHaveLength(1);

    expect(await indicator("Connected", 5000)).toBeInTheDocument();
    expect(sync.urls).toHaveLength(2);
    await waitFor(() =>
      expect(sync.doc.getXmlFragment(FRAGMENT).toString()).toContain("Typed meanwhile"),
    );
  });

  it("takes no input once the server ended the connection for good", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    renderApp(PATH);
    await indicator("Connected");
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));

    sync.close(4401, "your session or token ended: sign in again");

    expect(await indicator("Disconnected")).toBeInTheDocument();
    expect(await screen.findByText(/Your session ended/)).toBeInTheDocument();
    expect(await content()).toHaveAttribute("contenteditable", "false");
  });

  it("does not send a change the server refused as too large again", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const { user } = renderApp(PATH);
    await indicator("Connected");

    sync.close(1009, "the message is too large");

    expect(await indicator("Disconnected")).toBeInTheDocument();
    expect(await screen.findByText(/too large for the server to save/)).toBeInTheDocument();
    expect(await content()).toHaveAttribute("contenteditable", "false");
    await new Promise((resolve) => setTimeout(resolve, 600));
    expect(sync.urls).toHaveLength(1);

    // Reconnecting starts again from what the server holds.
    await user.click(screen.getByRole("button", { name: "Reconnect" }));
    expect(await indicator("Connected")).toBeInTheDocument();
    expect(sync.urls).toHaveLength(2);
  });

  it("refuses a paste larger than the server takes, and says so", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    renderApp(PATH);
    await indicator("Connected");
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    const huge = "A line of pasted text.\n".repeat(200_000);

    fireEvent.paste(editor, {
      clipboardData: {
        types: ["text/plain"],
        getData: (type: string) => (type === "text/plain" ? huge : ""),
      },
    });

    expect(await screen.findByText(/too much to paste at once/)).toBeInTheDocument();
    expect(sync.doc.getXmlFragment(FRAGMENT).toString()).not.toContain("A line of pasted text");
  });

  it("turns read-only, and back, as the server says access changed, reading the page again", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    let reads = 0;
    server.use(
      http.get(`/api/v1/pages/${PAGE_IDS.roadmap}`, () => {
        reads += 1;
      }),
    );
    renderApp(PATH);
    await indicator("Connected");
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    const before = reads;

    sync.send(authMessage("read-only"));
    expect(await indicator("Read-only")).toBeInTheDocument();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "false"));
    await waitFor(() => expect(reads).toBeGreaterThan(before));

    sync.send(authMessage());
    expect(await indicator("Connected")).toBeInTheDocument();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    // One connection all along: access changes in place.
    expect(sync.urls).toHaveLength(1);
  });

  it("stops for good when the server closes the page, reads it again, and reconnects on asking", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    let reads = 0;
    server.use(
      http.get(`/api/v1/pages/${PAGE_IDS.roadmap}`, () => {
        reads += 1;
      }),
    );
    const { user } = renderApp(PATH);
    await indicator("Connected");
    const before = reads;

    sync.close(4403, "access changed");
    expect(await indicator("Disconnected")).toBeInTheDocument();
    await waitFor(() => expect(reads).toBeGreaterThan(before));

    await user.click(screen.getByRole("button", { name: "Reconnect" }));
    expect(await indicator("Connected")).toBeInTheDocument();
    expect(sync.urls).toHaveLength(2);
  });

  it("loads the page again when the server's editor is newer, once in a while at most", async () => {
    vi.mocked(reloadPage).mockClear();
    sessionStorage.clear();
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const view = renderApp(PATH);
    await indicator("Connected");

    sync.close(4426, "the editor is older than the server's");
    await waitFor(() => expect(reloadPage).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("button", { name: "Reload page" })).toBeNull();
    view.unmount();

    // The page that loaded again came with the older editor still: it says so instead.
    const { user } = renderApp(PATH);
    await indicator("Connected");
    sync.close(4426, "the editor is older than the server's");
    expect(await indicator("Disconnected")).toBeInTheDocument();
    expect(screen.getByText(/Neon was updated since this page was loaded/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
    expect(reloadPage).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Reload page" }));
    expect(reloadPage).toHaveBeenCalledTimes(2);
  });

  it("ticks a to-do the page came with once it takes input, and no longer once read-only", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [checkListItem("block-1", "Buy milk")]);
    const { user } = renderApp(PATH);
    const editor = await content();
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
    await waitFor(() => expect(editor).toHaveTextContent("Buy milk"));
    // The to-do was drawn while the editor waited for the page, taking no input.
    const box = () => within(editor).getByRole("checkbox");

    await waitFor(() => expect(box()).toBeEnabled());
    await user.click(box());
    await waitFor(() => expect(blockAttribute(blocks, 0, "checked")).toBe(true));
    expect(box()).toBeChecked();

    sync.send(authMessage("read-only"));
    await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "false"));
    await waitFor(() => expect(box()).toBeDisabled());
  });

  it("is read-only for someone who only views the page", async () => {
    fakeWorkspaces({ role: "member" });
    fakePages({
      pages: [
        page(
          { id: PAGE_IDS.roadmap, title: "Roadmap", teamspace: TEAMSPACE_IDS.open, access: "view" },
          "a0",
        ),
      ],
    });
    fakeSync();
    renderApp(PATH);

    expect(await indicator("Read-only")).toBeInTheDocument();
    const field = await content();
    expect(field).toHaveAttribute("contenteditable", "false");
    // Told as a document to a screen reader, rather than as a field to type in.
    expect(field).toHaveAttribute("role", "document");
    expect(screen.queryByRole("textbox", { name: "Page title" })).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "Roadmap" })).toBeInTheDocument();
  });

  it("names a callout's kind to a reader who only views the page", async () => {
    fakeWorkspaces({ role: "member" });
    fakePages({
      pages: [
        page(
          { id: PAGE_IDS.roadmap, title: "Roadmap", teamspace: TEAMSPACE_IDS.open, access: "view" },
          "a0",
        ),
      ],
    });
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    blocks.insert(0, [
      callout("block-1", { kind: "warning", title: "Mind the gap", fold: "none" }, "Careful"),
    ]);
    renderApp(PATH);

    expect(await content()).toHaveAttribute("contenteditable", "false");
    const region = within(await screen.findByRole("region", { name: "Page content" }));
    await waitFor(() => expect(region.getByText("Mind the gap")).toBeInTheDocument());
    // The kind is in the title's text, for those who cannot see its icon and colours.
    expect(region.getByText("Mind the gap")).toHaveTextContent("Warning: Mind the gap");
    expect(region.getByText("Warning:")).toHaveClass("sr-only");
    expect(region.queryByRole("button", { name: /^Callout:/ })).toBeNull();
  });

  // EDITOR_SCHEMA rests on this: BlockNote before 0.58 rewrites such a table as it loads it,
  // for everyone, dropping the row without cells and adding cells that widen the table.
  for (const [writer, update] of [
    ["BlockNote", blockNoteTables],
    ["neon-blocks", neonBlocksTables],
  ] as const) {
    it(`writes nothing as it opens tables ${writer} wrote, rows that merged cells cover whole among them`, async () => {
      fakeWorkspaces();
      fakePages();
      const sync = fakeSync();
      Y.applyUpdate(sync.doc, fromDataUrl(update));
      const fragment = sync.doc.getXmlFragment(FRAGMENT);
      const before = fragment.toString();
      expect(before).toContain("<tablerow></tablerow>");
      let written = 0;
      sync.doc.on("update", () => {
        written += 1;
      });
      renderApp(PATH);

      const editor = await content();
      await waitFor(() => expect(editor).toHaveAttribute("contenteditable", "true"));
      await waitFor(() => expect(editor).toHaveTextContent("Every cell of two rows merged"));
      // What an editor rewrites as it loads a page reaches the server at once.
      await new Promise((resolve) => setTimeout(resolve, 500));
      expect(written).toBe(0);
      expect(fragment.toString()).toBe(before);
    });
  }

  it("names the others who have the page open", async () => {
    fakeWorkspaces();
    fakePages();
    fakeSync();
    // Bob, in another browser, as the server passes his presence on.
    const theirs = new Awareness(new Y.Doc());
    theirs.setLocalStateField("user", { id: people.bob.id, name: "Bob", hue: people.bob.hue });
    server.use(
      syncLink.addEventListener("connection", ({ client }) => {
        client.send(awarenessMessage(encodeAwarenessUpdate(theirs, [theirs.clientID])));
      }),
    );
    renderApp(PATH);

    expect(await screen.findByText("Also here: Bob")).toBeInTheDocument();
  });

  it("draws another's selection in a colour made from their hue, whatever their state says", async () => {
    fakeWorkspaces();
    fakePages();
    const sync = fakeSync();
    const blocks = new Y.XmlElement("blockGroup");
    sync.doc.getXmlFragment(FRAGMENT).insert(0, [blocks]);
    const line = paragraph("block-1", "Kick-off on Monday");
    blocks.insert(0, [line]);
    const inline = line.firstChild;
    const text = inline instanceof Y.XmlElement ? inline.firstChild : null;
    if (!(text instanceof Y.XmlText)) {
      throw new Error("no text");
    }
    // Bob's client, or one claiming to be his, with a colour that is not one.
    const theirs = new Awareness(new Y.Doc());
    theirs.setLocalState({
      user: {
        id: people.bob.id,
        name: "Bob",
        hue: people.bob.hue,
        color:
          "#000000; position: fixed; inset: 0; z-index: 2147483647; background-image: url(data:image/svg+xml,x); x:",
      },
      cursor: {
        anchor: Y.relativePositionToJSON(Y.createRelativePositionFromTypeIndex(text, 0)),
        head: Y.relativePositionToJSON(Y.createRelativePositionFromTypeIndex(text, 8)),
      },
    });
    server.use(
      syncLink.addEventListener("connection", ({ client }) => {
        client.send(awarenessMessage(encodeAwarenessUpdate(theirs, [theirs.clientID])));
      }),
    );
    renderApp(PATH);
    // Bob's caret, with his name, sits after "Kick-off".
    await waitFor(async () => expect(await content()).toHaveTextContent(/Kick-off.*on Monday/));

    const region = await screen.findByRole("region", { name: "Page content" });
    const selection = await waitFor(() => {
      const found = region.querySelector(".ProseMirror-yjs-selection");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    expect(selection.getAttribute("style")).not.toMatch(/position|inset|z-index|image/);
    const tint = collaborator(people.bob.id, "Bob", people.bob.hue).color;
    const probe = document.createElement("span");
    probe.style.backgroundColor = `${tint}70`;
    expect(selection.style.backgroundColor).toBe(probe.style.backgroundColor);
  });
});

describe("what follows a close from the server", () => {
  it("tries again at once, later, or not, by its code", () => {
    expect(afterClose(1006)).toBe("again");
    expect(afterClose(1012)).toBe("again");
    expect(afterClose(1013)).toBe("again");
    expect(afterClose(4422)).toBe("again");
    expect(afterClose(4500)).toBe("again");
    expect(afterClose(4408)).toBe("later");
    expect(afterClose(4429)).toBe("later");
    expect(afterClose(4401)).toBe("signedOut");
    expect(afterClose(4403)).toBe("readOnly");
    expect(afterClose(4404)).toBe("accessLost");
    expect(afterClose(1009)).toBe("tooLarge");
    expect(afterClose(4413)).toBe("tooLarge");
    expect(afterClose(4426)).toBe("outdated");
    expect(afterClose(1007)).toBe("failed");
    expect(afterClose(4400)).toBe("failed");
  });
});

describe("the address of the live connection", () => {
  it("follows the page's scheme and host", () => {
    expect(syncServer({ protocol: "https:", host: "neon.example.com" })).toBe(
      "wss://neon.example.com/ws/pages",
    );
    expect(syncServer({ protocol: "http:", host: "127.0.0.1:3000" })).toBe(
      "ws://127.0.0.1:3000/ws/pages",
    );
  });
});

/** The bytes of a file imported as a data URL, as Vite inlines one. */
function fromDataUrl(url: string): Uint8Array {
  const data = atob(url.slice(url.indexOf(",") + 1));
  return Uint8Array.from(data, (char) => char.charCodeAt(0));
}

/** A paragraph block, in the structure BlockNote keeps blocks in. */
function paragraph(id: string, text: string): Y.XmlElement {
  const inline = new Y.XmlElement("paragraph");
  inline.insert(0, [new Y.XmlText(text)]);
  const container = new Y.XmlElement("blockContainer");
  container.setAttribute("id", id);
  container.insert(0, [inline]);
  return container;
}

/** A check list item not checked, with its text, in the structure BlockNote keeps blocks in. */
function checkListItem(id: string, text: string): Y.XmlElement {
  const element = new Y.XmlElement("checkListItem");
  element.insert(0, [new Y.XmlText(text)]);
  const container = new Y.XmlElement("blockContainer");
  container.setAttribute("id", id);
  container.insert(0, [element]);
  return container;
}

/** An attribute of a block's content, as the server's copy of the document holds it. */
function blockAttribute(blocks: Y.XmlElement, index: number, name: string): unknown {
  const container = blocks.get(index);
  const block = container instanceof Y.XmlElement ? container.get(0) : undefined;
  return block instanceof Y.XmlElement ? block.getAttribute(name) : undefined;
}

/** The type of a block, as the server's copy of the document holds it. */
function blockType(blocks: Y.XmlElement, index: number): string | undefined {
  const container = blocks.get(index);
  const block = container instanceof Y.XmlElement ? container.get(0) : undefined;
  return block instanceof Y.XmlElement ? block.nodeName : undefined;
}

/** How many blocks are under a block, as the server's copy of the document holds them. */
function childCount(blocks: Y.XmlElement, index: number): number {
  const container = blocks.get(index);
  const group = container instanceof Y.XmlElement ? container.get(1) : undefined;
  return group instanceof Y.XmlElement ? group.length : 0;
}

/** A callout block with its text, in the structure BlockNote keeps blocks in. */
function callout(
  id: string,
  props: { kind: string; title: string; fold: string },
  text: string,
): Y.XmlElement {
  const element = new Y.XmlElement("callout");
  element.setAttribute("kind", props.kind);
  element.setAttribute("title", props.title);
  element.setAttribute("fold", props.fold);
  element.insert(0, [new Y.XmlText(text)]);
  const container = new Y.XmlElement("blockContainer");
  container.setAttribute("id", id);
  container.insert(0, [element]);
  return container;
}

/** A block embedding a page, in the structure BlockNote keeps blocks in. */
function embed(id: string, pageId: string, title: string): Y.XmlElement {
  const element = new Y.XmlElement("embed");
  element.setAttribute("pageId", pageId);
  element.setAttribute("title", title);
  const container = new Y.XmlElement("blockContainer");
  container.setAttribute("id", id);
  container.insert(0, [element]);
  return container;
}

/** A database block, in the structure BlockNote keeps blocks in. */
function database(id: string, databaseId: string): Y.XmlElement {
  const element = new Y.XmlElement("database");
  element.setAttribute("databaseId", databaseId);
  const container = new Y.XmlElement("blockContainer");
  container.setAttribute("id", id);
  container.insert(0, [element]);
  return container;
}
