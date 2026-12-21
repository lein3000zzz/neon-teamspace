import { createReactBlockSpec } from "@blocknote/react";
import {
  Bug,
  Check,
  ChevronRight,
  CircleCheck,
  CircleQuestionMark,
  ClipboardList,
  Flame,
  Info,
  List,
  Pencil,
  Quote,
  TriangleExclamationPoint,
  X,
  Zap,
  type LucideIcon,
} from "lucide-react";
import { useReducer, useRef, useState, type KeyboardEvent } from "react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { strings } from "@/lib/strings";
import { useEditorPage } from "./editor-page";
import {
  calloutBlockConfig,
  calloutFoldOf,
  calloutFolds,
  calloutKindOf,
  calloutKinds,
  type CalloutFold,
  type CalloutKind,
} from "./custom-blocks";

const copy = strings.pages.editor.callout;

/** Each kind's icon, Obsidian's own. */
export const CALLOUT_ICONS: Record<CalloutKind, LucideIcon> = {
  note: Pencil,
  abstract: ClipboardList,
  info: Info,
  todo: CircleCheck,
  tip: Flame,
  success: Check,
  question: CircleQuestionMark,
  warning: TriangleExclamationPoint,
  failure: X,
  danger: Zap,
  bug: Bug,
  example: List,
  quote: Quote,
};

/**
 * Which callouts the reader opened or closed here, by block id, with the fold
 * they had then. Whether a folding callout shows its content is the reader's
 * own view, which starts as its fold says, and again once its fold changes; it
 * is kept in neither the document nor the browser.
 */
const shown = new Map<string, { fold: CalloutFold; open: boolean }>();

/** Whether a callout shows its content now: always, unless it folds. */
export function calloutOpen(block: { id: string; props: { fold: string } }): boolean {
  const fold = calloutFoldOf(block.props.fold);
  if (fold === "none") {
    return true;
  }
  const view = shown.get(block.id);
  return view !== undefined && view.fold === fold ? view.open : fold === "open";
}

/**
 * A callout as the editor draws it: a box in its kind's colours, its icon and
 * title above its text and the blocks inside it. The icon opens a menu of the
 * kinds and of how it folds; a folding one has a chevron that shows and hides
 * its content. Enter in its text starts a block inside it, and Enter in an
 * empty block inside it takes that block out of the callout.
 */
export const calloutBlock = createReactBlockSpec(calloutBlockConfig, {
  experimental_keyboard: (block) => {
    const open = calloutOpen(block);
    return {
      enter: open ? "into-children" : "split",
      splitKeepsChildren: !open,
    };
  },
  render: function CalloutText({ contentRef }) {
    return <div ref={contentRef} className="callout-text" />;
  },
  renderFrame: function CalloutFrame({ block, editor, slotRef }) {
    const { title } = block.props;
    const kind = calloutKindOf(block.props.kind);
    const fold = calloutFoldOf(block.props.fold);
    const [, redraw] = useReducer((count: number) => count + 1, 0);
    const open = calloutOpen(block);
    const editable = useEditorPage().editable;
    const Icon = CALLOUT_ICONS[kind];
    const name = copy.kinds[kind];
    const change = (props: Partial<{ kind: CalloutKind; fold: CalloutFold; title: string }>) => {
      if (editor.getBlock(block.id) !== undefined) {
        editor.updateBlock(block.id, { props });
      }
    };
    const toggle = () => {
      shown.set(block.id, { fold, open: !open });
      redraw();
    };
    return (
      <div className="callout" data-callout={kind} data-fold={fold} data-open={open || undefined}>
        <div className="callout-header" contentEditable={false}>
          {editable ? (
            <DropdownMenu>
              <DropdownMenuTrigger
                className="callout-icon callout-kind-button"
                aria-label={copy.menu(name)}
              >
                <Icon aria-hidden />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start">
                <DropdownMenuLabel>{copy.kind}</DropdownMenuLabel>
                <DropdownMenuRadioGroup
                  value={kind}
                  onValueChange={(value) => change({ kind: value as CalloutKind })}
                >
                  {calloutKinds.map((each) => {
                    const KindIcon = CALLOUT_ICONS[each];
                    return (
                      <DropdownMenuRadioItem key={each} value={each} data-callout={each}>
                        <KindIcon aria-hidden className="callout-menu-icon" />
                        {copy.kinds[each]}
                      </DropdownMenuRadioItem>
                    );
                  })}
                </DropdownMenuRadioGroup>
                <DropdownMenuSeparator />
                <DropdownMenuLabel>{copy.fold}</DropdownMenuLabel>
                <DropdownMenuRadioGroup
                  value={fold}
                  onValueChange={(value) => change({ fold: value as CalloutFold })}
                >
                  {calloutFolds.map((each) => (
                    <DropdownMenuRadioItem key={each} value={each}>
                      {copy.folds[each]}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuContent>
            </DropdownMenu>
          ) : (
            <span className="callout-icon">
              <Icon aria-hidden />
            </span>
          )}
          {editable ? (
            <CalloutTitle
              title={title}
              placeholder={name}
              onChange={(next) => change({ title: next })}
            />
          ) : (
            <span className="callout-title">
              {title === "" ? (
                name
              ) : (
                <>
                  {/* The kind shows by its icon and colours, which a screen reader cannot. */}
                  <span className="sr-only">{name}: </span>
                  {title}
                </>
              )}
            </span>
          )}
          {fold !== "none" && (
            <button
              type="button"
              className="callout-fold"
              aria-expanded={open}
              aria-label={open ? copy.hide : copy.show}
              onClick={toggle}
            >
              <ChevronRight aria-hidden />
            </button>
          )}
        </div>
        <div ref={slotRef} className="callout-body" />
      </div>
    );
  },
});

/**
 * The title of a callout, typed in place and kept once the field is left or
 * Enter is pressed; its kind's name shows while it has none. Escape gives the
 * title back as it was.
 */
function CalloutTitle({
  title,
  placeholder,
  onChange,
}: {
  title: string;
  placeholder: string;
  onChange: (title: string) => void;
}) {
  // What is typed, while it is: the title as it is otherwise.
  const [draft, setDraft] = useState<string | null>(null);
  const cancelled = useRef(false);
  const keep = () => {
    const next = draft?.trim();
    setDraft(null);
    if (cancelled.current) {
      cancelled.current = false;
      return;
    }
    if (next !== undefined && next !== title) {
      onChange(next);
    }
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      event.currentTarget.blur();
    } else if (event.key === "Escape") {
      cancelled.current = true;
      event.currentTarget.blur();
    }
  };
  return (
    <input
      className="callout-title"
      aria-label={copy.title}
      placeholder={placeholder}
      value={draft ?? title}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={keep}
      onKeyDown={onKeyDown}
    />
  );
}
