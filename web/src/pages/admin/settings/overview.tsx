import { Link } from "@tanstack/react-router";
import type { Setting } from "@/api/admin";
import { Chip } from "@/components/nodes/chip";
import { KeyValueList, KeyValueRow } from "@/components/nodes/key-value";
import { PageSection } from "@/components/settings/page-section";
import { strings } from "@/lib/strings";
import { UpdatesPanel } from "../updates-panel";
import { useSettings } from "./context";
import type { SettingsGroup } from "./groups";

const copy = strings.admin.settings;

const link = "text-foreground underline underline-offset-4";

/** The docs' pages this one points to, served beside the app. */
const SECRET_KEYS_DOCS = "/docs/self-hosting/configuration/#secret-keys";
const REFERENCE_DOCS = "/docs/reference/settings/";

const card =
  "grid h-full content-start gap-1 rounded-lg border border-border bg-card p-4 text-sm transition-colors hover:border-primary";

/**
 * /admin/settings itself: the version and updates, then what matters at a glance, such as
 * whether mail can go and whether a secret key is set, then each group with what is set
 * there, and the history.
 */
export function SettingsOverview() {
  const { list, groups, drafts } = useSettings();
  const value = (key: string) => list.settings.find((setting) => setting.key === key)?.value;
  const saved = list.settings.filter((setting) => setting.source === "database").length;
  const pinned = list.settings.filter((setting) => setting.pinned).length;
  const registration = String(value("auth.registration") ?? "");
  const storage = String(value("attachments.storage") ?? "");

  return (
    <div className="grid gap-10 [&>:first-child]:border-t-0 [&>:first-child]:pt-0">
      <UpdatesPanel />

      <PageSection title={copy.glance.title} hint={copy.glance.hint}>
        <KeyValueList className="text-sm">
          <KeyValueRow label={copy.glance.mail}>
            <span className="grid justify-items-start gap-1">
              <Chip tone={list.mail.configured ? "strong" : "default"}>
                {list.mail.configured ? copy.mail.ready : copy.mail.notReady}
              </Chip>
              {!list.mail.configured && list.mail.problem && (
                <span className="text-muted-foreground">
                  {copy.mail.missing(list.mail.problem)}
                </span>
              )}
              <Link to="/admin/settings/$group" params={{ group: "mail" }} className={link}>
                {copy.glance.mailLink}
              </Link>
            </span>
          </KeyValueRow>
          <KeyValueRow label={copy.glance.secretKey}>
            {list.secret_key_configured ? (
              copy.glance.secretKeySet
            ) : (
              <span className="grid justify-items-start gap-1">
                <span>{copy.glance.secretKeyMissing}</span>
                <a href={SECRET_KEYS_DOCS} target="_blank" rel="noreferrer" className={link}>
                  {copy.glance.secretKeyDocs}
                </a>
              </span>
            )}
          </KeyValueRow>
          {registration !== "" && (
            <KeyValueRow label={copy.glance.registration}>
              {copy.glance.registrations[registration] ?? registration}
            </KeyValueRow>
          )}
          {storage !== "" && (
            <KeyValueRow label={copy.glance.storage}>
              {copy.glance.storages[storage] ?? storage}
            </KeyValueRow>
          )}
          <KeyValueRow label={copy.glance.saved}>{copy.glance.savedCount(saved)}</KeyValueRow>
          <KeyValueRow label={copy.glance.pinned}>{copy.glance.pinnedCount(pinned)}</KeyValueRow>
        </KeyValueList>
      </PageSection>

      <PageSection title={copy.pages.title} hint={copy.hint}>
        <ul className="grid gap-3 sm:grid-cols-2">
          {groups.map((group) => (
            <li key={group.slug}>
              <GroupCard group={group} unsaved={unsavedIn(group, drafts)} />
            </li>
          ))}
          <li>
            <Link to="/admin/settings/history" className={card}>
              <span className="font-medium text-foreground">{copy.history}</span>
              <span className="text-muted-foreground">{copy.pages.history}</span>
            </Link>
          </li>
        </ul>
        <p className="text-sm text-muted-foreground">
          {copy.reference}{" "}
          <a href={REFERENCE_DOCS} target="_blank" rel="noreferrer" className={link}>
            {copy.referenceLink}
          </a>
          .
        </p>
      </PageSection>
    </div>
  );
}

function unsavedIn(group: SettingsGroup, drafts: Readonly<Record<string, unknown>>): number {
  return group.settings.filter((setting) => setting.key in drafts).length;
}

/** A group's card: how many settings it holds, and how many are saved or pinned. */
function GroupCard({ group, unsaved }: { group: SettingsGroup; unsaved: number }) {
  const count = (test: (setting: Setting) => boolean) => group.settings.filter(test).length;
  const saved = count((setting) => setting.source === "database");
  const pinned = count((setting) => setting.pinned);
  const summary = [
    copy.pages.count(group.settings.length),
    saved > 0 ? copy.pages.saved(saved) : undefined,
    pinned > 0 ? copy.pages.pinned(pinned) : undefined,
  ]
    .filter((part) => part !== undefined)
    .join(" · ");

  return (
    <Link to="/admin/settings/$group" params={{ group: group.slug }} className={card}>
      <span className="font-medium text-foreground">{group.title}</span>
      <span className="text-muted-foreground">{summary}</span>
      {unsaved > 0 && (
        <Chip tone="strong" className="mt-1 justify-self-start">
          {copy.unsavedNote(unsaved)}
        </Chip>
      )}
    </Link>
  );
}
