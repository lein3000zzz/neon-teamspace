import { useQuery } from "@tanstack/react-query";
import { Link, useSearch } from "@tanstack/react-router";
import { cn } from "cn";
import { CircleAlert, TriangleAlert } from "lucide-react";
import { useId, useState } from "react";
import { meQuery, type Scope } from "@/api/account";
import { ApiError } from "@/api/errors";
import {
  AUTHORIZATION_PARAMS,
  consentQuery,
  useApprove,
  useDeny,
  type AccessLevel,
  type ApproveConsent,
  type AuthorizationParams,
  type ConsentInfo,
  type ConsentOption,
  type PersonAccessOffer,
} from "@/api/oauth";
import type { Agent } from "@/api/agents";
import { AuthCard, authLink } from "@/components/auth/auth-layout";
import { ErrorNotice, Loading } from "@/components/feedback/error-notice";
import { CheckboxField, RadioField } from "@/components/forms/field";
import { HueDot } from "@/components/nodes/hue-dot";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { lastWorkspaceId } from "@/lib/last-workspace";
import { leaveFor } from "@/lib/leave";
import { strings } from "@/lib/strings";

const copy = strings.consent;

/** The scopes in the order the page lists them. */
const SCOPES: readonly Scope[] = ["read", "write", "admin"];

/** Past this many workspaces, the list scrolls inside the card. */
const LONG_LIST = 8;

/** Whom the client acts as: the person, or one of their agents, in its workspace. */
type ActAs = { kind: "person" } | { kind: "agent"; id: string; workspaceId: string };

/** An agent the client may act as, with the workspace it works in. */
type AgentOption = { agent: Agent; workspace: ConsentOption };

/**
 * Where an OAuth client's authorization request lands: the person signed in
 * chooses whom the client acts as, how far it reaches and its scopes, then
 * allows or denies it, and the browser goes back to the client either way. A
 * request that does not hold shows its problem, and never goes back to the
 * client on its own: anyone may register one, with any address.
 */
export function ConsentPage() {
  const search = useSearch({ from: "/_auth/oauth/consent" });
  if (search.error !== undefined) {
    return <RequestProblem code={search.error} />;
  }
  const request: AuthorizationParams = {};
  for (const key of AUTHORIZATION_PARAMS) {
    const value = search[key];
    if (value !== undefined) {
      request[key] = value;
    }
  }
  return <Consent request={request} />;
}

function Consent({ request }: { request: AuthorizationParams }) {
  const consent = useQuery(consentQuery(request));

  if (consent.isPending) {
    return (
      <AuthCard title={copy.loadingTitle}>
        <Loading label={copy.loading} />
      </AuthCard>
    );
  }
  if (consent.isError) {
    const { error } = consent;
    if (error instanceof ApiError && error.status === 400) {
      return <RequestProblem code={error.code} />;
    }
    return (
      <AuthCard title={copy.loadingTitle}>
        <ErrorNotice
          error={error}
          retrying={consent.isFetching}
          onRetry={() => void consent.refetch()}
        />
      </AuthCard>
    );
  }
  return <ConsentForm request={request} consent={consent.data} />;
}

/** A request that does not hold, named by its problem's code alone. */
function RequestProblem({ code }: { code: string }) {
  return (
    <AuthCard
      title={copy.problemTitle}
      lede={copy.problems[code] ?? copy.unknownProblem}
      footer={
        <>
          <p>{copy.problemFooter}</p>
          <p>
            <Link to="/" className={authLink}>
              {copy.home}
            </Link>
          </p>
        </>
      }
    />
  );
}

/** The person's agents that work, across their workspaces, which the client may act as. */
function agentOptions(workspaces: readonly ConsentOption[]): AgentOption[] {
  return workspaces.flatMap((workspace) =>
    workspace.agents_on ? workspace.agents.map((agent) => ({ agent, workspace })) : [],
  );
}

/** The first identity offered: the person, else their first agent. */
function firstIdentity(
  offer: PersonAccessOffer | undefined,
  agents: readonly AgentOption[],
): ActAs | undefined {
  if (offer !== undefined) {
    return { kind: "person" };
  }
  const first = agents[0];
  return first === undefined
    ? undefined
    : { kind: "agent", id: first.agent.id, workspaceId: first.workspace.id };
}

/**
 * The workspace ticked to start with: the one the person used last in this
 * browser, when it is among theirs, else the first by name.
 */
function startingWorkspaces(
  workspaces: readonly ConsentOption[],
  userId: string | undefined,
): Set<string> {
  const last = userId === undefined ? undefined : lastWorkspaceId(userId);
  const start = workspaces.find((workspace) => workspace.id === last) ?? workspaces[0];
  return new Set(start === undefined ? [] : [start.id]);
}

/**
 * The scopes ticked to start with, or again after the identity or the access
 * changes: those the client asked for, or read and write when it asked for
 * none. Read always, as every connection reads. The page shows and sends those
 * of them the choice offers.
 */
function startingScopes(asked: readonly Scope[]): Set<Scope> {
  const wanted: readonly Scope[] = asked.length === 0 ? ["read", "write"] : asked;
  return new Set<Scope>(["read", ...wanted]);
}

/** What the person has chosen to reach, acting as themselves. */
type Reach = { level: AccessLevel; all: boolean; ticked: ReadonlySet<string> };

/**
 * The scopes offered acting as the person with `reach`: read and write always,
 * and admin as the server offers it. With some workspaces, admin comes when
 * the person owns or administers one of those ticked; the server checks again.
 */
function personScopes(
  offer: PersonAccessOffer,
  workspaces: readonly ConsentOption[],
  reach: Reach,
): Scope[] {
  if (reach.level === "full") {
    return offer.full_access_scopes ?? [];
  }
  if (reach.all) {
    return offer.all_workspaces_scopes;
  }
  const manages = workspaces.some(
    (workspace) => reach.ticked.has(workspace.id) && workspace.person_scopes?.includes("admin"),
  );
  return SCOPES.filter((scope) => scope !== "admin" || manages);
}

/** What the admin scope does with the access chosen. */
function adminHint(reach: Reach, instanceAdmin: boolean): string {
  if (reach.level === "full") {
    return instanceAdmin ? copy.adminHints.fullInstance : copy.adminHints.full;
  }
  return reach.all ? copy.adminHints.all : copy.adminHints.some;
}

/** Why no agent is offered, when none is; nothing when one is. */
function agentsNote(workspaces: readonly ConsentOption[], agents: readonly AgentOption[]): string {
  if (agents.length > 0 || workspaces.length === 0) {
    return "";
  }
  if (workspaces.some((workspace) => workspace.agents_on)) {
    return copy.noAgents;
  }
  if (workspaces.every((workspace) => workspace.role === "guest")) {
    return copy.agentsGuest;
  }
  return copy.agentsOff;
}

function ConsentForm({ request, consent }: { request: AuthorizationParams; consent: ConsentInfo }) {
  const me = useQuery(meQuery);
  const approve = useApprove();
  const deny = useDeny();
  const offer = consent.person_access ?? undefined;
  const workspaces = consent.workspaces;
  const agents = agentOptions(workspaces);
  const [actAs, setActAs] = useState(() => firstIdentity(offer, agents));
  const [level, setLevel] = useState<AccessLevel>("workspaces");
  const [all, setAll] = useState(workspaces.length === 0);
  const [ticked, setTicked] = useState(() => startingWorkspaces(workspaces, me.data?.id));
  const [scopes, setScopes] = useState(() => startingScopes(consent.requested_scopes));
  const [leaving, setLeaving] = useState(false);
  const actAsId = useId();
  const accessId = useId();
  const name = consent.client.name;
  const busy = approve.isPending || deny.isPending || leaving;

  const go = ({ redirect_to }: { redirect_to: string }) => {
    setLeaving(true);
    leaveFor(redirect_to);
  };

  if (leaving) {
    return (
      <AuthCard title={copy.leavingTitle} lede={copy.leavingLede(consent.redirect_host)}>
        <Loading />
      </AuthCard>
    );
  }
  if (actAs === undefined) {
    return (
      <AuthCard
        title={copy.noWorkspaceTitle}
        lede={copy.noWorkspaceLede}
        footer={<DenyLine busy={busy} onDeny={() => deny.mutate(request, { onSuccess: go })} />}
      >
        {deny.isError && <ErrorNotice error={deny.error} />}
      </AuthCard>
    );
  }

  const reach: Reach = { level, all, ticked };
  const asAgent = actAs.kind === "agent" ? actAs : undefined;
  const agentWorkspace = workspaces.find((workspace) => workspace.id === asAgent?.workspaceId);
  const offered: Scope[] =
    asAgent !== undefined
      ? (agentWorkspace?.agent_scopes ?? [])
      : offer === undefined
        ? []
        : personScopes(offer, workspaces, reach);
  const noWorkspace = asAgent === undefined && level === "workspaces" && !all && ticked.size === 0;
  const full = asAgent === undefined && level === "full";

  const chooseIdentity = (next: ActAs) => {
    setActAs(next);
    setScopes(startingScopes(consent.requested_scopes));
  };
  const chooseLevel = (next: AccessLevel) => {
    setLevel(next);
    setScopes(startingScopes(consent.requested_scopes));
  };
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
  const allow = () => {
    if (noWorkspace) {
      return;
    }
    const chosen = offered.filter((scope) => scope === "read" || scopes.has(scope));
    let body: ApproveConsent;
    if (asAgent !== undefined) {
      body = { request, workspace_id: asAgent.workspaceId, agent_id: asAgent.id, scopes: chosen };
    } else if (level === "full") {
      body = { request, access: "full", scopes: chosen };
    } else if (all) {
      body = { request, access: "workspaces", all_workspaces: true, scopes: chosen };
    } else {
      const ids = workspaces
        .filter((workspace) => ticked.has(workspace.id))
        .map((workspace) => workspace.id);
      body = { request, access: "workspaces", workspace_ids: ids, scopes: chosen };
    }
    approve.mutate(body, { onSuccess: go });
  };

  const note = agentsNote(workspaces, agents);

  return (
    <AuthCard
      title={copy.title(name)}
      lede={copy.lede(name)}
      footer={
        <>
          <p>{copy.goesTo(consent.redirect_host)}</p>
          {me.data && <p>{copy.signedInAs(me.data.email)}</p>}
          <p>{copy.revokeLater}</p>
        </>
      }
    >
      <Alert live="polite">
        <p className="text-foreground">{copy.named(name)}</p>
      </Alert>

      <fieldset className="grid gap-2" {...(note ? { "aria-describedby": `${actAsId}-note` } : {})}>
        <legend className="mb-1 text-sm font-medium">{copy.actAs}</legend>
        {offer && me.data && (
          <RadioField
            name={actAsId}
            checked={actAs.kind === "person"}
            disabled={busy}
            label={
              <span className="flex items-center gap-2">
                <HueDot hue={me.data.hue} className="size-1.5" />
                {copy.asMe(me.data.display_name)}
              </span>
            }
            hint={copy.asMeHint}
            onChoose={() => chooseIdentity({ kind: "person" })}
          />
        )}
        {agents.map(({ agent, workspace }) => (
          <RadioField
            key={agent.id}
            name={actAsId}
            checked={asAgent?.id === agent.id}
            disabled={busy}
            label={
              <span className="flex items-center gap-2">
                <HueDot hue={agent.hue} className="size-1.5" />
                {copy.asAgent(agent.name, workspace.name)}
              </span>
            }
            hint={copy.asAgentHint}
            onChoose={() =>
              chooseIdentity({ kind: "agent", id: agent.id, workspaceId: workspace.id })
            }
          />
        ))}
        {note && (
          <p id={`${actAsId}-note`} className="text-xs text-muted-foreground">
            {note}
          </p>
        )}
      </fieldset>

      {asAgent === undefined && offer && (
        <fieldset className="grid gap-2">
          <legend className="mb-1 text-sm font-medium">{copy.access}</legend>
          <RadioField
            name={accessId}
            checked={level === "workspaces"}
            disabled={busy}
            label={copy.workspaceAccess}
            hint={copy.workspaceAccessHint}
            onChoose={() => chooseLevel("workspaces")}
          />
          {level === "workspaces" && (
            <WorkspaceChoice
              workspaces={workspaces}
              all={all}
              ticked={ticked}
              busy={busy}
              missingId={`${accessId}-missing`}
              missing={noWorkspace}
              onAll={setAll}
              onTick={tick}
            />
          )}
          {offer.full_access_scopes && (
            <RadioField
              name={accessId}
              checked={level === "full"}
              disabled={busy}
              label={
                <span className="flex items-center gap-2">
                  <TriangleAlert aria-hidden className="size-3.5 text-bad" />
                  {copy.fullAccess}
                </span>
              }
              hint={copy.fullAccessHint}
              onChoose={() => chooseLevel("full")}
            />
          )}
          {full && (
            <Alert tone="caution" live="polite">
              <AlertTitle>{copy.fullAccessTitle}</AlertTitle>
              <AlertDescription>
                <p className="text-foreground">{copy.fullAccessExceptions}</p>
                {offer.instance_admin && <p>{copy.fullAccessAdmin}</p>}
              </AlertDescription>
            </Alert>
          )}
        </fieldset>
      )}

      <fieldset className="grid gap-1">
        <legend className="mb-1 text-sm font-medium">{copy.scopes}</legend>
        {offered.map((scope) => (
          <CheckboxField
            key={scope}
            label={copy.scopeNames[scope]}
            hint={
              scope === "admin" && asAgent === undefined
                ? adminHint(reach, offer?.instance_admin ?? false)
                : copy.scopeHints[scope]
            }
            checked={scope === "read" || scopes.has(scope)}
            disabled={scope === "read" || busy}
            onCheckedChange={(on) => toggle(scope, on)}
          />
        ))}
      </fieldset>

      {approve.isError && <ErrorNotice error={approve.error} />}
      {deny.isError && <ErrorNotice error={deny.error} />}

      <div className="flex gap-2">
        <Button
          variant="outline"
          className="flex-1"
          disabled={busy}
          onClick={() => deny.mutate(request, { onSuccess: go })}
        >
          {deny.isPending ? copy.denying : copy.deny}
        </Button>
        <Button
          className="flex-1"
          disabled={busy || noWorkspace}
          {...(noWorkspace ? { "aria-describedby": `${accessId}-missing` } : {})}
          onClick={allow}
        >
          {approve.isPending ? copy.allowing : full ? copy.allowFull : copy.allow}
        </Button>
      </div>
    </AuthCard>
  );
}

/**
 * The workspaces of workspace access: all of them, now and later, which ticks
 * and locks the list, or those ticked. A person in no workspace yet may still
 * choose all of them, to connect for later.
 */
function WorkspaceChoice({
  workspaces,
  all,
  ticked,
  busy,
  missingId,
  missing,
  onAll,
  onTick,
}: {
  workspaces: readonly ConsentOption[];
  all: boolean;
  ticked: ReadonlySet<string>;
  busy: boolean;
  missingId: string;
  missing: boolean;
  onAll: (on: boolean) => void;
  onTick: (id: string, on: boolean) => void;
}) {
  const noneId = useId();
  const describedBy = [workspaces.length === 0 ? noneId : "", missing ? missingId : ""]
    .filter(Boolean)
    .join(" ");
  return (
    <fieldset
      className="ml-7 grid gap-1"
      {...(describedBy === "" ? {} : { "aria-describedby": describedBy })}
    >
      <legend className="mb-1 text-sm font-medium">{copy.workspaces}</legend>
      <CheckboxField
        label={copy.allWorkspaces}
        hint={copy.allWorkspacesHint}
        checked={all}
        disabled={busy}
        onCheckedChange={onAll}
      />
      {workspaces.length === 0 ? (
        <p id={noneId} className="text-xs text-muted-foreground">
          {copy.noWorkspaceYet}
        </p>
      ) : (
        <div
          className={cn(
            "grid gap-1",
            workspaces.length > LONG_LIST &&
              "max-h-[calc(var(--tap)*8)] overflow-y-auto overscroll-contain rounded-md border border-border px-2",
          )}
        >
          {workspaces.map((workspace) => (
            <CheckboxField
              key={workspace.id}
              label={
                <span className="flex items-center gap-2">
                  <HueDot hue={workspace.hue} className="size-1.5" />
                  {workspace.name}
                </span>
              }
              hint={strings.roles[workspace.role]}
              checked={all || ticked.has(workspace.id)}
              disabled={all || busy}
              onCheckedChange={(on) => onTick(workspace.id, on)}
            />
          ))}
        </div>
      )}
      {missing && (
        <p id={missingId} className="flex items-start gap-1.5 text-sm text-bad">
          <CircleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
          {copy.chooseWorkspace}
        </p>
      )}
    </fieldset>
  );
}

function DenyLine({ busy, onDeny }: { busy: boolean; onDeny: () => void }) {
  return (
    <Button variant="outline" disabled={busy} onClick={onDeny}>
      {busy ? copy.denying : copy.deny}
    </Button>
  );
}
