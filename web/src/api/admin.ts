import {
  infiniteQueryOptions,
  queryOptions,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import type { Me, User } from "./account";
import { call, send } from "./call";
import { api, type Schemas } from "./client";
import { keys } from "./keys";

export type Invite = Schemas["Invite"];
export type CreatedInvite = Schemas["CreatedInvite"];
export type JoinRequest = Schemas["JoinRequest"];
export type Setting = Schemas["Setting"];
export type SettingList = Schemas["SettingList"];
export type SettingChange = Schemas["SettingChange"];
export type MailStatus = Schemas["MailStatus"];
export type AdminWorkspace = Schemas["AdminWorkspace"];
export type SetLimits = Schemas["SetLimits"];

/** Accounts per page of the users list; the server takes up to 200. */
export const USERS_PAGE = 50;

/** Every account, a page at a time, in the order they were made. */
export const usersQuery = infiniteQueryOptions({
  queryKey: keys.users,
  queryFn: ({ pageParam, signal }) =>
    call(
      api.GET("/api/v1/admin/users", {
        params: {
          query: { limit: USERS_PAGE, ...(pageParam === undefined ? {} : { after: pageParam }) },
        },
        signal,
      }),
    ),
  initialPageParam: undefined as string | undefined,
  getNextPageParam: (page) => page.next ?? undefined,
});

/** Makes an account, whatever the registration mode. */
export function useCreateUser() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: Schemas["CreateUser"]) => call(api.POST("/api/v1/admin/users", { body })),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.users }),
  });
}

/**
 * Changes a role, disables or enables, or marks an address verified. When the
 * account is the admin's own, who they are is read again too.
 */
export function useUpdateUser() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ id, ...body }: Schemas["UpdateUser"] & { id: string }) =>
      call(api.PATCH("/api/v1/admin/users/{id}", { params: { path: { id } }, body })),
    onSuccess: async (user: User) => {
      if (queryClient.getQueryData<Me | null>(keys.me)?.id === user.id) {
        await queryClient.invalidateQueries({ queryKey: keys.me });
      }
      await queryClient.invalidateQueries({ queryKey: keys.users });
    },
  });
}

/** Mails an unverified account a new verification link. */
export function useSendVerification() {
  return useMutation({
    mutationFn: (id: string) =>
      send(api.POST("/api/v1/admin/users/{id}/verification", { params: { path: { id } } })),
  });
}

export const invitesQuery = queryOptions({
  queryKey: keys.invites,
  queryFn: ({ signal }) => call(api.GET("/api/v1/admin/invites", { signal })),
});

/** Makes an invite, or mails one bound to an address. Its code is in this answer. */
export function useCreateInvite() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: Schemas["CreateInvite"]) =>
      call(api.POST("/api/v1/admin/invites", { body })),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.invites }),
  });
}

/** What keeps a typed code from making an invite, or null when it can. */
export function inviteCheckQuery(code: string) {
  return queryOptions({
    queryKey: keys.inviteCheck(code),
    queryFn: async ({ signal }) =>
      (await call(api.POST("/api/v1/admin/invites/check", { body: { code }, signal }))).problem ??
      null,
    enabled: code !== "",
    staleTime: 30 * 1000,
  });
}

/** An invite's code again, from its sealed copy. */
export function useInviteCode() {
  return useMutation({
    mutationFn: async (id: string) =>
      (await call(api.GET("/api/v1/admin/invites/{id}/code", { params: { path: { id } } }))).code,
  });
}

export function useRevokeInvite() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) =>
      send(api.POST("/api/v1/admin/invites/{id}/revoke", { params: { path: { id } } })),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.invites }),
  });
}

export const joinRequestsQuery = queryOptions({
  queryKey: keys.joinRequests,
  queryFn: async ({ signal }) =>
    (await call(api.GET("/api/v1/admin/join-requests", { signal }))).requests,
});

/** Approves a request: an invite bound to the address, mailed there. */
export function useApproveJoin() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) =>
      call(api.POST("/api/v1/admin/join-requests/{id}/approve", { params: { path: { id } } })),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: keys.joinRequests });
      await queryClient.invalidateQueries({ queryKey: keys.invites });
    },
  });
}

export function useDenyJoin() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) =>
      send(api.POST("/api/v1/admin/join-requests/{id}/deny", { params: { path: { id } } })),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.joinRequests }),
  });
}

/** Every runtime setting, and whether mail can go and how it went lately. */
export const settingsQuery = queryOptions({
  queryKey: keys.settings,
  queryFn: ({ signal }) => call(api.GET("/api/v1/admin/settings", { signal })),
});

/**
 * Saves setting changes by key, null going back to the default. All or
 * nothing: when one is invalid, none is saved and the error lists each. The
 * sign-in forms and the instance name read settings, whether invites can be
 * mailed follows the mail settings, and the updates status follows the updates
 * settings, so those are read again, as is the history the save adds to. The
 * updates status asks the updater for up to 3 seconds, so the save does not
 * wait for it.
 */
export function useUpdateSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (changes: Record<string, unknown>) =>
      call(
        api.PATCH("/api/v1/admin/settings", {
          // The spec says only that it is an object, which the generated type reads as
          // one with no values; any JSON value per key is meant.
          body: { changes: changes as Schemas["UpdateSettings"]["changes"] },
        }),
      ),
    onSuccess: async (list) => {
      queryClient.setQueryData(keys.settings, list);
      void queryClient.invalidateQueries({ queryKey: keys.updates });
      void queryClient.invalidateQueries({ queryKey: keys.settingsHistory });
      await queryClient.invalidateQueries({ queryKey: keys.authConfig });
      await queryClient.invalidateQueries({ queryKey: keys.meta });
      await queryClient.invalidateQueries({ queryKey: keys.invites });
    },
  });
}

/** Changes per page of the settings' history; the server takes up to 200. */
export const SETTINGS_HISTORY_PAGE = 50;

/** The changes saved to the settings, a page at a time, newest first. */
export const settingsHistoryQuery = infiniteQueryOptions({
  queryKey: keys.settingsHistory,
  queryFn: ({ pageParam, signal }) =>
    call(
      api.GET("/api/v1/admin/settings/history", {
        params: {
          query: {
            limit: SETTINGS_HISTORY_PAGE,
            ...(pageParam === undefined ? {} : { after: pageParam }),
          },
        },
        signal,
      }),
    ),
  initialPageParam: undefined as string | undefined,
  getNextPageParam: (page) => page.next ?? undefined,
});

/**
 * Queues a test mail to `to`, the admin's own address or any other; answers
 * the address it goes to. How it went shows later, in the mail status of the
 * settings.
 */
export function useSendTestMail() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (to: string) =>
      (await call(api.POST("/api/v1/admin/mail/test", { body: { to } }))).to,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.settings }),
  });
}

/** Workspaces per page of the admin list; the server takes up to 200. */
export const WORKSPACES_PAGE = 50;

/**
 * Every workspace on the instance, a page at a time, in the order they were
 * made: names, owners, counts, limits and usage, and nothing of what is in them.
 */
export const adminWorkspacesQuery = infiniteQueryOptions({
  queryKey: keys.adminWorkspaces,
  queryFn: ({ pageParam, signal }) =>
    call(
      api.GET("/api/v1/admin/workspaces", {
        params: {
          query: {
            limit: WORKSPACES_PAGE,
            ...(pageParam === undefined ? {} : { after: pageParam }),
          },
        },
        signal,
      }),
    ),
  initialPageParam: undefined as string | undefined,
  getNextPageParam: (page) => page.next ?? undefined,
});

/**
 * Sets a workspace's limits: a number, 0 for none; null to follow the
 * instance's default; a field left out stays.
 */
export function useSetWorkspaceLimits() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({ id, ...body }: SetLimits & { id: string }) =>
      call(api.PATCH("/api/v1/admin/workspaces/{id}/limits", { params: { path: { id } }, body })),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.adminWorkspaces }),
  });
}

/** Deletes a workspace with everything in it, from a browser session. */
export function useAdminDeleteWorkspace() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) =>
      send(api.DELETE("/api/v1/admin/workspaces/{id}", { params: { path: { id } } })),
    // Not awaited: the workspace leaves the list, and the page's own callbacks
    // only run while its card is still there.
    onSuccess: (_, id) => {
      queryClient.removeQueries({ queryKey: keys.workspace(id) });
      void queryClient.invalidateQueries({ queryKey: keys.adminWorkspaces });
      void queryClient.invalidateQueries({ queryKey: keys.workspaces });
    },
  });
}
