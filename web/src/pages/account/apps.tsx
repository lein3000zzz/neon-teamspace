import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { connectedAppsQuery, useDisconnectApp, type ConnectedApp } from "@/api/oauth";
import { ConfirmDialog } from "@/components/feedback/confirm-dialog";
import { ErrorNotice, Loading } from "@/components/feedback/error-notice";
import { Chip, ChipList } from "@/components/nodes/chip";
import { KeyValueList, KeyValueRow } from "@/components/nodes/key-value";
import { PersonLabel } from "@/components/people/person-label";
import { ItemActions, ItemCard, PageSection } from "@/components/settings/page-section";
import { Button } from "@/components/ui/button";
import { formatDateTime } from "@/lib/format";
import { strings, type AppReach } from "@/lib/strings";
import { ChangeAccessDialog, namedWorkspaces } from "./change-access-dialog";

const copy = strings.account.apps;

/**
 * The apps the person connected over OAuth, as them or as one of their
 * agents, each with how far it reaches, what it may do and when it was last
 * used, narrowing what each may do and disconnecting each.
 */
export function ConnectedAppsPage() {
  const apps = useQuery(connectedAppsQuery);
  const [done, setDone] = useState<string>();

  return (
    <PageSection title={copy.title} hint={copy.hint}>
      <output className="block text-sm text-muted-foreground empty:hidden">{done ?? ""}</output>
      {apps.isPending && <Loading />}
      {apps.isError && (
        <ErrorNotice
          error={apps.error}
          retrying={apps.isFetching}
          onRetry={() => void apps.refetch()}
        />
      )}
      {apps.data?.length === 0 && <p className="text-sm text-muted-foreground">{copy.none}</p>}
      {apps.data && apps.data.length > 0 && (
        <ul className="grid gap-3">
          {apps.data.map((app) => (
            <AppCard key={app.id} app={app} onDone={setDone} />
          ))}
        </ul>
      )}
    </PageSection>
  );
}

/** How far an app reaches, as its buttons' names say. */
function reachOf(app: ConnectedApp): AppReach {
  if (app.access.level === "full") {
    return { kind: "full" };
  }
  if (app.access.all_workspaces) {
    return { kind: "all" };
  }
  return {
    kind: "some",
    names: namedWorkspaces(app)
      .map((workspace) => workspace.name)
      .join(", "),
  };
}

/**
 * How far an app reaches: full access, marked as the powerful one, every
 * workspace, or the workspaces it names, each the person left marked so.
 */
function AccessValue({ app }: { app: ConnectedApp }) {
  if (app.access.level === "full") {
    return <Chip tone="caution">{copy.fullAccess}</Chip>;
  }
  if (app.access.all_workspaces) {
    return copy.allWorkspaces;
  }
  const named = namedWorkspaces(app);
  return (
    <span>
      {named.map((workspace, index) => (
        <span key={workspace.id}>
          {index > 0 && ", "}
          {workspace.name}
          {!workspace.connected_by_in && (
            <span className="text-muted-foreground"> {copy.leftIt}</span>
          )}
        </span>
      ))}
    </span>
  );
}

function AppCard({ app, onDone }: { app: ConnectedApp; onDone: (message: string) => void }) {
  const disconnect = useDisconnectApp();
  const [confirming, setConfirming] = useState(false);
  const [changing, setChanging] = useState(false);
  const name = app.client.name;
  const reach = reachOf(app);
  const actsAs = app.identity.kind === "human" ? copy.you : app.identity.display_name;
  const several = namedWorkspaces(app).length > 1;

  return (
    <ItemCard aria-label={name}>
      <div className="grid gap-2">
        <p className="font-medium">{name}</p>
        <ChipList aria-label={copy.scopes}>
          {app.scopes.map((scope) => (
            <Chip key={scope}>{strings.consent.scopeNames[scope]}</Chip>
          ))}
        </ChipList>
        {!app.connected_by_in_workspace && (
          <p className="text-sm text-muted-foreground">
            <Chip>{copy.stopped}</Chip> {several ? copy.stoppedHintSeveral : copy.stoppedHint}
          </p>
        )}
        <KeyValueList className="text-sm">
          <KeyValueRow label={copy.access}>
            <AccessValue app={app} />
          </KeyValueRow>
          <KeyValueRow label={copy.actsAs}>
            {app.identity.kind === "human" ? copy.you : <PersonLabel person={app.identity} />}
          </KeyValueRow>
          <KeyValueRow label={copy.connected}>{formatDateTime(app.created_at)}</KeyValueRow>
          <KeyValueRow label={copy.lastUsed}>
            {app.last_used_at ? formatDateTime(app.last_used_at) : copy.never}
          </KeyValueRow>
        </KeyValueList>
        {disconnect.isError && <ErrorNotice error={disconnect.error} />}
      </div>
      <ItemActions>
        <Button
          variant="outline"
          size="sm"
          disabled={disconnect.isPending}
          aria-label={copy.changeLabel(name, reach, actsAs)}
          onClick={() => setChanging(true)}
        >
          {copy.change}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={disconnect.isPending}
          aria-label={copy.disconnectLabel(name, reach, actsAs)}
          onClick={() => setConfirming(true)}
        >
          {copy.disconnect}
        </Button>
      </ItemActions>
      {changing && (
        <ChangeAccessDialog
          app={app}
          onClose={() => setChanging(false)}
          onChanged={() => {
            setChanging(false);
            onDone(copy.changed(name));
          }}
        />
      )}
      <ConfirmDialog
        open={confirming}
        title={copy.disconnectTitle(name)}
        description={copy.disconnectLede}
        confirm={copy.disconnect}
        onCancel={() => setConfirming(false)}
        onConfirm={() => {
          setConfirming(false);
          disconnect.mutate(app.id, { onSuccess: () => onDone(copy.disconnected(name)) });
        }}
      />
    </ItemCard>
  );
}
