import { Link, Navigate, useLocation } from "@tanstack/react-router";
import { useEffect, useId } from "react";
import { strings } from "@/lib/strings";
import { MailStatusPanel } from "../mail-status";
import { useSettings } from "./context";
import { rowId } from "./groups";
import { focusSetting, SettingRow } from "./setting-row";

const copy = strings.admin.settings;

const link = "text-foreground underline underline-offset-4";

/**
 * A group's settings in one panel, at /admin/settings/{slug}: the mail status and its test
 * mail on Mail's. A link to #{key} brings the setting into view, its control focused, or the
 * row where the control is disabled. An address no group has leads back to the overview.
 */
export function SettingsGroupPage({ slug }: { slug: string }) {
  const { list, groups, drafts, setDraft, problemFor } = useSettings();
  const group = groups.find((candidate) => candidate.slug === slug);
  const hash = useLocation({ select: (location) => location.hash });
  const headingId = useId();
  const found = group?.settings.some((setting) => setting.key === hash) === true;

  useEffect(() => {
    if (!found) {
      return;
    }
    const row = document.getElementById(rowId(hash));
    if (row !== null) {
      row.scrollIntoView({ block: "center" });
      focusSetting(row);
    }
  }, [found, hash]);

  if (group === undefined) {
    return <Navigate to="/admin/settings" replace />;
  }

  return (
    <section
      aria-labelledby={headingId}
      className="grid gap-6 rounded-lg border border-border bg-card p-4 sm:p-6"
    >
      <h2 id={headingId} className="text-base font-semibold">
        {group.title}
      </h2>
      {slug === "mail" && <MailStatusPanel mail={list.mail} />}
      {slug === "updates" && (
        <p className="-mt-3 text-sm text-muted-foreground">
          {copy.updatesOnOverview}{" "}
          <Link to="/admin/settings" className={link}>
            {copy.overviewLink}
          </Link>
          .
        </p>
      )}
      <ul className="grid gap-8">
        {group.settings.map((setting) => (
          <SettingRow
            key={setting.key}
            setting={setting}
            hasDraft={setting.key in drafts}
            draft={drafts[setting.key]}
            problem={problemFor(setting.key)}
            onChange={(value) => setDraft(setting, value)}
          />
        ))}
      </ul>
    </section>
  );
}
