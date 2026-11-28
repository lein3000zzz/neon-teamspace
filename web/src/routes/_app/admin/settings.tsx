import { createFileRoute } from "@tanstack/react-router";
import { SettingsLayout } from "@/pages/admin/settings/layout";

export const Route = createFileRoute("/_app/admin/settings")({
  component: SettingsLayout,
});
