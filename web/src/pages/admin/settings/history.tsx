import { useInfiniteQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { cn } from "cn";
import { useId } from "react";
import { settingsHistoryQuery, type SettingChange } from "@/api/admin";
import { ErrorNotice, Loading } from "@/components/feedback/error-notice";
import { Button } from "@/components/ui/button";
import { formatDateTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { useSettings } from "./context";
import { groupOf } from "./groups";
import { shown } from "./values";

const copy = strings.admin.settings.changes;

const link = "text-foreground underline underline-offset-4";

/**
 * /admin/settings/history: every change saved to the settings, newest first, a page at a
 * time: when, which setting, from what to what, and who saved it. A secret's change says
 * only that it changed.
 */
export function SettingsHistory() {
  const history = useInfiniteQuery(settingsHistoryQuery);
  const headingId = useId();
  const changes = history.data?.pages.flatMap((page) => page.changes) ?? [];

  return (
    <section
      aria-labelledby={headingId}
      className="grid gap-4 rounded-lg border border-border bg-card p-4 sm:p-6"
    >
      <div className="grid gap-1">
        <h2 id={headingId} className="text-base font-semibold">
          {copy.title}
        </h2>
        <p className="text-sm text-muted-foreground">{copy.hint}</p>
      </div>

      {history.isPending && <Loading />}
      {history.isError && (
        <ErrorNotice
          error={history.error}
          retrying={history.isFetching}
          onRetry={() => void history.refetch()}
        />
      )}
      {history.isSuccess && changes.length === 0 && (
        <p className="text-sm text-muted-foreground">{copy.none}</p>
      )}
      {changes.length > 0 && (
        <ol className="grid">
          {changes.map((change) => (
            <ChangeEntry key={change.id} change={change} />
          ))}
        </ol>
      )}
      {history.hasNextPage && (
        <Button
          variant="outline"
          className="justify-self-center"
          disabled={history.isFetchingNextPage}
          onClick={() => void history.fetchNextPage()}
        >
          {copy.loadMore}
        </Button>
      )}
    </section>
  );
}

/** Who saved a change: their name, the server itself, or an account gone since. */
function savedBy(change: SettingChange): string {
  const by = change.changed_by ?? undefined;
  if (by === undefined) {
    return copy.server;
  }
  return by.display_name ?? by.email ?? copy.deleted;
}

/** One change: the setting, linked to it where it still is, when, what changed and who saved it. */
function ChangeEntry({ change }: { change: SettingChange }) {
  const { groups } = useSettings();
  const group = groupOf(groups, change.key);
  const email = change.changed_by?.email ?? undefined;

  return (
    <li className="grid gap-1 border-b border-border py-3 text-sm last:border-b-0">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3">
        {group ? (
          <Link
            to="/admin/settings/$group"
            params={{ group: group.slug }}
            hash={change.key}
            className={`font-medium ${link}`}
          >
            {change.label}
          </Link>
        ) : (
          <span className="font-medium">{change.label}</span>
        )}
        <time dateTime={change.changed_at} className="text-xs text-muted-foreground">
          {formatDateTime(change.changed_at)}
        </time>
      </div>
      <p>
        {change.secret ? (
          copy.changed
        ) : (
          <span className="flex flex-wrap items-center gap-1.5">
            <Value value={change.old_value} />
            <span aria-hidden>→</span>
            <span className="sr-only">{copy.to}</span>
            <Value value={change.new_value} />
          </span>
        )}
      </p>
      <p className="text-xs text-muted-foreground">
        <code className="font-mono">{change.key}</code> · {copy.by(savedBy(change))}
        {email !== undefined && change.changed_by?.display_name ? ` (${email})` : ""}
      </p>
    </li>
  );
}

/** A value as it applied, in a quiet box; empty says so. */
function Value({ value }: { value: unknown }) {
  const text = shown(value);
  return (
    <code
      className={cn(
        "rounded border border-border bg-background px-1.5 py-0.5 font-mono text-xs break-all",
        text === "" && "text-muted-foreground italic",
      )}
    >
      {text === "" ? copy.empty : text}
    </code>
  );
}
