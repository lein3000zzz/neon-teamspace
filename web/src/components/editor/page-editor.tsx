import "@blocknote/shadcn/style.css";
import "@/styles/editor.css";
import {
  filterSuggestionItems,
  insertOrUpdateBlockForSlashMenu,
  type BlockNoteEditor,
  type BlockSchema,
  type InlineContentSchema,
  type StyleSchema,
} from "@blocknote/core";
import { SuggestionMenu } from "@blocknote/core/extensions";
import { withCollaboration } from "@blocknote/core/yjs";
import {
  EmojiPickerController,
  FormattingToolbar,
  FormattingToolbarController,
  getDefaultReactSlashMenuItems,
  getFormattingToolbarItems,
  LinkToolbarController,
  SuggestionMenuController,
  useBlockNoteEditor,
  useComponentsContext,
  useCreateBlockNote,
  useEditorState,
  useExtension,
  useExtensionState,
  type DefaultReactSuggestionItem,
  type FormattingToolbarProps,
} from "@blocknote/react";
import { BlockNoteView } from "@blocknote/shadcn";
import { useQueryClient } from "@tanstack/react-query";
import {
  Database,
  FileText,
  Highlighter,
  MessageSquarePlus,
  PanelTop,
  Rows3,
  StickyNote,
  Table2,
  X,
} from "lucide-react";
import type { Transaction } from "prosemirror-state";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { mentionsQuery } from "@/api/comments";
import { useCreateDatabase } from "@/api/databases";
import { fileKindOf, uploadFile } from "@/api/files";
import type { PageKind } from "@/api/pages";
import type { Person } from "@/api/workspaces";
import { ErrorNotice } from "@/components/feedback/error-notice";
import { HueDot } from "@/components/nodes/hue-dot";
import { Alert } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { useWorkspace } from "@/components/workspaces/workspace-context";
import { COARSE_QUERY, useMediaQuery } from "@/lib/media";
import { titleOf } from "@/lib/page-tree";
import { attribution, type Someone } from "@/lib/people";
import { strings } from "@/lib/strings";
import { useTheme } from "@/theme/theme-provider";
import {
  commentHighlights,
  revealThread,
  scrollToThread,
  selectionAnchor,
  showThreads,
  tellComments,
  type CommentHandlers,
  type DraftAnchor,
  type ThreadAnchor,
} from "./comment-highlights";
import { FRAGMENT, useSyncSession, type SyncSession } from "./connection";
import type { Connection } from "./connection-state";
import { collaborator, renderCursor, type Collaborator } from "./cursor";
import { EditorPageContext, useEditorPage, type EditorPage } from "./editor-page";
import { formattingToolbarOptions, suggestionMenuOptions } from "./floating";
import { MobileToolbar } from "./mobile-toolbar";
import { FileDownloadApart, LinkToolbarApart, openClickedLink } from "./open-apart";
import { pasteFits } from "./paste";
import { redrawBlocks } from "./redraw";
import { schema } from "./schema";
import { highlighted, toggleHighlight, type Editor } from "./toolbar-actions";

const copy = strings.pages.editor;

/** What the page asks of its editor, for its comments. */
export type EditorHandle = {
  /** The text selected, as an anchor to start a thread on; `null` without any. */
  selection: () => DraftAnchor | null;
  /** Selects a thread's text and scrolls to it; false once its text is gone. */
  reveal: (anchor: Pick<ThreadAnchor, "start" | "end">) => boolean;
};

/**
 * Where a link opens the page: at a thread's text, scrolled to without
 * selecting it, or at a block, the caret in it.
 */
export type OpenAt =
  | { kind: "thread"; anchor: Pick<ThreadAnchor, "start" | "end"> }
  | { kind: "block"; blockId: string };

/** The page's comments, as its editor shows them and tells of them. */
export type EditorComments = {
  /** The open inline threads, each highlighted on its text. */
  threads: readonly ThreadAnchor[];
  /** The thread open in the comments panel, its highlight marked. */
  active: string | null;
  /**
   * A highlight was clicked, or Mod-Alt-M pressed on one; or a range chosen to
   * comment on. `changed`, below, should keep its identity, as a new one opens
   * the connection afresh.
   */
  handlers: CommentHandlers;
  /**
   * A thread of the page changed, as its connection tells, by its id; without
   * one, any may have.
   */
  changed: (threadId?: string) => void;
};

export type PageEditorProps = {
  pageId: string;
  /** False while the user only views the page, or it is in the trash. */
  editable: boolean;
  /** Whether databases can be made inside the page, which a row or a database cannot hold. */
  holdsDatabases: boolean;
  /** The signed-in user, as the others see them. */
  user: { id: string; name: string; hue: number };
  /** Told how the live connection stands as it changes. */
  onConnection: (connection: Connection) => void;
  /** Runs when the server says what the user may now do, or ends the connection for good. */
  onAccessChanged: () => void;
  /** Filled with a way to put the cursor in the content, for Enter in the title. */
  focusRef: RefObject<(() => void) | null>;
  /** Filled with what the page asks of the editor for its comments. */
  handleRef: RefObject<EditorHandle | null>;
  comments: EditorComments;
  /** Everyone mentions may name, by id; empty for a guest. */
  people: ReadonlyMap<string, Someone>;
  /** Someone was mentioned who may not see the page, and so is told nothing. */
  onUnseen: (person: Person) => void;
  /** Where to open the page once its content is in the editor; `onOpened` runs once it did. */
  openAt: OpenAt | null;
  onOpened: () => void;
};

/**
 * A page's content: BlockNote, its shadcn variant, bound to the page's Yjs
 * document, which the server keeps and shares with everyone who has the page
 * open. It takes input only while what is typed can reach the server: not
 * before the document came from it, so the first keystrokes never land in an
 * empty copy, and not once the server ended the connection for good, as
 * nothing typed then would be sent. A viewer's editor never takes input, and
 * one the server turns read-only stops at once; the server ignores changes
 * from viewers in any case.
 */
export default function PageEditor({
  pageId,
  editable,
  holdsDatabases,
  user,
  onConnection,
  onAccessChanged,
  focusRef,
  handleRef,
  comments,
  people,
  onUnseen,
  openAt,
  onOpened,
}: PageEditorProps) {
  const { changed } = comments;
  const { session, connection } = useSyncSession(pageId, user.id, onAccessChanged, changed);

  useEffect(() => onConnection(connection), [connection, onConnection]);

  if (session === null) {
    return null;
  }
  return (
    <LiveEditor
      key={session.doc.guid}
      pageId={pageId}
      holdsDatabases={holdsDatabases}
      session={session}
      editable={
        editable &&
        connection.loaded &&
        connection.status !== "closed" &&
        connection.access !== "view"
      }
      self={collaborator(user.id, user.name, user.hue)}
      focusRef={focusRef}
      handleRef={handleRef}
      comments={comments}
      people={people}
      onUnseen={onUnseen}
      openAt={connection.loaded ? openAt : null}
      onOpened={onOpened}
    />
  );
}

type LiveEditorProps = {
  pageId: string;
  holdsDatabases: boolean;
  session: SyncSession;
  editable: boolean;
  self: Collaborator;
  focusRef: RefObject<(() => void) | null>;
  handleRef: RefObject<EditorHandle | null>;
  comments: EditorComments;
  people: ReadonlyMap<string, Someone>;
  onUnseen: (person: Person) => void;
  /** Where to open the page, once the document came from the server. */
  openAt: OpenAt | null;
  onOpened: () => void;
};

function LiveEditor({
  pageId,
  holdsDatabases,
  session,
  editable,
  self,
  focusRef,
  handleRef,
  comments,
  people,
  onUnseen,
  openAt,
  onOpened,
}: LiveEditorProps) {
  const { mode } = useTheme();
  // A touch screen has no pointer to hover a block's handle or select with: a
  // toolbar above the keyboard does what the side menu and the formatting
  // toolbar do with a mouse.
  const touch = useMediaQuery(COARSE_QUERY);
  const workspace = useWorkspace();
  const queryClient = useQueryClient();
  const createDatabase = useCreateDatabase(workspace.id);
  const [refused, setRefused] = useState(false);
  const [creating, setCreating] = useState<ReadonlySet<string>>(() => new Set());
  const [notMade, setNotMade] = useState<unknown>(null);
  const [notUploaded, setNotUploaded] = useState<unknown>(null);
  // The editor, for the upload hook, which BlockNote takes before it makes the editor.
  const editorRef = useRef<{ getBlock: (id: string) => { type: string } | undefined } | null>(null);
  const { handlers } = comments;
  const editor = useCreateBlockNote(
    {
      schema,
      ...withCollaboration({
        // The comment highlights come with the editor, before its view: registered once
        // the view is up, an extension remakes the editor's plugins, and that ends the
        // history undo and redo go through. Typed as nothing, as an extension among the
        // options keeps the hook from inferring the editor's schema.
        ...({ extensions: [commentHighlights()] } as object),
        collaboration: {
          fragment: session.doc.getXmlFragment(FRAGMENT),
          user: { ...self },
          provider: session.provider,
          renderCursor,
          showCursorLabels: "activity",
        },
      }),
      // Images, videos, audio and other files, picked in a block's panel, dropped or
      // pasted, go to the server as files of the page, and their blocks keep the path it
      // serves them at. What the server refuses leaves the block empty, and says why.
      uploadFile: async (file: File, blockId?: string) => {
        const block = blockId === undefined ? undefined : editorRef.current?.getBlock(blockId);
        setNotUploaded(null);
        try {
          const uploaded = await uploadFile(pageId, fileKindOf(block?.type, file), file);
          return uploaded.url;
        } catch (error) {
          setNotUploaded(error);
          throw error;
        }
      },
      // A link clicked in the text opens in a tab cut off from this one, which the page
      // there cannot send elsewhere.
      links: { onClick: openClickedLink },
      // The server refuses a message over its limit, and the paste would be lost.
      pasteHandler: ({ event, defaultPasteHandler }) => {
        if (event.clipboardData !== null && !pasteFits(event.clipboardData)) {
          setRefused(true);
          return true;
        }
        setRefused(false);
        return defaultPasteHandler();
      },
    },
    [session, pageId],
  );

  useEffect(() => tellComments(editor, handlers), [editor, handlers]);

  // A lock held on the editor while it may not take input, rather than `editable` given to
  // its view, which mounts the editor afresh as it changes, and that ends the history undo
  // and redo go through. The view sets the editor editable as it mounts, which leaves the
  // lock in place. Taken before the first paint, so nothing is typed before the document
  // came.
  useLayoutEffect(() => (editable ? undefined : editor.acquireEditingLock()), [editor, editable]);

  // The page's blocks are drawn as the document comes, while the lock is held, and some of
  // BlockNote's read only then whether the editor takes input: a to-do's checkbox stayed
  // disabled once the page took input. They are drawn again whenever that changes.
  const drawnEditable = useRef(editable);
  useEffect(() => {
    if (drawnEditable.current !== editable) {
      drawnEditable.current = editable;
      redrawBlocks(editor.prosemirrorView);
    }
  }, [editor, editable]);

  useEffect(() => {
    editorRef.current = editor;
    return () => {
      editorRef.current = null;
    };
  }, [editor]);

  const toolbarOptions = useMemo(
    () => formattingToolbarOptions(() => editor.domElement ?? undefined),
    [editor],
  );

  useEffect(() => {
    focusRef.current = () => editor.focus();
    return () => {
      focusRef.current = null;
    };
  }, [editor, focusRef]);

  useEffect(() => {
    handleRef.current = {
      selection: () => selectionAnchor(editor.prosemirrorView),
      reveal: (anchor) => revealThread(editor.prosemirrorView, anchor),
    };
    return () => {
      handleRef.current = null;
    };
  }, [editor, handleRef]);

  // Before the page opens at a thread: the highlights first, so the text scrolled to is
  // marked.
  const { threads, active } = comments;
  useEffect(() => {
    showThreads(editor.prosemirrorView, threads, active);
  }, [editor, threads, active]);

  // The document may reach the editor after it came from the server, as the editor's
  // chunk loads: the page opens where the link says as soon as what it names is there.
  useEffect(() => {
    if (openAt === null) {
      return;
    }
    let done = false;
    let pending: ReturnType<typeof setTimeout> | undefined;
    const open = () => {
      if (done) {
        return;
      }
      const opened =
        openAt.kind === "thread"
          ? scrollToThread(editor.prosemirrorView, openAt.anchor)
          : showBlock(editor, openAt.blockId);
      if (opened) {
        done = true;
        onOpened();
      }
    };
    open();
    // Not from inside the change itself, which a new selection would be dispatched in.
    const stop = editor.onChange(() => {
      clearTimeout(pending);
      pending = setTimeout(open, 0);
    });
    return () => {
      done = true;
      clearTimeout(pending);
      stop();
    };
  }, [editor, openAt, onOpened]);

  const { mutateAsync: makeDatabase } = createDatabase;
  /** Makes an inline database under the page, and has the block show it once it is made. */
  const createIn = useCallback(
    async (blockId: string) => {
      setNotMade(null);
      setCreating((current) => new Set([...current, blockId]));
      try {
        const database = await makeDatabase({ parent_id: pageId, inline: true });
        if (editor.getBlock(blockId) !== undefined) {
          editor.updateBlock(blockId, { props: { databaseId: database.page.id } });
        }
      } catch (error) {
        setNotMade(error);
      } finally {
        setCreating((current) => new Set([...current].filter((id) => id !== blockId)));
      }
    },
    [editor, makeDatabase, pageId],
  );
  const page: EditorPage = useMemo(
    () => ({
      pageId,
      slug: workspace.slug,
      people,
      editable,
      holdsDatabases,
      creating,
      createIn: (blockId: string) => void createIn(blockId),
      commentOnSelection: () => {
        const anchor = selectionAnchor(editor.prosemirrorView);
        if (anchor !== null) {
          handlers.draft(anchor);
        }
      },
    }),
    [
      pageId,
      workspace.slug,
      people,
      editable,
      holdsDatabases,
      creating,
      createIn,
      editor,
      handlers,
    ],
  );
  /** The people and pages `@` may mention, as the server finds them for what follows it. */
  const mentionItems = useCallback(
    async (query: string): Promise<DefaultReactSuggestionItem[]> => {
      const found = await queryClient.fetchQuery(mentionsQuery(workspace.id, pageId, query));
      const mentionCopy = strings.comments;
      return [
        ...found.people.map(({ person, sees_page }) => ({
          title: attribution(person),
          ...(sees_page ? {} : { subtext: mentionCopy.cannotSee }),
          icon: <HueDot hue={person.hue} className="size-2" />,
          onItemClick: () => {
            editor.insertInlineContent([
              {
                type: "mention",
                props: { kind: "user", target: person.id, label: person.display_name },
              },
              " ",
            ]);
            if (!sees_page) {
              onUnseen(person);
            }
          },
        })),
        ...found.pages.map((linked) => ({
          title: titleOf(linked),
          subtext: strings.search.kinds[linked.kind],
          icon:
            linked.icon === undefined || linked.icon === null ? (
              <PageKindGlyph kind={linked.kind} />
            ) : (
              <span aria-hidden>{linked.icon}</span>
            ),
          onItemClick: () => {
            editor.insertInlineContent([
              {
                type: "mention",
                props: { kind: "page", target: linked.id, label: titleOf(linked) },
              },
              " ",
            ]);
          },
        })),
      ];
    },
    [editor, queryClient, workspace.id, pageId, onUnseen],
  );
  const slashItems = useCallback(
    async (query: string) => {
      const items = withAfter(getDefaultReactSlashMenuItems(asSchemaless(editor)), "blockquote", [
        {
          title: copy.slashCallout.title,
          subtext: copy.slashCallout.subtext,
          aliases: ["callout", "admonition", "note", "tip", "warning", "info"],
          icon: <StickyNote aria-hidden size={18} />,
          onItemClick: () => {
            insertOrUpdateBlockForSlashMenu(editor, { type: "callout" });
          },
        },
        {
          title: copy.slashEmbed.title,
          subtext: copy.slashEmbed.subtext,
          aliases: ["embed", "page", "transclude", "card"],
          icon: <PanelTop aria-hidden size={18} />,
          onItemClick: () => {
            insertOrUpdateBlockForSlashMenu(editor, { type: "embed" });
          },
        },
      ]);
      if (!holdsDatabases) {
        return filterSuggestionItems(items, query);
      }
      return filterSuggestionItems(
        withDatabase(items, {
          title: copy.slashDatabase.title,
          subtext: copy.slashDatabase.subtext,
          aliases: ["database", "table", "board", "kanban", "list", "db"],
          icon: <Database aria-hidden size={18} />,
          onItemClick: () => {
            const block = insertOrUpdateBlockForSlashMenu(editor, { type: "database" });
            void createIn(block.id);
          },
        }),
        query,
      );
    },
    [editor, holdsDatabases, createIn],
  );

  return (
    <section aria-label={copy.label} className="grid min-h-48 gap-3">
      {refused && (
        <div style={{ paddingInline: "var(--page-inset)" }}>
          <Alert tone="error" live="assertive">
            <div className="flex items-start gap-2">
              <p className="min-w-0 flex-1 text-foreground">{copy.pasteTooLarge}</p>
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={copy.dismiss}
                onClick={() => setRefused(false)}
                className="-my-1"
              >
                <X aria-hidden />
              </Button>
            </div>
          </Alert>
        </div>
      )}
      {notMade !== null && (
        <div style={{ paddingInline: "var(--page-inset)" }}>
          <ErrorNotice error={notMade} title={copy.databaseFailed} />
        </div>
      )}
      {notUploaded !== null && (
        <div style={{ paddingInline: "var(--page-inset)" }}>
          <ErrorNotice error={notUploaded} title={copy.uploadFailed}>
            <Button variant="ghost" size="sm" onClick={() => setNotUploaded(null)}>
              {copy.dismiss}
            </Button>
          </ErrorNotice>
        </div>
      )}
      <EditorPageContext value={page}>
        <BlockNoteView
          editor={asSchemaless(editor)}
          theme={mode}
          slashMenu={false}
          emojiPicker={false}
          formattingToolbar={false}
          linkToolbar={false}
          sideMenu={!touch}
        >
          <SuggestionMenuController
            triggerCharacter="/"
            getItems={slashItems}
            floatingUIOptions={suggestionMenuOptions}
          />
          <SuggestionMenuController
            triggerCharacter="@"
            getItems={mentionItems}
            floatingUIOptions={suggestionMenuOptions}
          />
          <EmojiPickerController
            triggerCharacter=":"
            shouldOpen={startsWord}
            floatingUIOptions={suggestionMenuOptions}
          />
          <EmojiNamesOnly />
          {touch ? (
            <MobileToolbar editor={asSchemaless(editor)} />
          ) : (
            <FormattingToolbarController
              formattingToolbar={ToolbarWithComment}
              floatingUIOptions={toolbarOptions}
            />
          )}
          <LinkToolbarController linkToolbar={LinkToolbarApart} />
        </BlockNoteView>
      </EditorPageContext>
    </section>
  );
}

/**
 * Whether a character typed where `tr`'s selection is would start a word: at the start of a
 * block, or after a space or an opening bracket or quote. `:` opens the emoji menu only so,
 * and not inside a time such as 15:00 or an address such as https://.
 */
function startsWord(tr: Transaction): boolean {
  const { $from } = tr.selection;
  const offset = $from.parentOffset;
  const before = $from.parent.textBetween(Math.max(0, offset - 1), offset, undefined, "\ufffc");
  return before === "" || /[\s([{"'“‘«]/u.test(before);
}

/**
 * Closes the emoji menu `:` opened as soon as what follows the colon starts with anything but
 * a letter, as in ":0" or ":)": emoji are named in words, and the menu would say it found none.
 */
function EmojiNamesOnly() {
  const menu = useExtension(SuggestionMenu);
  const query = useExtensionState(SuggestionMenu, {
    selector: (state) =>
      state?.show === true && state.triggerCharacter === ":" ? state.query : null,
  });
  useEffect(() => {
    if (query !== null && query !== "" && !/^\p{L}/u.test(query)) {
      menu.closeMenu();
    }
  }, [menu, query]);
  return null;
}

/** Puts the caret at a block's start and scrolls to it; false while the page holds none such. */
function showBlock(editor: ReturnType<typeof useCreateBlockNote>, blockId: string): boolean {
  if (editor.getBlock(blockId) === undefined) {
    return false;
  }
  editor.setTextCursorPosition(blockId, "start");
  const blocks = editor.domElement?.querySelectorAll("[data-node-type='blockOuter']") ?? [];
  [...blocks]
    .find((block) => block.getAttribute("data-id") === blockId)
    ?.scrollIntoView({ block: "center" });
  editor.focus();
  return true;
}

/** A page's glyph in the mention menu, by its kind, for one without an icon. */
function PageKindGlyph({ kind }: { kind: PageKind }) {
  const Glyph = kind === "row" ? Rows3 : kind === "database" ? Table2 : FileText;
  return <Glyph aria-hidden size={18} />;
}

/**
 * BlockNote's formatting toolbar, its download button opening files in a tab
 * cut off from this one, the button that highlights text after its style
 * buttons, and last the button to start a thread on the text selected.
 */
function ToolbarWithComment(props: FormattingToolbarProps) {
  const Components = useComponentsContext();
  const page = useEditorPage();
  const items = getFormattingToolbarItems(props.blockTypeSelectItems).flatMap((item) =>
    item.key === "fileDownloadButton"
      ? [<FileDownloadApart key={item.key} />]
      : item.key === "strikeStyleButton"
        ? [item, <HighlightButton key="highlightButton" />]
        : [item],
  );
  return (
    <FormattingToolbar {...props}>
      {...items}
      {Components !== undefined && (
        <Components.FormattingToolbar.Button
          label={strings.comments.toolbar}
          mainTooltip={strings.comments.toolbar}
          icon={<MessageSquarePlus aria-hidden size={18} />}
          onClick={page.commentOnSelection}
        />
      )}
    </FormattingToolbar>
  );
}

/**
 * The toolbar's button that highlights the text selected, as `==text==` in
 * markdown, or takes its highlight off; pressed while it is highlighted.
 */
function HighlightButton() {
  const Components = useComponentsContext();
  const editor = useBlockNoteEditor() as unknown as Editor;
  const state = useEditorState({
    editor,
    selector: ({ editor: current }) =>
      current.isEditable ? highlighted(current as Editor) : undefined,
  });
  if (Components === undefined || state === undefined) {
    return null;
  }
  const label = copy.toolbar.marks.highlight;
  return (
    <Components.FormattingToolbar.Button
      className="bn-button"
      label={label}
      mainTooltip={label}
      isSelected={state}
      icon={<Highlighter aria-hidden size={18} />}
      onClick={() => {
        editor.focus();
        toggleHighlight(editor);
      }}
    />
  );
}

/**
 * The slash menu's items with `added` after the one whose aliases hold
 * `alias`, in its group, or last when there is none such.
 */
function withAfter(
  items: DefaultReactSuggestionItem[],
  alias: string,
  added: (Omit<DefaultReactSuggestionItem, "group"> & { icon: ReactNode })[],
): DefaultReactSuggestionItem[] {
  const at = items.findIndex((item) => item.aliases?.includes(alias));
  const group = items[at]?.group;
  const placed = added.map(
    (item) =>
      ({ ...item, ...(group === undefined ? {} : { group }) }) as DefaultReactSuggestionItem,
  );
  return at < 0
    ? [...items, ...placed]
    : [...items.slice(0, at + 1), ...placed, ...items.slice(at + 1)];
}

/**
 * The slash menu's items with the database's beside BlockNote's table, in its
 * group, or last when the table is not offered.
 */
function withDatabase(
  items: DefaultReactSuggestionItem[],
  database: Omit<DefaultReactSuggestionItem, "group"> & { icon: ReactNode },
): DefaultReactSuggestionItem[] {
  const table = items.findIndex((item) => item.aliases?.includes("table"));
  const group = items[table]?.group;
  const item = {
    ...database,
    ...(group === undefined ? {} : { group }),
  } as DefaultReactSuggestionItem;
  return table < 0
    ? [...items, item]
    : [...items.slice(0, table + 1), item, ...items.slice(table + 1)];
}

/**
 * The editor as the view's props take it. BlockNote's default schema has
 * optional props, such as a heading's isToggleable, which do not fit its own
 * PropSchema index signature under exactOptionalPropertyTypes, so the view
 * cannot infer it; the editor is the same object either way.
 */
function asSchemaless(
  editor: ReturnType<typeof useCreateBlockNote>,
): BlockNoteEditor<BlockSchema, InlineContentSchema, StyleSchema> {
  return editor as unknown as BlockNoteEditor<BlockSchema, InlineContentSchema, StyleSchema>;
}
