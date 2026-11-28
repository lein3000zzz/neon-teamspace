import { createContext, use } from "react";
import type { Setting, SettingList } from "@/api/admin";
import type { SettingsGroup } from "./groups";

/** Changes waiting to be saved, by key: a new value, or null to go back to the default. */
export type Drafts = Readonly<Record<string, unknown>>;

/** What the settings pages share: the settings, their groups, and the changes not yet saved. */
export type SettingsState = {
  list: SettingList;
  groups: SettingsGroup[];
  drafts: Drafts;
  /** A new value, null to go back to the default, or undefined to drop the change. */
  setDraft: (setting: Setting, value: unknown) => void;
  /** Why the server, or the page before sending, refused a setting's value. */
  problemFor: (key: string) => string | undefined;
};

export const SettingsContext = createContext<SettingsState | undefined>(undefined);

/** The settings pages' shared state, which their layout holds. */
export function useSettings(): SettingsState {
  const state = use(SettingsContext);
  if (state === undefined) {
    throw new Error("a settings page renders inside the settings layout");
  }
  return state;
}
