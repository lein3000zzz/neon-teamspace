import type { Setting } from "@/api/admin";
import { strings } from "@/lib/strings";

const copy = strings.admin.settings;

/** A set's options as a value holds them; nothing for a value that is not a list. */
export function picked(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string")
    : [];
}

/** A value as the settings reference writes it: On and Off, a set's options, or the text. */
export function shown(value: unknown): string {
  if (typeof value === "boolean") {
    return value ? copy.on : copy.off;
  }
  if (Array.isArray(value)) {
    return value.length === 0 ? copy.none : picked(value).join(", ");
  }
  return value === null || value === undefined ? "" : String(value);
}

/** Whether a typed value is what the setting holds already, so it is no change. */
export function sameValue(setting: Setting, value: unknown): boolean {
  if (setting.kind === "secret") {
    return value === "";
  }
  if (setting.kind === "integer") {
    return String(value).trim() === String(setting.value);
  }
  if (setting.kind === "set") {
    return picked(value).join(",") === picked(setting.value).join(",");
  }
  return value === setting.value;
}

/** A secret that holds a value: its value shows as [redacted]. */
export function isSetSecret(setting: Setting): boolean {
  return setting.kind === "secret" && setting.value !== "";
}
