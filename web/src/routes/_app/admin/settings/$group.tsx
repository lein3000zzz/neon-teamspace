import { createFileRoute } from "@tanstack/react-router";
import { SettingsGroupPage } from "@/pages/admin/settings/group";

export const Route = createFileRoute("/_app/admin/settings/$group")({
  component: GroupRoute,
});

function GroupRoute() {
  const { group } = Route.useParams();
  return <SettingsGroupPage key={group} slug={group} />;
}
