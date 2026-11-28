import { createFileRoute } from "@tanstack/react-router";
import { SettingsHistory } from "@/pages/admin/settings/history";

export const Route = createFileRoute("/_app/admin/settings/history")({
  component: SettingsHistory,
});
