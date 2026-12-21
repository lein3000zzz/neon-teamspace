import { createReactBlockSpec } from "@blocknote/react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { FileText, Lock, Rows3, Table2 } from "lucide-react";
import { useDeferredValue, useState } from "react";
import { mentionsQuery } from "@/api/comments";
import { ApiError } from "@/api/errors";
import { pagePreviewQuery, pageQuery, type Page } from "@/api/pages";
import { useWorkspace } from "@/components/workspaces/workspace-context";
import { titleOf } from "@/lib/page-tree";
import { strings } from "@/lib/strings";
import { embedBlockConfig } from "./custom-blocks";
import { useEditorPage } from "./editor-page";

const copy = strings.pages.editor.embed;

/**
 * Another page shown in this one: a card with its icon, its title and the
 * start of its text, which opens it. A page the reader may not see shows "No
 * access", whatever the block says of it. A block that names no page yet asks,
 * of someone who edits the page, which page to show.
 */
export const embedBlock = createReactBlockSpec(embedBlockConfig, {
  render: function EmbedBlock({ block, editor }) {
    const page = useEditorPage();
    const { pageId } = block.props;
    if (pageId === "") {
      return page.editable ? (
        <EmbedPicker
          onPick={(picked) => {
            if (editor.getBlock(block.id) !== undefined) {
              editor.updateBlock(block.id, {
                props: { pageId: picked.id, title: titleOf(picked) },
              });
            }
          }}
        />
      ) : (
        <div className="embed-card" data-embed="unset">
          <p className="embed-preview">{copy.unset}</p>
        </div>
      );
    }
    return <EmbedCard pageId={pageId} />;
  },
});

/** A page's card: its icon, title and preview, a link to it; "No access" when it is hidden. */
export function EmbedCard({ pageId }: { pageId: string }) {
  const workspace = useWorkspace();
  const page = useQuery({ ...pageQuery(workspace.id, pageId), retry: retryUnlessHidden });
  const preview = useQuery({
    ...pagePreviewQuery(workspace.id, pageId),
    enabled: page.data !== undefined && page.data.kind !== "database",
    retry: false,
  });
  if (page.isError) {
    const hidden =
      page.error instanceof ApiError && (page.error.status === 404 || page.error.status === 403);
    return (
      <div className="embed-card" data-embed={hidden ? "hidden" : "failed"} role="note">
        <span className="embed-icon">
          <Lock aria-hidden />
        </span>
        <span className="embed-body">
          <span className="embed-title">{hidden ? copy.noAccess : copy.failed}</span>
          {hidden && <span className="embed-preview">{copy.noAccessHint}</span>}
        </span>
      </div>
    );
  }
  if (page.data === undefined) {
    return <div className="embed-card" data-embed="loading" aria-busy="true" />;
  }
  const shown = page.data;
  const title = titleOf(shown);
  const text =
    shown.kind === "database"
      ? copy.database
      : preview.data === undefined
        ? ""
        : preview.data === ""
          ? copy.empty
          : preview.data;
  return (
    <Link
      to="/w/$slug/p/$pageId"
      params={{ slug: workspace.slug, pageId }}
      className="embed-card"
      data-embed="page"
      aria-label={copy.label(title)}
      contentEditable={false}
    >
      <span className="embed-icon">
        <PageGlyph page={shown} />
      </span>
      <span className="embed-body">
        <span className="embed-title">{title}</span>
        {text !== "" && <span className="embed-preview">{text}</span>}
      </span>
    </Link>
  );
}

/** A page's icon, or a glyph of its kind when it has none. */
function PageGlyph({ page }: { page: Page }) {
  if (page.icon !== undefined && page.icon !== null && page.icon !== "") {
    return <span aria-hidden>{page.icon}</span>;
  }
  const Glyph = page.kind === "row" ? Rows3 : page.kind === "database" ? Table2 : FileText;
  return <Glyph aria-hidden />;
}

/** A hidden page stays hidden: asking again would only say so again. */
function retryUnlessHidden(failures: number, error: unknown): boolean {
  if (error instanceof ApiError && error.status < 500) {
    return false;
  }
  return failures < 2;
}

/**
 * Finds a page to embed by its title, among those the reader may see, and
 * gives the one picked.
 */
function EmbedPicker({ onPick }: { onPick: (page: Page) => void }) {
  const workspace = useWorkspace();
  const host = useEditorPage();
  const [query, setQuery] = useState("");
  const asked = useDeferredValue(query.trim());
  const found = useQuery({ ...mentionsQuery(workspace.id, host.pageId, asked) });
  const pages = (found.data?.pages ?? []).filter((page) => page.id !== host.pageId);
  return (
    <div className="embed-card" data-embed="picker" contentEditable={false}>
      <input
        className="embed-search"
        aria-label={copy.search}
        placeholder={copy.search}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          const first = pages[0];
          if (event.key === "Enter" && first !== undefined) {
            event.preventDefault();
            onPick(first);
          }
        }}
      />
      {found.isPending ? (
        <p className="embed-preview">{copy.searching}</p>
      ) : pages.length === 0 ? (
        <p className="embed-preview">{copy.none}</p>
      ) : (
        <ul className="embed-results">
          {pages.map((page) => (
            <li key={page.id}>
              <button type="button" onClick={() => onPick(page)}>
                <span className="embed-icon">
                  <PageGlyph page={page} />
                </span>
                {titleOf(page)}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
