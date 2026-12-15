import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { toast } from "@/lib/toast";
import {
  zhudongApi,
  type AccessTokenLoginInput,
  type ApiKeyLoginInput,
  type ZhudongCreateTokenInput,
  type ZhudongDesktopInstallerAppId,
  type ZhudongInjectRequest,
  type ZhudongInstallerProgressPayload,
  type ZhudongLaunchAppId,
  type ZhudongLogsQuery,
  type ZhudongSessionSnapshot,
  type ZhudongSiteProbeResult,
} from "@/lib/api/zhudong";
import type { AppId } from "@/lib/api/types";
import { providersApi } from "@/lib/api/providers";
import { proxyKeys } from "@/lib/query/proxy";
import { CLAUDE_DESKTOP_STATUS_QUERY_KEY } from "@/lib/query/queries";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import { extractErrorMessage } from "@/utils/errorUtils";

export const zhudongKeys = {
  all: ["zhudong"] as const,
  session: ["zhudong", "session"] as const,
  siteStatus: (baseUrl?: string) =>
    ["zhudong", "siteStatus", baseUrl ?? "default"] as const,
  siteStatusRoot: ["zhudong", "siteStatus"] as const,
  tokens: (page: number, size: number) =>
    ["zhudong", "tokens", page, size] as const,
  tokensRoot: ["zhudong", "tokens"] as const,
  logs: (input?: ZhudongLogsQuery) =>
    [
      "zhudong",
      "logs",
      {
        page: Math.max(1, input?.page ?? 1),
        pageSize: input?.pageSize ?? null,
        modelName: input?.modelName?.trim() || null,
        tokenName: input?.tokenName?.trim() || null,
        startTimestamp:
          typeof input?.startTimestamp === "number" && input.startTimestamp > 0
            ? Math.floor(input.startTimestamp)
            : null,
        endTimestamp:
          typeof input?.endTimestamp === "number" && input.endTimestamp > 0
            ? Math.floor(input.endTimestamp)
            : null,
      },
    ] as const,
  logsRoot: ["zhudong", "logs"] as const,
  pricing: ["zhudong", "pricing"] as const,
  quickKeyBilling: ["zhudong", "quickKeyBilling"] as const,
  syncStatus: (apps?: AppId[]) =>
    ["zhudong", "syncStatus", apps ? apps.join(",") : "all"] as const,
  syncStatusRoot: ["zhudong", "syncStatus"] as const,
  desktopClients: ["zhudong", "desktopClients"] as const,
};

async function clearZhudongAccountCaches(queryClient: QueryClient) {
  await queryClient.cancelQueries({ queryKey: zhudongKeys.all });
  queryClient.removeQueries({ queryKey: zhudongKeys.tokensRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.logsRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.quickKeyBilling });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.syncStatusRoot });
}

let authApplySeq = 0;
let authMutationSeq = 0;

interface AuthApplyClientState {
  pendingAccountKey: string | null;
  pendingSnapshotKey: string | null;
  pendingPromise: Promise<void> | null;
  lastSnapshotKey: string | null;
}

const authApplyStates = new WeakMap<QueryClient, AuthApplyClientState>();

function getAuthApplyState(queryClient: QueryClient): AuthApplyClientState {
  let state = authApplyStates.get(queryClient);
  if (!state) {
    state = {
      pendingAccountKey: null,
      pendingSnapshotKey: null,
      pendingPromise: null,
      lastSnapshotKey: null,
    };
    authApplyStates.set(queryClient, state);
  }
  return state;
}

function getSessionAccountFingerprint(
  snapshot: ZhudongSessionSnapshot | null | undefined,
): string {
  if (!snapshot) return "none";
  return [
    snapshot.authenticated ? "1" : "0",
    snapshot.authMode ?? "",
    snapshot.baseUrl ?? "",
    snapshot.user?.id ?? "",
    snapshot.quickApiKeyMasked ?? "",
  ].join("|");
}

function getSessionSnapshotFingerprint(
  snapshot: ZhudongSessionSnapshot | null | undefined,
): string {
  if (!snapshot) return "none";
  return [
    getSessionAccountFingerprint(snapshot),
    snapshot.quotaPerUnit ?? "",
    snapshot.user?.quota ?? "",
    snapshot.user?.usedQuota ?? "",
    snapshot.user?.quotaCny ?? "",
    snapshot.user?.usedQuotaCny ?? "",
    snapshot.user?.username ?? "",
    snapshot.user?.displayName ?? "",
    snapshot.user?.group ?? "",
    snapshot.quickKeyGroup ?? "",
    snapshot.quickKeyLabel ?? "",
    snapshot.lastSyncedAt ?? "",
    snapshot.autoSyncEnabled ? "1" : "0",
  ].join("|");
}

async function applyZhudongSessionSnapshot(
  queryClient: QueryClient,
  snapshot: ZhudongSessionSnapshot | null,
  options?: { forceRefresh?: boolean },
): Promise<void> {
  const state = getAuthApplyState(queryClient);
  const nextSnapshotKey = snapshot
    ? getSessionSnapshotFingerprint(snapshot)
    : null;
  const nextAccountKey = snapshot
    ? getSessionAccountFingerprint(snapshot)
    : null;
  const prev = queryClient.getQueryData<ZhudongSessionSnapshot>(
    zhudongKeys.session,
  );

  if (!options?.forceRefresh && nextSnapshotKey !== null) {
    if (
      state.pendingSnapshotKey === nextSnapshotKey &&
      state.pendingPromise !== null
    ) {
      return state.pendingPromise;
    }
    if (
      state.pendingPromise === null &&
      prev !== undefined &&
      state.lastSnapshotKey === nextSnapshotKey &&
      getSessionSnapshotFingerprint(prev) === nextSnapshotKey
    ) {
      return;
    }
  }

  const seq = ++authApplySeq;
  const baseUrlChanged =
    snapshot !== null &&
    prev !== undefined &&
    prev.baseUrl !== snapshot.baseUrl;
  const effectivePrevAccountKey =
    state.pendingAccountKey ??
    (prev !== undefined ? getSessionAccountFingerprint(prev) : null);
  const accountChanged =
    snapshot === null ||
    !snapshot.authenticated ||
    effectivePrevAccountKey !== nextAccountKey ||
    baseUrlChanged;

  if (accountChanged) {
    const run = (async () => {
      await clearZhudongAccountCaches(queryClient);
      if (seq !== authApplySeq) return;
      if (baseUrlChanged) {
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.siteStatusRoot,
        });
      }
      if (snapshot) {
        queryClient.setQueryData(zhudongKeys.session, snapshot);
        state.lastSnapshotKey = nextSnapshotKey;
        if (snapshot.authenticated) {
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.tokensRoot,
          });
          if (snapshot.authMode === "api_key") {
            void queryClient.invalidateQueries({
              queryKey: zhudongKeys.quickKeyBilling,
            });
          } else {
            void queryClient.invalidateQueries({
              queryKey: zhudongKeys.logsRoot,
            });
          }
        }
      } else {
        state.lastSnapshotKey = null;
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.session,
        });
      }
    })().finally(() => {
      if (seq === authApplySeq) {
        state.pendingAccountKey = null;
        state.pendingSnapshotKey = null;
        state.pendingPromise = null;
      }
    });
    state.pendingAccountKey = nextAccountKey;
    state.pendingSnapshotKey = nextSnapshotKey;
    state.pendingPromise = run;
    return run;
  }

  state.pendingAccountKey = null;
  state.pendingSnapshotKey = null;
  state.pendingPromise = null;
  state.lastSnapshotKey = nextSnapshotKey;
  queryClient.setQueryData(zhudongKeys.session, snapshot);
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.tokensRoot,
  });
  if (snapshot.authMode === "api_key") {
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.quickKeyBilling,
    });
  } else {
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.logsRoot,
    });
  }
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.pricing,
  });
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.syncStatusRoot,
  });
}

/**
 * Subscribe to Rust backend Tauri events ("zhudong-auth-changed" and "zhudong-synced")
 * so React Query caches refresh immediately when the web login window completes
 * or any provider injection finishes.
 */
export function useZhudongEvents() {
  const queryClient = useQueryClient();

  useEffect(() => {
    let active = true;
    const unlisteners: (() => void)[] = [];

    const setup = async () => {
      try {
        const offAuth = await zhudongApi.onAuthChanged((payload) => {
          const snapshot =
            payload && typeof payload === "object"
              ? (payload as ZhudongSessionSnapshot)
              : null;
          void applyZhudongSessionSnapshot(queryClient, snapshot);
        });
        if (!active) {
          offAuth();
          return;
        }
        unlisteners.push(offAuth);

        const offSynced = await zhudongApi.onSynced(() => {
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.syncStatusRoot,
          });
          void queryClient.invalidateQueries({ queryKey: ["providers"] });
          void queryClient.invalidateQueries({ queryKey: proxyKeys.status });
          void queryClient.invalidateQueries({
            queryKey: proxyKeys.takeoverStatus,
          });
        });
        if (!active) {
          offSynced();
          return;
        }
        unlisteners.push(offSynced);
      } catch (error) {
        console.debug("[useZhudongEvents] Failed to attach listeners", error);
      }
    };

    void setup();
    return () => {
      active = false;
      unlisteners.forEach((off) => off());
    };
  }, [queryClient]);
}

const FOCUS_INVALIDATE_THROTTLE_MS = 15_000;
const STARTUP_PROFILE_STALE_MS = 45_000;
const FOCUS_PROFILE_THROTTLE_MS = 60_000;
const AUTO_SYNC_INTERVAL_MS = 180_000;

function isWindowActive(): boolean {
  if (typeof document === "undefined") return true;
  return (
    document.visibilityState !== "hidden" &&
    document.documentElement.dataset.windowActive !== "false"
  );
}

/**
 * 窗口回焦自动刷新关键缓存，并在已登录且开启自动同步时以节流方式静默刷新账户余额与会话：
 * - 窗口回焦（>=15s 节流）：刷新令牌、实时定价、应用同步状态、桌面客户端检测、单 Key 额度、站内日志；
 * - 启动首次（lastSyncedAt 缺失或 >45s）、回焦（>=60s 节流）及活跃期每 3 分钟静默调用 refreshProfile，
 *   通过 in-flight 互斥锁避免堆积，且静默吞掉网络异常以免打扰用户。
 */
export function useZhudongAutoSync(
  session: ZhudongSessionSnapshot | null | undefined,
) {
  const queryClient = useQueryClient();
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);
  const lastFocusInvalidateAtRef = useRef(0);
  const lastProfileSyncAtRef = useRef(0);
  const startupSyncedAccountRef = useRef<string | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const runSilentProfileRefresh = useCallback(
    async (minIntervalMs: number) => {
      const current = sessionRef.current;
      if (
        !current?.authenticated ||
        current.autoSyncEnabled === false ||
        inFlightRef.current
      ) {
        return;
      }
      const now = Date.now();
      if (
        minIntervalMs > 0 &&
        now - lastProfileSyncAtRef.current < minIntervalMs
      ) {
        return;
      }
      inFlightRef.current = true;
      lastProfileSyncAtRef.current = now;
      try {
        const snapshot = await zhudongApi.refreshProfile();
        if (!mountedRef.current) return;
        await applyZhudongSessionSnapshot(queryClient, snapshot);
      } catch (error) {
        console.debug(
          "[useZhudongAutoSync] Silent profile refresh failed",
          error,
        );
      } finally {
        inFlightRef.current = false;
      }
    },
    [queryClient],
  );

  const accountKey =
    session?.authenticated && session.autoSyncEnabled !== false
      ? getSessionAccountFingerprint(session)
      : null;

  // Startup silent profile refresh (once per authenticated account if stale > 45s)
  useEffect(() => {
    if (!accountKey || !session) {
      startupSyncedAccountRef.current = null;
      return;
    }
    if (startupSyncedAccountRef.current === accountKey) {
      return;
    }
    startupSyncedAccountRef.current = accountKey;
    const lastSyncedMs =
      typeof session.lastSyncedAt === "number" && session.lastSyncedAt > 0
        ? session.lastSyncedAt > 1e12
          ? session.lastSyncedAt
          : session.lastSyncedAt * 1000
        : 0;
    if (!lastSyncedMs || Date.now() - lastSyncedMs > STARTUP_PROFILE_STALE_MS) {
      void runSilentProfileRefresh(0);
    }
  }, [accountKey, runSilentProfileRefresh, session]);

  // Window focus refresh (throttled >= 15s for query invalidation, >= 60s for profile sync)
  useEffect(() => {
    return subscribeWindowFocus(() => {
      const now = Date.now();
      if (
        now - lastFocusInvalidateAtRef.current >=
        FOCUS_INVALIDATE_THROTTLE_MS
      ) {
        lastFocusInvalidateAtRef.current = now;
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.tokensRoot,
        });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.syncStatusRoot,
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.desktopClients,
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.quickKeyBilling,
        });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.logsRoot });
      }
      void runSilentProfileRefresh(FOCUS_PROFILE_THROTTLE_MS);
    });
  }, [queryClient, runSilentProfileRefresh]);

  // Gentle 3-minute interval while window is active
  useEffect(() => {
    if (!accountKey) return;
    const timer = window.setInterval(() => {
      if (!isWindowActive()) return;
      void runSilentProfileRefresh(FOCUS_PROFILE_THROTTLE_MS);
    }, AUTO_SYNC_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [accountKey, runSilentProfileRefresh]);
}

export function useZhudongSession() {
  return useQuery({
    queryKey: zhudongKeys.session,
    queryFn: () => zhudongApi.getSession(),
    staleTime: 30_000,
    retry: 1,
  });
}

export function useZhudongSiteStatus(baseUrl?: string, enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.siteStatus(baseUrl),
    queryFn: async (): Promise<ZhudongSiteProbeResult> => {
      const started = performance.now();
      try {
        const status = await zhudongApi.getSiteStatus(baseUrl);
        return {
          reachable: true,
          latencyMs: Math.max(1, Math.round(performance.now() - started)),
          status,
        };
      } catch (error) {
        return {
          reachable: false,
          latencyMs: Math.max(1, Math.round(performance.now() - started)),
          error: error instanceof Error ? error.message : String(error),
        };
      }
    },
    enabled,
    staleTime: (query) => (query.state.data?.reachable ? 60_000 : 5_000),
    retry: 0,
  });
}

export function useZhudongTokens(options?: {
  page?: number;
  size?: number;
  enabled?: boolean;
}) {
  // Standardized 1-based page index matching Rust zhudong_list_tokens (page.max(1))
  const page = Math.max(1, options?.page ?? 1);
  const size = options?.size ?? 100;
  return useQuery({
    queryKey: zhudongKeys.tokens(page, size),
    queryFn: () => zhudongApi.listTokens(page, size),
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
    retry: 1,
  });
}

export function useZhudongLogs(input?: ZhudongLogsQuery, enabled = true) {
  const normalizedInput: ZhudongLogsQuery = {
    page: Math.max(1, input?.page ?? 1),
    ...(input?.pageSize !== undefined ? { pageSize: input.pageSize } : {}),
    ...(input?.modelName?.trim() ? { modelName: input.modelName.trim() } : {}),
    ...(input?.tokenName?.trim() ? { tokenName: input.tokenName.trim() } : {}),
    ...(typeof input?.startTimestamp === "number" && input.startTimestamp > 0
      ? { startTimestamp: Math.floor(input.startTimestamp) }
      : {}),
    ...(typeof input?.endTimestamp === "number" && input.endTimestamp > 0
      ? { endTimestamp: Math.floor(input.endTimestamp) }
      : {}),
  };
  return useQuery({
    queryKey: zhudongKeys.logs(normalizedInput),
    queryFn: () => zhudongApi.fetchLogs(normalizedInput),
    enabled,
    placeholderData: keepPreviousData,
    staleTime: 15_000,
    retry: 1,
  });
}

export function useZhudongPricing(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.pricing,
    queryFn: () => zhudongApi.fetchPricing(),
    enabled,
    staleTime: 60_000,
    retry: 1,
  });
}

export function useZhudongQuickKeyBilling(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.quickKeyBilling,
    queryFn: () => zhudongApi.probeApiKey(),
    enabled,
    staleTime: 30_000,
    retry: 0,
  });
}

export function useZhudongAppsSyncStatus(apps?: AppId[]) {
  return useQuery({
    queryKey: zhudongKeys.syncStatus(apps),
    queryFn: () => zhudongApi.getAppsSyncStatus(apps),
    staleTime: 10_000,
    retry: 1,
  });
}

export function useZhudongDesktopClients(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.desktopClients,
    queryFn: () => zhudongApi.detectDesktopClients(),
    enabled,
    staleTime: 30_000,
    retry: 0,
  });
}

export function useZhudongOpenLoginWindow() {
  return useMutation({
    mutationFn: (path?: string) => zhudongApi.openLoginWindow(path),
  });
}

export function useZhudongLoginWithAccessToken() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: (input: AccessTokenLoginInput) =>
      zhudongApi.loginWithAccessToken(input),
    onSuccess: async (snapshot, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      await applyZhudongSessionSnapshot(queryClient, snapshot);
    },
  });
}

export function useZhudongLoginWithApiKey() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: (input: ApiKeyLoginInput) => zhudongApi.loginWithApiKey(input),
    onSuccess: async (snapshot, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      await applyZhudongSessionSnapshot(queryClient, snapshot);
    },
  });
}

export function useZhudongRefreshProfile() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: () => zhudongApi.refreshProfile(),
    onSuccess: async (snapshot, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      // Rely on applyZhudongSessionSnapshot fingerprint dedup with the
      // zhudong-auth-changed event listener so session updates immediately
      // without double-invalidating tokens / billing / logs.
      await applyZhudongSessionSnapshot(queryClient, snapshot);
    },
  });
}

export function useZhudongLogout() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: () => zhudongApi.logout(),
    onSuccess: async (snapshot, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      await applyZhudongSessionSnapshot(queryClient, snapshot);
    },
  });
}

export function useZhudongCreateToken() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: ZhudongCreateTokenInput) =>
      zhudongApi.createToken(input),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
    },
  });
}

export function useZhudongDeleteToken() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: number) => zhudongApi.deleteToken(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
    },
  });
}

export function useZhudongClearTokenModelLimits() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: number) => zhudongApi.clearTokenModelLimits(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
    },
  });
}

export function useZhudongRedeemCode() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (key: string) => zhudongApi.redeemCode(key),
    onSuccess: (result) => {
      if (!result.success) return;
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.session });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.logsRoot });
    },
  });
}

export function useZhudongProbeApiKey() {
  return useMutation({
    mutationFn: (apiKey?: string) => zhudongApi.probeApiKey(apiKey),
  });
}

export function useZhudongInjectProvider() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: ZhudongInjectRequest) =>
      zhudongApi.injectProvider(request),
    onSuccess: async (result) => {
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.syncStatusRoot,
      });
      await queryClient.invalidateQueries({
        queryKey: ["providers", result.app],
      });
      await queryClient.invalidateQueries({ queryKey: proxyKeys.status });
      await queryClient.invalidateQueries({
        queryKey: proxyKeys.takeoverStatus,
      });
      await providersApi.updateTrayMenu().catch(() => undefined);
    },
  });
}

export function useZhudongBatchInjectProviders() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (requests: ZhudongInjectRequest[]) =>
      zhudongApi.batchInjectProviders(requests),
    onSettled: async () => {
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.syncStatusRoot,
      });
      await queryClient.invalidateQueries({ queryKey: ["providers"] });
      await queryClient.invalidateQueries({ queryKey: proxyKeys.status });
      await queryClient.invalidateQueries({
        queryKey: proxyKeys.takeoverStatus,
      });
      await providersApi.updateTrayMenu().catch(() => undefined);
    },
  });
}

export function useZhudongMigrateLegacyProviders() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => zhudongApi.migrateLegacyProviders(),
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.syncStatusRoot,
      });
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.session,
      });
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.siteStatusRoot,
      });
      await queryClient.invalidateQueries({ queryKey: ["providers"] });
      await providersApi.updateTrayMenu().catch(() => undefined);
    },
  });
}

export function useZhudongSwitchOfficial() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (app: AppId) => zhudongApi.switchOfficial(app),
    onSuccess: async (result) => {
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.syncStatusRoot,
      });
      await queryClient.invalidateQueries({
        queryKey: ["providers", result.app],
      });
      await queryClient.invalidateQueries({ queryKey: proxyKeys.status });
      await queryClient.invalidateQueries({
        queryKey: proxyKeys.takeoverStatus,
      });
      await providersApi.updateTrayMenu().catch(() => undefined);
    },
  });
}

export function useZhudongDeactivateProvider() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { app: AppId; providerId?: string }) =>
      zhudongApi.deactivateProvider(params.app, params.providerId),
    onSuccess: async (result) => {
      await queryClient.invalidateQueries({
        queryKey: zhudongKeys.syncStatusRoot,
      });
      await queryClient.invalidateQueries({
        queryKey: ["providers", result.app],
      });
      await queryClient.invalidateQueries({ queryKey: proxyKeys.status });
      await queryClient.invalidateQueries({
        queryKey: proxyKeys.takeoverStatus,
      });
      await queryClient.invalidateQueries({
        queryKey: ["providers", result.app, "mode"],
      });
      await providersApi.updateTrayMenu().catch(() => undefined);
    },
  });
}

interface DesktopInstallerState {
  busyApps: ReadonlySet<string>;
  progressByApp: ReadonlyMap<string, ZhudongInstallerProgressPayload>;
}

let desktopInstallerState: DesktopInstallerState = {
  busyApps: new Set(),
  progressByApp: new Map(),
};

const desktopInstallerListeners = new Set<() => void>();
const desktopInstallerResetTimers = new Map<string, number>();

const getDesktopInstallerState = () => desktopInstallerState;

function subscribeDesktopInstaller(listener: () => void) {
  desktopInstallerListeners.add(listener);
  return () => {
    desktopInstallerListeners.delete(listener);
  };
}

function updateDesktopInstallerState(update: Partial<DesktopInstallerState>) {
  desktopInstallerState = { ...desktopInstallerState, ...update };
  desktopInstallerListeners.forEach((listener) => listener());
}

function normalizeInstallerPercent(percent?: number): number | undefined {
  if (typeof percent !== "number" || !Number.isFinite(percent)) {
    return undefined;
  }
  return Math.max(0, Math.min(100, Math.round(percent)));
}

function applyDesktopInstallerProgress(
  payload: ZhudongInstallerProgressPayload,
) {
  if (!payload?.app) return;
  if (!desktopInstallerState.busyApps.has(payload.app)) return;
  const nextProgress = new Map(desktopInstallerState.progressByApp);
  const prev = nextProgress.get(payload.app);
  const normalizedPercent = normalizeInstallerPercent(payload.percent);
  nextProgress.set(payload.app, {
    ...payload,
    percent: normalizedPercent ?? prev?.percent,
  });
  updateDesktopInstallerState({ progressByApp: nextProgress });
}

let desktopInstallerListenerPromise: Promise<void> | null = null;
function ensureDesktopInstallerListener(): Promise<void> {
  desktopInstallerListenerPromise ??= zhudongApi
    .onInstallerProgress((payload) => {
      applyDesktopInstallerProgress(payload);
    })
    .then(() => undefined)
    .catch((error) => {
      desktopInstallerListenerPromise = null;
      console.debug(
        "[useZhudongDesktopInstaller] Failed to listen for installer progress",
        error,
      );
    });
  return desktopInstallerListenerPromise;
}

function clearDesktopInstallerApp(app: string) {
  const existingTimer = desktopInstallerResetTimers.get(app);
  if (existingTimer !== undefined) {
    window.clearTimeout(existingTimer);
    desktopInstallerResetTimers.delete(app);
  }
  const nextBusy = new Set(desktopInstallerState.busyApps);
  const nextProgress = new Map(desktopInstallerState.progressByApp);
  const busyChanged = nextBusy.delete(app);
  const progressChanged = nextProgress.delete(app);
  if (busyChanged || progressChanged) {
    updateDesktopInstallerState({
      busyApps: nextBusy,
      progressByApp: nextProgress,
    });
  }
}

export function useZhudongDesktopInstaller(enabled = true) {
  const queryClient = useQueryClient();
  const { busyApps, progressByApp } = useSyncExternalStore(
    subscribeDesktopInstaller,
    getDesktopInstallerState,
  );

  useEffect(() => {
    if (!enabled) return;
    void ensureDesktopInstallerListener();
  }, [enabled]);

  const downloadAndLaunch = useCallback(
    async (
      app: ZhudongDesktopInstallerAppId,
      displayName?: string,
    ): Promise<boolean> => {
      if (desktopInstallerState.busyApps.has(app)) {
        return false;
      }

      const existingTimer = desktopInstallerResetTimers.get(app);
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
        desktopInstallerResetTimers.delete(app);
      }

      const nextBusy = new Set(desktopInstallerState.busyApps);
      nextBusy.add(app);
      const nextProgress = new Map(desktopInstallerState.progressByApp);
      nextProgress.set(app, {
        app,
        stage: "resolving",
        line: displayName
          ? `正在获取 ${displayName} 官方最新安装包地址...`
          : "正在获取官方最新安装包地址...",
        percent: 5,
      });
      updateDesktopInstallerState({
        busyApps: nextBusy,
        progressByApp: nextProgress,
      });

      await ensureDesktopInstallerListener();

      try {
        const res = await zhudongApi.downloadAndLaunchInstaller(app);
        const doneProgress = new Map(desktopInstallerState.progressByApp);
        doneProgress.set(app, {
          app,
          stage: "done",
          line: res.message || "已启动官方安装向导，请在弹出窗口中选择安装位置",
          percent: 100,
        });
        updateDesktopInstallerState({ progressByApp: doneProgress });

        toast.success(
          res.message || "已启动官方安装向导，请在弹出窗口中选择安装位置",
        );

        void queryClient.invalidateQueries({
          queryKey: CLAUDE_DESKTOP_STATUS_QUERY_KEY,
        });
        void queryClient.invalidateQueries({
          queryKey: ["config-status", "workbuddy"],
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.desktopClients,
        });
        void queryClient.invalidateQueries({
          queryKey: ["tools"],
        });

        const timer = window.setTimeout(() => {
          desktopInstallerResetTimers.delete(app);
          clearDesktopInstallerApp(app);
        }, 500);
        desktopInstallerResetTimers.set(app, timer);
        return true;
      } catch (err) {
        clearDesktopInstallerApp(app);
        toast.error("下载或安装官方客户端失败", {
          description: extractErrorMessage(err) || undefined,
        });
        return false;
      }
    },
    [queryClient],
  );

  return {
    busyApps,
    progressByApp,
    downloadAndLaunch,
  };
}

export function useZhudongRestartAndOpenApp() {
  return useMutation({
    mutationFn: (app: ZhudongLaunchAppId) => zhudongApi.restartAndOpenApp(app),
  });
}
