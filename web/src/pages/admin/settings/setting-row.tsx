import { Lock, RotateCcw } from "lucide-react";
import { flushSync } from "react-dom";
import type { Setting } from "@/api/admin";
import { Field, type FieldControl } from "@/components/forms/field";
import { Chip, ChipList } from "@/components/nodes/chip";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { strings } from "@/lib/strings";
import { rowId } from "./groups";
import { isSetSecret, picked, shown } from "./values";

const copy = strings.admin.settings;

/** Kinds typed into a text field, which shows the default as its placeholder. */
const TYPED = new Set(["string", "integer", "duration"]);

type SettingRowProps = {
  setting: Setting;
  hasDraft: boolean;
  /** The new value, or null to go back to the default. */
  draft: unknown;
  problem: string | undefined;
  /** A new value, null to go back to the default, or undefined to drop the change. */
  onChange: (value: unknown) => void;
};

/** Focuses a setting's row: its control, or the row itself where the control is disabled. */
export function focusSetting(row: HTMLElement) {
  const control = row.querySelector<HTMLElement>("input:enabled, select:enabled, button:enabled");
  (control ?? row).focus({ preventScroll: true });
}

/** Where the value comes from, as the row's chip says it. */
function status(setting: Setting): string {
  if (setting.kind === "secret" && !isSetSecret(setting) && !setting.pinned) {
    return copy.statuses.notSet;
  }
  return copy.statuses[setting.source];
}

/**
 * One setting: its name, with its key beside it for the docs and the environment, its
 * control, a line on what it does, then where its value comes from, its default while it
 * is not at it, and the way back to the default. A setting the environment or the config
 * file pins shows read-only, saying where to change it.
 */
export function SettingRow({ setting, hasDraft, draft, problem, onChange }: SettingRowProps) {
  const pinned = setting.pinned;
  const resetting = hasDraft && draft === null;
  const secret = setting.kind === "secret";
  const canReset = !pinned && !resetting && setting.source === "database";
  const canClear = canReset && secret && isSetSecret(setting);
  const fallback = shown(setting.default);
  // At its default, the control shows the default already: as its placeholder, or its value.
  const atDefault = !pinned && (hasDraft ? draft === null : setting.source === "default");

  const hint = [
    setting.summary,
    setting.kind === "duration" ? copy.durationHint : undefined,
    secret ? (pinned ? copy.secretPinnedHint : copy.secretHint) : undefined,
    resetting ? (secret ? copy.willClear : copy.willReset) : undefined,
  ]
    .filter((part) => part !== undefined)
    .join(" ");

  return (
    <li id={rowId(setting.key)} tabIndex={-1} className="grid scroll-mt-6 gap-2 outline-none">
      <Field
        label={setting.label}
        aside={
          <code className="font-mono text-xs break-all text-muted-foreground">{setting.key}</code>
        }
        hint={hint}
        error={problem}
      >
        {(control, labelId) => (
          <SettingControl
            setting={setting}
            control={control}
            labelId={labelId}
            hasDraft={hasDraft}
            draft={draft}
            atDefault={atDefault}
            onChange={onChange}
          />
        )}
      </Field>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <ChipList>
          <Chip tone={pinned ? "strong" : "default"}>
            {pinned && <Lock aria-hidden className="size-3" />}
            {status(setting)}
          </Chip>
          {hasDraft && <Chip tone="strong">{copy.statuses.unsaved}</Chip>}
        </ChipList>
        {pinned && (
          <p className="text-xs text-muted-foreground">
            {setting.source === "yaml" ? copy.pinnedYaml : copy.pinnedBy(setting.env_var)}
          </p>
        )}
        {!secret && fallback !== "" && !atDefault && (
          <p className="text-xs text-muted-foreground">{copy.defaultValue(fallback)}</p>
        )}
        {canReset && (!secret || canClear) && (
          <Button
            variant="ghost"
            size="sm"
            aria-label={secret ? copy.clearLabel(setting.label) : copy.resetLabel(setting.label)}
            onClick={(event) => {
              // The button goes once pressed, so the focus moves on to the field.
              const row = event.currentTarget.closest("li");
              flushSync(() => onChange(null));
              if (row !== null) {
                focusSetting(row);
              }
            }}
          >
            <RotateCcw aria-hidden />
            {secret ? copy.clear : copy.reset}
          </Button>
        )}
      </div>
    </li>
  );
}

type SettingControlProps = {
  setting: Setting;
  control: FieldControl;
  labelId: string;
  hasDraft: boolean;
  draft: unknown;
  /** Whether the setting is at its default, or goes back to it once saved. */
  atDefault: boolean;
  onChange: (value: unknown) => void;
};

/**
 * The control for a setting's kind. A typed field holds what is saved or being typed, and
 * stays empty at the default, which its placeholder shows: emptying it goes back to the
 * default. A secret's value never comes back, so its field starts empty.
 */
function SettingControl({
  setting,
  control,
  labelId,
  hasDraft,
  draft,
  atDefault,
  onChange,
}: SettingControlProps) {
  const disabled = setting.pinned;
  // What the switch, the select or the set shows: the change, or else what applies.
  const current = hasDraft ? (draft === null ? setting.default : draft) : setting.value;
  const described =
    control["aria-describedby"] === undefined
      ? {}
      : { "aria-describedby": control["aria-describedby"] };

  switch (setting.kind) {
    case "bool":
      return (
        <ToggleGroup
          type="single"
          aria-labelledby={labelId}
          {...described}
          disabled={disabled}
          value={current === true ? "on" : "off"}
          onValueChange={(next) => {
            if (next === "on" || next === "off") {
              onChange(next === "on");
            }
          }}
        >
          <ToggleGroupItem value="on">{copy.on}</ToggleGroupItem>
          <ToggleGroupItem value="off">{copy.off}</ToggleGroupItem>
        </ToggleGroup>
      );
    case "set": {
      const options = setting.options ?? [];
      return (
        <ToggleGroup
          type="multiple"
          aria-labelledby={labelId}
          {...described}
          disabled={disabled}
          value={picked(current)}
          onValueChange={(next) => onChange(options.filter((option) => next.includes(option)))}
        >
          {options.map((option) => (
            <ToggleGroupItem key={option} value={option}>
              {option}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      );
    }
    case "enum":
      return (
        <NativeSelect
          {...control}
          name={setting.key}
          disabled={disabled}
          value={String(current)}
          onChange={(event) => onChange(event.target.value)}
        >
          {(setting.options ?? []).map((option) => (
            <option key={option} value={option}>
              {option}
            </option>
          ))}
        </NativeSelect>
      );
    case "secret":
      return (
        <Input
          {...control}
          name={setting.key}
          type="password"
          autoComplete="off"
          disabled={disabled}
          placeholder={
            !isSetSecret(setting)
              ? copy.secretUnset
              : setting.pinned
                ? copy.secretPinned
                : copy.secretSet
          }
          value={typeof draft === "string" ? draft : ""}
          onChange={(event) => onChange(event.target.value === "" ? undefined : event.target.value)}
        />
      );
    default: {
      const typed = TYPED.has(setting.kind);
      const fallback = shown(setting.default);
      const value = hasDraft && draft !== null ? draft : atDefault ? "" : setting.value;
      return (
        <Input
          {...control}
          name={setting.key}
          {...(setting.kind === "integer" ? { inputMode: "numeric" as const } : {})}
          autoComplete="off"
          spellCheck={false}
          disabled={disabled}
          {...(setting.kind === "string" ? {} : { className: "font-mono" })}
          {...(typed && fallback !== "" ? { placeholder: copy.defaultValue(fallback) } : {})}
          value={String(value ?? "")}
          onChange={(event) => {
            const text = event.target.value;
            // Emptied, the field means the default: back to it, or no change while at it.
            if (text === "" && typed && fallback !== "") {
              onChange(setting.source === "database" ? null : undefined);
            } else {
              onChange(text);
            }
          }}
        />
      );
    }
  }
}
