import { createFileRoute } from "@tanstack/react-router";
import { SettingsOverview } from "@/pages/admin/settings/overview";

export const Route = createFileRoute("/_app/admin/settings/")({
  component: SettingsOverview,
});
