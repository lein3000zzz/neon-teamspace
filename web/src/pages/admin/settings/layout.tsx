import { useQuery } from "@tanstack/react-query";
import { Link, Outlet, useBlocker, useLocation } from "@tanstack/react-router";
import { useMemo, useState } from "react";
import { settingsQuery, useUpdateSettings, type Setting } from "@/api/admin";
import { ApiError, hasCode } from "@/api/errors";
import { ConfirmDialog } from "@/components/feedback/confirm-dialog";
import { ErrorNotice, Loading } from "@/components/feedback/error-notice";
import { Alert } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { strings } from "@/lib/strings";
import { SettingsContext, type Drafts, type SettingsState } from "./context";
import { groupOf, groupSettings, type SettingsGroup } from "./groups";
import { SettingsMenu } from "./menu";
import { sameValue } from "./values";

const copy = strings.admin.settings;

const link = "text-foreground underline underline-offset-4";

/** The settings' own pages, between which changes stay. */
const SETTINGS_PAGES = /^\/admin\/settings(\/|$)/;

/** The page open under /admin/settings: a group's slug, the history's, or empty for the overview. */
function useOpenPage(): string {
  return useLocation({
    select: (location) =>
      location.pathname.replace(/^\/admin\/settings\/?/, "").split("/")[0] ?? "",
  });
}

function without<T>(record: Readonly<Record<string, T>>, key: string): Record<string, T> {
  return Object.fromEntries(Object.entries(record).filter(([name]) => name !== key));
}

/**
 * Admin > Settings: a menu of the overview, a page for each group of settings and the
 * history, with a search across every setting, beside the page open. Changes collect across
 * the pages, the menu marking those that hold some, until saved together; the server takes
 * all of them or none, and names each one it refused, at its setting and, for those on
 * other pages, at the foot of this one. Leaving the settings, or the app, with changes not
 * saved asks first.
 */
export function SettingsLayout() {
  const settings = useQuery(settingsQuery);
  const save = useUpdateSettings();
  const [drafts, setDrafts] = useState<Drafts>({});
  // Refusals by key: the page's own, before sending, and the server's. Each stays until its
  // setting changes, so fixing one leaves the rest, on other pages too, marked.
  const [localProblems, setLocalProblems] = useState<Record<string, string>>({});
  const [serverProblems, setServerProblems] = useState<Record<string, string>>({});
  const open = useOpenPage();
  const list = settings.data?.settings;
  const groups = useMemo(() => groupSettings(list ?? []), [list]);
  const pending = Object.keys(drafts).length;
  const leaving = useBlocker({
    shouldBlockFn: ({ next }) => pending > 0 && !SETTINGS_PAGES.test(next.pathname),
    enableBeforeUnload: () => pending > 0,
    withResolver: true,
  });

  const setDraft = (setting: Setting, value: unknown) => {
    save.reset();
    setLocalProblems((problems) => without(problems, setting.key));
    setServerProblems((problems) => without(problems, setting.key));
    setDrafts((current) =>
      value === undefined || (value !== null && sameValue(setting, value))
        ? without(current, setting.key)
        : { ...current, [setting.key]: value },
    );
  };

  const submit = () => {
    const changes: Record<string, unknown> = {};
    const problems: Record<string, string> = {};
    for (const setting of list ?? []) {
      if (!(setting.key in drafts)) {
        continue;
      }
      const draft = drafts[setting.key];
      if (setting.kind === "integer" && draft !== null) {
        const text = String(draft).trim();
        if (!/^-?\d+$/.test(text)) {
          problems[setting.key] = strings.validation.integer;
          continue;
        }
        changes[setting.key] = Number(text);
      } else {
        changes[setting.key] = draft;
      }
    }
    setLocalProblems(problems);
    if (Object.keys(problems).length > 0) {
      return;
    }
    save.mutate(changes, {
      onSuccess: () => {
        setDrafts({});
        setServerProblems({});
      },
      onError: (error) =>
        setServerProblems(
          error instanceof ApiError
            ? Object.fromEntries(error.problems.map((problem) => [problem.key, problem.message]))
            : {},
        ),
    });
  };

  const problemFor = (key: string): string | undefined => localProblems[key] ?? serverProblems[key];
  const problems = [
    ...Object.entries(localProblems),
    ...Object.entries(serverProblems).filter(([key]) => !(key in localProblems)),
  ].map(([key, message]) => ({ key, message }));
  const refused = hasCode(save.error, "invalid_settings") || problems.length > 0;
  const elsewhere = problems.filter((problem) => groupOf(groups, problem.key)?.slug !== open);

  const marks = (group: SettingsGroup) => ({
    unsaved: group.settings.filter((setting) => setting.key in drafts).length,
    problems: group.settings.filter((setting) => problemFor(setting.key) !== undefined).length,
  });

  const askToLeave = (
    <ConfirmDialog
      open={leaving.status === "blocked"}
      title={copy.leave.title}
      description={copy.leave.lede(pending)}
      confirm={copy.leave.confirm}
      onConfirm={() => leaving.proceed?.()}
      onCancel={() => leaving.reset?.()}
    />
  );

  if (settings.isPending) {
    return <Loading />;
  }
  if (settings.isError) {
    // The changes outlive a failed reading of the settings, so leaving still asks about them.
    return (
      <>
        <ErrorNotice
          error={settings.error}
          retrying={settings.isFetching}
          onRetry={() => void settings.refetch()}
        />
        {askToLeave}
      </>
    );
  }

  const state: SettingsState = { list: settings.data, groups, drafts, setDraft, problemFor };

  return (
    <div className="grid gap-6 md:grid-cols-[13rem_minmax(0,1fr)] md:items-start md:gap-8">
      <SettingsMenu groups={groups} open={open} marks={marks} />
      {askToLeave}

      <div className="grid min-w-0 gap-6">
        <SettingsContext value={state}>
          <Outlet />
        </SettingsContext>

        {(pending > 0 || save.isError || save.isSuccess || refused) && (
          <div className="sticky bottom-0 -mx-2 grid gap-3 border-t border-border bg-background/95 px-2 pt-3 safe-bottom-3">
            {refused && (
              <Alert tone="error" live="assertive">
                <p className="text-foreground">
                  {elsewhere.length > 0 ? copy.invalidElsewhere : copy.invalid}
                </p>
                {elsewhere.length > 0 && (
                  <ul className="grid gap-1">
                    {elsewhere.map((problem) => (
                      <ProblemElsewhere
                        key={problem.key}
                        groups={groups}
                        settingKey={problem.key}
                        message={problem.message}
                      />
                    ))}
                  </ul>
                )}
              </Alert>
            )}
            {save.isError && !refused && <ErrorNotice error={save.error} />}
            <div className="flex flex-wrap items-center gap-3">
              <output className="mr-auto block text-sm text-muted-foreground">
                {pending > 0 ? copy.unsaved(pending) : save.isSuccess ? copy.saved : ""}
              </output>
              {pending > 0 && (
                <>
                  <Button
                    variant="ghost"
                    onClick={() => {
                      save.reset();
                      setLocalProblems({});
                      setServerProblems({});
                      setDrafts({});
                    }}
                  >
                    {copy.discard}
                  </Button>
                  <Button disabled={save.isPending} onClick={submit}>
                    {save.isPending ? copy.saving : copy.save}
                  </Button>
                </>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

type ProblemElsewhereProps = {
  groups: readonly SettingsGroup[];
  settingKey: string;
  message: string;
};

/** A refusal of a setting on another page, linked to it there. */
function ProblemElsewhere({ groups, settingKey, message }: ProblemElsewhereProps) {
  const group = groupOf(groups, settingKey);
  const setting = group?.settings.find((candidate) => candidate.key === settingKey);
  return (
    <li>
      {group && setting ? (
        <Link
          to="/admin/settings/$group"
          params={{ group: group.slug }}
          hash={settingKey}
          className={link}
        >
          {copy.problemAt(setting.label, group.title)}
        </Link>
      ) : (
        <span className="font-mono">{settingKey}</span>
      )}
      : {message}
    </li>
  );
}
