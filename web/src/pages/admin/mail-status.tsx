import { useQuery } from "@tanstack/react-query";
import { Send } from "lucide-react";
import { useRef, useState, type FormEvent } from "react";
import { settingsQuery, useSendTestMail, type MailStatus } from "@/api/admin";
import { hasCode } from "@/api/errors";
import { errorText } from "@/components/feedback/error-notice";
import { Field } from "@/components/forms/field";
import { Chip, ChipList } from "@/components/nodes/chip";
import { KeyValueList, KeyValueRow } from "@/components/nodes/key-value";
import { useMe } from "@/components/shell/signed-in";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { formatDateTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { emailProblem } from "@/lib/validation";

const copy = strings.admin.settings.mail;

/** How long the panel keeps asking how a test mail went, and how often. */
const WATCH_FOR_MS = 60 * 1000;
const WATCH_EVERY_MS = 2 * 1000;

/** The last delivery and the last failure, to tell when either changes. */
function outcome(mail: MailStatus): string {
  return `${mail.last_sent_at ?? ""} ${mail.last_failure?.at ?? ""}`;
}

/**
 * Whether mail can go, how the mail server took the last mail since the
 * server started, and a test mail to an address the admin picks, their own
 * unless they type another. Mail goes through the job queue, so after a test
 * the settings are read again every few seconds until the status changes, for
 * a minute at most. Whatever keeps a test from going shows at the address, which
 * is marked invalid only when it is the address that is wrong.
 */
export function MailStatusPanel({ mail }: { mail: MailStatus }) {
  const me = useMe();
  const test = useSendTestMail();
  const [to, setTo] = useState(me.email);
  const [problem, setProblem] = useState<string>();
  const input = useRef<HTMLInputElement>(null);
  const [watch, setWatch] = useState<{ from: string; until: number }>();
  useQuery({
    ...settingsQuery,
    enabled: watch !== undefined,
    refetchInterval: (query) => {
      const latest = query.state.data?.mail;
      return watch !== undefined &&
        latest !== undefined &&
        outcome(latest) === watch.from &&
        Date.now() < watch.until
        ? WATCH_EVERY_MS
        : false;
    },
  });

  const failure = mail.last_failure ?? undefined;
  const refused = test.isError ? errorText(test.error) : undefined;
  const badAddress = problem !== undefined || hasCode(test.error, "invalid_email");
  const sendTest = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!mail.configured || test.isPending) {
      return;
    }
    test.reset();
    const found = emailProblem(to);
    setProblem(found);
    if (found !== undefined) {
      input.current?.focus();
      return;
    }
    const from = outcome(mail);
    test.mutate(to.trim(), {
      onSuccess: () => setWatch({ from, until: Date.now() + WATCH_FOR_MS }),
    });
  };

  return (
    <div className="grid gap-3 rounded-lg border border-border bg-card p-4">
      <div className="flex flex-wrap items-center gap-3">
        <h3 className="text-sm font-semibold">{copy.title}</h3>
        <ChipList>
          <Chip tone={mail.configured ? "strong" : "default"}>
            {mail.configured ? copy.ready : copy.notReady}
          </Chip>
        </ChipList>
      </div>
      {!mail.configured && mail.problem && (
        <p className="text-sm text-muted-foreground">{copy.missing(mail.problem)}</p>
      )}
      <KeyValueList className="text-sm">
        <KeyValueRow label={copy.lastSent}>
          {mail.last_sent_at ? formatDateTime(mail.last_sent_at) : copy.noneSent}
        </KeyValueRow>
        <KeyValueRow label={copy.lastFailure}>
          {failure === undefined ? (
            copy.noFailure
          ) : (
            <span className="grid gap-1">
              <span>
                {copy.failedAt(
                  copy.kinds[failure.kind] ?? failure.kind,
                  formatDateTime(failure.at),
                )}
              </span>
              <span className="font-mono text-xs break-all">{failure.error}</span>
              <span className="text-muted-foreground">
                {failure.permanent ? copy.givenUp : copy.retried}
              </span>
            </span>
          )}
        </KeyValueRow>
      </KeyValueList>
      <form noValidate onSubmit={sendTest} className="grid gap-3">
        <Field
          label={copy.testTo}
          hint={copy.testToHint}
          error={problem ?? refused}
          invalid={badAddress}
          announce
        >
          {(control) => (
            <div className="flex flex-wrap gap-3">
              <Input
                {...control}
                ref={input}
                name="to"
                type="email"
                autoComplete="email"
                spellCheck={false}
                value={to}
                onChange={(event) => {
                  setTo(event.target.value);
                  setProblem(undefined);
                  if (test.isError) {
                    test.reset();
                  }
                }}
                className="min-w-56 flex-1"
              />
              <Button
                type="submit"
                variant="outline"
                disabled={!mail.configured || test.isPending}
                className="shrink-0"
              >
                <Send aria-hidden />
                {test.isPending ? copy.testPending : copy.test}
              </Button>
            </div>
          )}
        </Field>
        <output className="block text-sm text-muted-foreground empty:hidden">
          {test.isSuccess ? copy.testQueued(test.data) : ""}
        </output>
      </form>
    </div>
  );
}
