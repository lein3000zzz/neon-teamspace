import { useQuery } from "@tanstack/react-query";
import { CircleAlert } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import type { Scope } from "@/api/account";
import { useNarrowApp, type ConnectedApp, type NarrowApp } from "@/api/oauth";
import { workspacesQuery } from "@/api/workspaces";
import { ErrorNotice, Loading } from "@/components/feedback/error-notice";
import { CheckboxField, RadioField } from "@/components/forms/field";
import { HueDot } from "@/components/nodes/hue-dot";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { strings } from "@/lib/strings";

const copy = strings.account.apps;

/** The scopes in the order the page lists them. */
const SCOPES: readonly Scope[] = ["read", "write", "admin"];

/** How far an app may keep reaching: full access, every workspace, or some. */
type Keep = "full" | "all" | "some";

/** A workspace an app may keep, by name, with whether the person is in it now. */
type Kept = { id: string; name: string; hue?: number; connected_by_in: boolean };

/**
 * The workspaces an app names: those of its access, or its one workspace for a
 * server that lists none there.
 */
export function namedWorkspaces(app: ConnectedApp): Kept[] {
  if (app.access.workspaces.length > 0) {
    return app.access.workspaces;
  }
  return app.workspace
    ? [{ ...app.workspace, connected_by_in: app.connected_by_in_workspace }]
    : [];
}

/** How far an app reaches now. */
function keepOf(app: ConnectedApp): Keep {
  if (app.access.level === "full") {
    return "full";
  }
  return app.access.all_workspaces ? "all" : "some";
}

/** The choices narrower than or the same as what an app has. */
function narrower(had: Keep): Keep[] {
  switch (had) {
    case "full":
      return ["full", "all", "some"];
    case "all":
      return ["all", "some"];
    case "some":
      return ["some"];
  }
}

/**
 * Narrows what a connected app may do: its access to the same or less, and
 * any of its scopes but read unticked. It offers nothing wider: giving an app
 * more goes through the consent page, which the app opens. An agent's app, or
 * one in a single workspace, narrows its scopes alone.
 */
export function ChangeAccessDialog({
  app,
  onClose,
  onChanged,
}: {
  app: ConnectedApp;
  onClose: () => void;
  onChanged: () => void;
}) {
  const narrow = useNarrowApp();
  const had = keepOf(app);
  const named = namedWorkspaces(app);
  const single = app.identity.kind !== "human" || (had === "some" && named.length === 1);
  const [keep, setKeep] = useState<Keep>(had);
  const [ticked, setTicked] = useState<Set<string>>(
    () => new Set(had === "some" ? named.map((workspace) => workspace.id) : []),
  );
  const [scopes, setScopes] = useState<Set<Scope>>(() => new Set(app.scopes));
  const theirs = useQuery({ ...workspacesQuery, enabled: had !== "some" && !single });
  const levelId = useId();
  const missingId = useId();
  const name = app.client.name;

  // The workspaces it may keep: its own, or, narrowing from every workspace or full access,
  // those the person is in now.
  const candidates: Kept[] =
    had === "some"
      ? named
      : (theirs.data?.workspaces ?? []).map((workspace) => ({
          id: workspace.id,
          name: workspace.name,
          hue: workspace.hue,
          connected_by_in: true,
        }));
  const missing = !single && keep === "some" && ticked.size === 0;
  const kept = SCOPES.filter((scope) => app.scopes.includes(scope));

  const tick = (id: string, on: boolean) =>
    setTicked((current) => {
      const next = new Set(current);
      if (on) {
        next.add(id);
      } else {
        next.delete(id);
      }
      return next;
    });
  const toggle = (scope: Scope, on: boolean) =>
    setScopes((current) => {
      const next = new Set(current);
      if (on) {
        next.add(scope);
      } else {
        next.delete(scope);
      }
      return next;
    });

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (missing) {
      return;
    }
    const chosen = kept.filter((scope) => scope === "read" || scopes.has(scope));
    let body: NarrowApp;
    if (single) {
      body = {
        access: "workspaces",
        workspace_ids: named.map((workspace) => workspace.id),
        scopes: chosen,
      };
    } else if (keep === "full") {
      body = { access: "full", scopes: chosen };
    } else if (keep === "all") {
      body = { access: "workspaces", all_workspaces: true, scopes: chosen };
    } else {
      body = {
        access: "workspaces",
        workspace_ids: candidates
          .filter((workspace) => ticked.has(workspace.id))
          .map((workspace) => workspace.id),
        scopes: chosen,
      };
    }
    narrow.mutate({ id: app.id, body }, { onSuccess: onChanged });
  };

  const hints: Record<Keep, string> = {
    full: copy.keepFullHint,
    all: copy.keepAllHint,
    some: copy.keepSomeHint,
  };
  const labels: Record<Keep, string> = {
    full: copy.keepFull,
    all: copy.keepAll,
    some: copy.keepSome,
  };
  const choices = narrower(had);
  const workspaceList = keep === "some" && (
    <fieldset
      className={choices.length > 1 ? "ml-7 grid gap-1" : "grid gap-1"}
      {...(missing ? { "aria-describedby": missingId } : {})}
    >
      <legend className="mb-1 text-sm font-medium">{copy.workspaces}</legend>
      {had !== "some" && theirs.isPending && <Loading />}
      {had !== "some" && theirs.isError && <ErrorNotice error={theirs.error} />}
      {had !== "some" && theirs.isSuccess && candidates.length === 0 && (
        <p className="text-xs text-muted-foreground">{copy.noneOfYours}</p>
      )}
      <div className="grid max-h-[calc(var(--tap)*8)] gap-1 overflow-y-auto overscroll-contain">
        {candidates.map((workspace) => (
          <CheckboxField
            key={workspace.id}
            label={
              <span className="flex items-center gap-2">
                {workspace.hue !== undefined && <HueDot hue={workspace.hue} className="size-1.5" />}
                <span>
                  {workspace.name}
                  {!workspace.connected_by_in && (
                    <>
                      {" "}
                      <span className="text-muted-foreground">{copy.leftIt}</span>
                    </>
                  )}
                </span>
              </span>
            }
            checked={ticked.has(workspace.id)}
            disabled={narrow.isPending}
            onCheckedChange={(on) => tick(workspace.id, on)}
          />
        ))}
      </div>
      {missing && (
        <p id={missingId} className="flex items-start gap-1.5 text-sm text-bad">
          <CircleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
          {copy.chooseOne}
        </p>
      )}
    </fieldset>
  );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) {
          onClose();
        }
      }}
    >
      <DialogContent closeLabel={copy.close}>
        <DialogTitle>{copy.changeTitle(name)}</DialogTitle>
        <DialogDescription>{copy.changeLede}</DialogDescription>
        <form className="grid gap-4" onSubmit={submit} noValidate>
          {single ? (
            named[0] && <p className="text-sm">{copy.onlyIn(named[0].name)}</p>
          ) : choices.length > 1 ? (
            <fieldset className="grid gap-2">
              <legend className="mb-1 text-sm font-medium">{copy.access}</legend>
              {choices.map((choice) => (
                <RadioField
                  key={choice}
                  name={levelId}
                  label={labels[choice]}
                  hint={hints[choice]}
                  checked={keep === choice}
                  disabled={narrow.isPending}
                  onChoose={() => setKeep(choice)}
                />
              ))}
              {workspaceList}
            </fieldset>
          ) : (
            workspaceList
          )}

          <fieldset className="grid gap-1">
            <legend className="mb-1 text-sm font-medium">{copy.scopes}</legend>
            {kept.map((scope) => (
              <CheckboxField
                key={scope}
                label={strings.consent.scopeNames[scope]}
                checked={scope === "read" || scopes.has(scope)}
                disabled={scope === "read" || narrow.isPending}
                onCheckedChange={(on) => toggle(scope, on)}
              />
            ))}
          </fieldset>

          <p className="text-sm text-muted-foreground">{copy.widenHint}</p>

          {narrow.isError && <ErrorNotice error={narrow.error} />}

          <DialogFooter>
            <DialogClose asChild>
              <Button type="button" variant="outline">
                {strings.confirm.cancel}
              </Button>
            </DialogClose>
            <Button
              type="submit"
              disabled={narrow.isPending || missing}
              {...(missing ? { "aria-describedby": missingId } : {})}
            >
              {narrow.isPending ? copy.saving : copy.save}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
