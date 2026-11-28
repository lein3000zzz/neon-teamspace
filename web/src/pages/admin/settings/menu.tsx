import { Link, useNavigate, type LinkProps } from "@tanstack/react-router";
import { cn } from "cn";
import { Search } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { navLink } from "@/components/shell/nav-styles";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { strings } from "@/lib/strings";
import { bestFound, findSettings, HISTORY, type SettingsGroup } from "./groups";

const copy = strings.admin.settings;

type Marks = { unsaved: number; problems: number };

type SettingsMenuProps = {
  groups: readonly SettingsGroup[];
  /** The page open: a group's slug, the history's, or empty for the overview. */
  open: string;
  /** What a group holds that is not saved: changes, and refusals among them. */
  marks: (group: SettingsGroup) => Marks;
};

/** What the menu says of a group beyond its name, such as "2 unsaved". */
function note({ unsaved, problems }: Marks): string | undefined {
  const parts = [
    unsaved > 0 ? copy.unsavedNote(unsaved) : undefined,
    problems > 0 ? copy.problemNote : undefined,
  ].filter((part) => part !== undefined);
  return parts.length === 0 ? undefined : parts.join(", ");
}

/** Whether a key press is typing, into a field or the editor, rather than a shortcut. */
function typing(event: KeyboardEvent): boolean {
  return (
    event.target instanceof Element &&
    event.target.closest(
      "input, textarea, select, [contenteditable=''], [contenteditable=true]",
    ) !== null
  );
}

/**
 * The settings' pages beside the one open: the overview, a page for each group and the
 * history, apart. On a phone they are a select above the page. The search above them finds
 * settings across every group by name, key and description, listing each as a link to its
 * place while there is a query, those named by it first: / reaches it from anywhere but a
 * field, Enter opens the setting that answers it best and Escape clears it.
 */
export function SettingsMenu({ groups, open, marks }: SettingsMenuProps) {
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const navigate = useNavigate();
  const countId = useId();
  const words = query.trim();
  const found = words === "" ? [] : findSettings(groups, words);
  const total = found.reduce((sum, entry) => sum + entry.settings.length, 0);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey || typing(event)) {
        return;
      }
      event.preventDefault();
      search.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const openBest = () => {
    const best = bestFound(found);
    if (best !== undefined) {
      void navigate({
        to: "/admin/settings/$group",
        params: { group: best.group.slug },
        hash: best.setting.key,
      });
    }
  };

  return (
    <div className="grid content-start gap-3 md:sticky md:top-6">
      <div className="relative">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          ref={search}
          type="search"
          aria-label={copy.search}
          aria-describedby={words === "" ? undefined : countId}
          placeholder={copy.search}
          autoComplete="off"
          spellCheck={false}
          className="pr-9 pl-9"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape" && query !== "") {
              event.preventDefault();
              setQuery("");
            }
            if (event.key === "Enter") {
              event.preventDefault();
              openBest();
            }
          }}
        />
        {/* The shortcut is for a keyboard, which a touch screen as the main pointer lacks. */}
        {query === "" && (
          <kbd
            aria-hidden
            className="pointer-events-none absolute top-1/2 right-3 -translate-y-1/2 rounded border border-border px-1.5 font-mono text-[0.68rem] text-muted-foreground pointer-coarse:hidden"
          >
            {copy.searchShortcut}
          </kbd>
        )}
      </div>
      {/* Mounted before the first query, so screen readers announce its first count too. */}
      <output id={countId} className="sr-only">
        {words === "" ? "" : copy.foundCount(total)}
      </output>

      {words !== "" ? (
        found.length === 0 ? (
          <p className="px-2.5 text-sm text-muted-foreground">{copy.noMatch(words)}</p>
        ) : (
          <nav aria-label={copy.found} className="grid gap-4">
            {found.map(({ group, settings }) => (
              <div key={group.slug} className="grid gap-0.5">
                <p className="px-2.5 pb-1 text-xs font-medium text-muted-foreground">
                  {group.title}
                </p>
                <ul className="grid gap-0.5">
                  {settings.map(({ setting }) => (
                    <li key={setting.key}>
                      <Link
                        to="/admin/settings/$group"
                        params={{ group: group.slug }}
                        hash={setting.key}
                        activeOptions={{ includeHash: true }}
                        // A long name wraps, so it gets room above and below.
                        className={cn(navLink, "py-1.5")}
                      >
                        {setting.label}
                      </Link>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </nav>
        )
      ) : (
        <>
          {/* The select's chevron sits beside it, so the two hide together. */}
          <div className="md:hidden">
            <NativeSelect
              aria-label={copy.page}
              value={open}
              onChange={(event) => {
                const slug = event.target.value;
                void (slug === ""
                  ? navigate({ to: "/admin/settings" })
                  : slug === HISTORY
                    ? navigate({ to: "/admin/settings/history" })
                    : navigate({ to: "/admin/settings/$group", params: { group: slug } }));
              }}
            >
              <option value="">{copy.overview}</option>
              {groups.map((group) => {
                const said = note(marks(group));
                return (
                  <option key={group.slug} value={group.slug}>
                    {said === undefined ? group.title : `${group.title} (${said})`}
                  </option>
                );
              })}
              <option value={HISTORY}>{copy.history}</option>
            </NativeSelect>
          </div>

          <nav aria-label={copy.menu} className="hidden md:block">
            <ul className="grid gap-0.5">
              <li>
                <MenuLink to="/admin/settings" exact>
                  {copy.overview}
                </MenuLink>
              </li>
              {groups.map((group) => (
                <li key={group.slug}>
                  <MenuLink
                    to="/admin/settings/$group"
                    params={{ group: group.slug }}
                    marks={marks(group)}
                  >
                    {group.title}
                  </MenuLink>
                </li>
              ))}
              <li aria-hidden className="my-2 border-t border-border" />
              <li>
                <MenuLink to="/admin/settings/history">{copy.history}</MenuLink>
              </li>
            </ul>
          </nav>
        </>
      )}
    </div>
  );
}

type MenuLinkProps = {
  to: NonNullable<LinkProps["to"]>;
  params?: LinkProps["params"];
  exact?: boolean;
  marks?: Marks;
  children: ReactNode;
};

/** A page of the menu; a dot marks one with unsaved changes, which its name says in words. */
function MenuLink({ to, params, exact = false, marks, children }: MenuLinkProps) {
  const said = marks === undefined ? undefined : note(marks);
  return (
    <Link
      to={to}
      {...(params === undefined ? {} : { params })}
      activeOptions={{ exact }}
      className={navLink}
    >
      <span className="flex-1">{children}</span>
      {said !== undefined && marks !== undefined && (
        <>
          <span
            aria-hidden
            className={cn(
              "size-1.5 rounded-full",
              marks.problems > 0 ? "bg-bad" : "bg-primary shadow-glow",
            )}
          />
          <span className="sr-only">, {said}</span>
        </>
      )}
    </Link>
  );
}
