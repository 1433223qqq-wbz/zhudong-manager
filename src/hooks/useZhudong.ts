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
  isJwtAuthMode,
  isModelPlazaAuthMode,
  parseZhudongError,
  zhudongApi,
  type ApiKeyLoginInput,
  type PasswordLoginInput,
  type PersonalApiKeyLoginInput,
  type Sub2CreatePaymentOrderInput,
  type Sub2UsageSnapshotQuery,
  type TwoFactorLoginInput,
  type ZhudongCreateTokenInput,
  type ZhudongDesktopInstallerAppId,
  type ZhudongInjectRequest,
  type ZhudongInstallerProgressPayload,
  type ZhudongLaunchAppId,
  type ZhudongLogsQuery,
  type ZhudongSessionSnapshot,
  type ZhudongSiteProbeResult,
  type ZhudongTokenListQuery,
  type ZhudongUpdateTokenInput,
} from "@/lib/api/zhudong";
import type { AppId } from "@/lib/api/types";
import { providersApi } from "@/lib/api/providers";
import { proxyKeys } from "@/lib/query/proxy";
import { CLAUDE_DESKTOP_STATUS_QUERY_KEY } from "@/lib/query/queries";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import { flushPendingSecretClipboardClear } from "@/lib/clipboard";
import { extractErrorMessage } from "@/utils/errorUtils";

export const zhudongKeys = {
  all: ["zhudong"] as const,
  session: ["zhudong", "session"] as const,
  publicSettings: (baseUrl?: string) =>
    ["zhudong", "publicSettings", baseUrl ?? "default"] as const,
  publicSettingsRoot: ["zhudong", "publicSettings"] as const,
  siteStatus: (baseUrl?: string) =>
    ["zhudong", "siteStatus", baseUrl ?? "default"] as const,
  siteStatusRoot: ["zhudong", "siteStatus"] as const,
  statusMeta: (baseUrl?: string) =>
    ["zhudong", "statusMeta", baseUrl ?? "default"] as const,
  statusMetaRoot: ["zhudong", "statusMeta"] as const,
  channelMonitor: (baseUrl?: string) =>
    ["zhudong", "channelMonitor", baseUrl ?? "default"] as const,
  channelMonitorRoot: ["zhudong", "channelMonitor"] as const,
  vendorStatus: (baseUrl?: string) =>
    ["zhudong", "vendorStatus", baseUrl ?? "default"] as const,
  vendorStatusRoot: ["zhudong", "vendorStatus"] as const,
  availableGroups: ["zhudong", "availableGroups"] as const,
  modelPlaza: ["zhudong", "modelPlaza"] as const,
  pricing: ["zhudong", "pricing"] as const,
  personalApiKeyInfo: ["zhudong", "personalApiKeyInfo"] as const,
  tokens: (params?: ZhudongTokenListQuery) =>
    [
      "zhudong",
      "tokens",
      {
        page: Math.max(1, params?.page ?? 1),
        size: params?.size ?? 100,
        search: params?.search?.trim() || null,
        status: params?.status?.trim() || null,
        groupId:
          typeof params?.groupId === "number" && params.groupId > 0
            ? params.groupId
            : null,
      },
    ] as const,
  tokensRoot: ["zhudong", "tokens"] as const,
  verificationFactors: ["zhudong", "verificationFactors"] as const,
  tokenModelLimits: (id: number) =>
    ["zhudong", "tokenModelLimits", id] as const,
  tokenModelLimitsRoot: ["zhudong", "tokenModelLimits"] as const,
  keyRotationGate: ["zhudong", "keyRotationGate"] as const,
  boosts: ["zhudong", "boosts"] as const,
  plans: ["zhudong", "plans"] as const,
  subscriptions: ["zhudong", "subscriptions"] as const,
  paymentConfig: ["zhudong", "paymentConfig"] as const,
  paymentOrders: (page: number, pageSize: number) =>
    ["zhudong", "paymentOrders", page, pageSize] as const,
  paymentOrdersRoot: ["zhudong", "paymentOrders"] as const,
  paymentOrder: (orderId: number) =>
    ["zhudong", "paymentOrder", orderId] as const,
  paymentOrderRoot: ["zhudong", "paymentOrder"] as const,
  redeemHistory: (page: number, pageSize: number, redeemType?: string) =>
    ["zhudong", "redeemHistory", page, pageSize, redeemType || "all"] as const,
  redeemHistoryRoot: ["zhudong", "redeemHistory"] as const,
  usageSnapshot: (params?: Sub2UsageSnapshotQuery) =>
    [
      "zhudong",
      "usageSnapshot",
      {
        startDate: params?.startDate?.trim() || null,
        endDate: params?.endDate?.trim() || null,
        timezone: params?.timezone?.trim() || null,
      },
    ] as const,
  usageSnapshotRoot: ["zhudong", "usageSnapshot"] as const,
  logs: (input?: ZhudongLogsQuery) =>
    [
      "zhudong",
      "logs",
      {
        page: Math.max(1, input?.page ?? 1),
        pageSize: input?.pageSize ?? null,
        modelName: input?.modelName?.trim() || null,
        tokenName: input?.tokenName?.trim() || null,
        apiKeyId:
          typeof input?.apiKeyId === "number" && input.apiKeyId > 0
            ? input.apiKeyId
            : null,
        groupId:
          typeof input?.groupId === "number" && input.groupId > 0
            ? input.groupId
            : null,
        startTimestamp:
          typeof input?.startTimestamp === "number" && input.startTimestamp > 0
            ? Math.floor(input.startTimestamp)
            : null,
        endTimestamp:
          typeof input?.endTimestamp === "number" && input.endTimestamp > 0
            ? Math.floor(input.endTimestamp)
            : null,
        startDate: input?.startDate?.trim() || null,
        endDate: input?.endDate?.trim() || null,
        timezone: input?.timezone?.trim() || null,
      },
    ] as const,
  logsRoot: ["zhudong", "logs"] as const,
  quickKeyBilling: ["zhudong", "quickKeyBilling"] as const,
  syncStatus: (apps?: AppId[]) =>
    ["zhudong", "syncStatus", apps ? apps.join(",") : "all"] as const,
  syncStatusRoot: ["zhudong", "syncStatus"] as const,
  desktopClients: ["zhudong", "desktopClients"] as const,
};

async function clearZhudongAccountCaches(queryClient: QueryClient) {
  await queryClient.cancelQueries({ queryKey: zhudongKeys.all });
  queryClient.removeQueries({ queryKey: zhudongKeys.tokensRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.tokenModelLimitsRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.logsRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.usageSnapshotRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.quickKeyBilling });
  queryClient.removeQueries({ queryKey: zhudongKeys.modelPlaza });
  queryClient.removeQueries({ queryKey: zhudongKeys.availableGroups });
  queryClient.removeQueries({ queryKey: zhudongKeys.verificationFactors });
  queryClient.removeQueries({ queryKey: zhudongKeys.keyRotationGate });
  queryClient.removeQueries({ queryKey: zhudongKeys.personalApiKeyInfo });
  queryClient.removeQueries({ queryKey: zhudongKeys.boosts });
  queryClient.removeQueries({ queryKey: zhudongKeys.plans });
  queryClient.removeQueries({ queryKey: zhudongKeys.subscriptions });
  queryClient.removeQueries({ queryKey: zhudongKeys.paymentConfig });
  queryClient.removeQueries({ queryKey: zhudongKeys.paymentOrdersRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.paymentOrderRoot });
  queryClient.removeQueries({ queryKey: zhudongKeys.redeemHistoryRoot });
  // Remove pricing so account A's personalized userRateMultiplier discounts never flash for account B or logged-out state
  queryClient.removeQueries({ queryKey: zhudongKeys.pricing });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.syncStatusRoot });
  flushPendingSecretClipboardClear();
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
    snapshot.user?.username ?? "",
    snapshot.user?.email ?? "",
    snapshot.quickApiKeyMasked ?? "",
    snapshot.personalApiKeyPrefix ?? "",
  ].join("|");
}

function getSessionSnapshotFingerprint(
  snapshot: ZhudongSessionSnapshot | null | undefined,
): string {
  if (!snapshot) return "none";
  return [
    getSessionAccountFingerprint(snapshot),
    snapshot.user?.balance ?? "",
    snapshot.user?.quotaCny ?? "",
    snapshot.user?.usedQuotaCny ?? "",
    snapshot.user?.totalRecharged ?? "",
    snapshot.user?.concurrency ?? "",
    snapshot.user?.username ?? "",
    snapshot.user?.displayName ?? "",
    snapshot.user?.group ?? "",
    snapshot.quickKeyGroup ?? "",
    snapshot.quickKeyLabel ?? "",
    snapshot.allowApiKeyWrite ? "1" : "0",
    snapshot.legacyPatDeprecated ? "1" : "0",
    snapshot.lastSyncedAt ?? "",
    snapshot.autoSyncEnabled ? "1" : "0",
  ].join("|");
}

function invalidateDynamicCatalogQueries(
  queryClient: QueryClient,
  snapshot: ZhudongSessionSnapshot | null | undefined,
) {
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.statusMetaRoot });
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.channelMonitorRoot,
  });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.siteStatusRoot });
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.publicSettingsRoot,
  });

  if (!snapshot?.authenticated) return;

  void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });

  if (snapshot.authMode === "api_key") {
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.quickKeyBilling,
    });
    return;
  }

  void queryClient.invalidateQueries({ queryKey: zhudongKeys.availableGroups });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.plans });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.subscriptions });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.boosts });
  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.usageSnapshotRoot,
  });

  if (isModelPlazaAuthMode(snapshot.authMode)) {
    void queryClient.invalidateQueries({ queryKey: zhudongKeys.modelPlaza });
  }
  if (isJwtAuthMode(snapshot.authMode)) {
    void queryClient.invalidateQueries({ queryKey: zhudongKeys.paymentConfig });
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.verificationFactors,
    });
  }
}

function invalidateQueriesForSession(
  queryClient: QueryClient,
  snapshot: ZhudongSessionSnapshot,
) {
  if (!snapshot.authenticated) return;
  invalidateDynamicCatalogQueries(queryClient, snapshot);
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.syncStatusRoot });
  void queryClient.invalidateQueries({ queryKey: zhudongKeys.logsRoot });

  if (snapshot.authMode === "api_key") {
    return;
  }

  void queryClient.invalidateQueries({
    queryKey: zhudongKeys.redeemHistoryRoot,
  });

  if (isJwtAuthMode(snapshot.authMode)) {
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.personalApiKeyInfo,
    });
    void queryClient.invalidateQueries({
      queryKey: zhudongKeys.keyRotationGate,
    });
  }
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
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.publicSettingsRoot,
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.statusMetaRoot,
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.channelMonitorRoot,
        });
      }
      if (snapshot) {
        queryClient.setQueryData(zhudongKeys.session, snapshot);
        state.lastSnapshotKey = nextSnapshotKey;
        invalidateQueriesForSession(queryClient, snapshot);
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
  invalidateQueriesForSession(queryClient, snapshot);
}

/**
 * Subscribe to Rust backend Tauri events ("zhudong-auth-changed" and "zhudong-synced")
 * so React Query caches stay synchronized with native auth transitions and app syncs.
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
 * - 窗口回焦（>=15s 节流）：按当前登录态刷新令牌、定价/峰谷元数据、并发与订阅、应用同步状态、桌面客户端检测、单 Key 额度；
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
      const startMutationSeq = authMutationSeq;
      const startAccountKey = getSessionAccountFingerprint(current);
      try {
        const snapshot = await zhudongApi.refreshProfile();
        if (
          !mountedRef.current ||
          startMutationSeq !== authMutationSeq ||
          getSessionAccountFingerprint(sessionRef.current) !== startAccountKey
        ) {
          return;
        }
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

  // Window focus refresh (throttled >= 15s for full dynamic catalog invalidation, >= 60s for profile sync)
  useEffect(() => {
    return subscribeWindowFocus(() => {
      const now = Date.now();
      const current = sessionRef.current;
      if (
        now - lastFocusInvalidateAtRef.current >=
        FOCUS_INVALIDATE_THROTTLE_MS
      ) {
        lastFocusInvalidateAtRef.current = now;
        invalidateDynamicCatalogQueries(queryClient, current);
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.syncStatusRoot,
        });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.desktopClients,
        });
      }
      void runSilentProfileRefresh(FOCUS_PROFILE_THROTTLE_MS);
    });
  }, [queryClient, runSilentProfileRefresh]);

  // Gentle 3-minute interval while window is active:
  // Keeps server-side add/remove/delist/price/peak-valley changes synced automatically
  // across authenticated, sk- api_key, and anonymous states.
  const backgroundSyncEnabled = session?.autoSyncEnabled !== false;
  useEffect(() => {
    if (!backgroundSyncEnabled) return;
    const timer = window.setInterval(() => {
      if (!isWindowActive()) return;
      const current = sessionRef.current;
      if (current?.autoSyncEnabled === false) return;
      invalidateDynamicCatalogQueries(queryClient, current);
      if (current?.authenticated) {
        void runSilentProfileRefresh(FOCUS_PROFILE_THROTTLE_MS);
      }
    }, AUTO_SYNC_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [backgroundSyncEnabled, queryClient, runSilentProfileRefresh]);
}

// === Core Session & Public Queries ===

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

export function useZhudongStatusMeta(baseUrl?: string, enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.statusMeta(baseUrl),
    queryFn: () => zhudongApi.getStatusMeta(baseUrl),
    enabled,
    staleTime: 30_000,
    retry: 0,
  });
}

export function useZhudongChannelMonitor(baseUrl?: string, enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.channelMonitor(baseUrl),
    queryFn: () => zhudongApi.getChannelMonitorSnapshot(baseUrl),
    enabled,
    staleTime: 60_000,
    retry: 0,
  });
}

export function useZhudongAvailableGroups(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.availableGroups,
    queryFn: () => zhudongApi.listAvailableGroups(),
    enabled,
    staleTime: 60_000,
    retry: 1,
  });
}

/**
 * Strictly gated on JWT or `uak_` (`personal_api_key`) auth.
 * Never fires anonymously or in `sk-` mode, and never retries 401.
 */
export function useZhudongModelPlaza(
  session: ZhudongSessionSnapshot | null | undefined,
  enabled = true,
) {
  const canQuery =
    enabled &&
    Boolean(session?.authenticated) &&
    isModelPlazaAuthMode(session?.authMode);
  return useQuery({
    queryKey: zhudongKeys.modelPlaza,
    queryFn: () => zhudongApi.fetchModelPlaza(),
    enabled: canQuery,
    staleTime: 60_000,
    retry: 0,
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

// === API Keys Queries ===

export function useZhudongTokens(
  options?: ZhudongTokenListQuery & { enabled?: boolean },
) {
  const queryParams: ZhudongTokenListQuery = {
    page: Math.max(1, options?.page ?? 1),
    size: options?.size ?? 100,
    ...(options?.search?.trim() ? { search: options.search.trim() } : {}),
    ...(options?.status?.trim() ? { status: options.status.trim() } : {}),
    ...(typeof options?.groupId === "number" && options.groupId > 0
      ? { groupId: options.groupId }
      : {}),
  };
  return useQuery({
    queryKey: zhudongKeys.tokens(queryParams),
    queryFn: () => zhudongApi.listTokens(queryParams),
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
    retry: 1,
  });
}

export function useZhudongVerificationFactors(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.verificationFactors,
    queryFn: () => zhudongApi.getVerificationFactors(),
    enabled,
    staleTime: 60_000,
    retry: 0,
  });
}

// === Wallet, Boosts, Plans, Subscriptions, Payment & Redeem Queries ===

export function useZhudongBoosts(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.boosts,
    queryFn: () => zhudongApi.getBoosts(),
    enabled,
    staleTime: 30_000,
    retry: 0,
  });
}

export function useZhudongPlans(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.plans,
    queryFn: () => zhudongApi.listPlans(),
    enabled,
    staleTime: 60_000,
    retry: 0,
  });
}

export function useZhudongSubscriptions(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.subscriptions,
    queryFn: () => zhudongApi.listSubscriptions(),
    enabled,
    staleTime: 30_000,
    retry: 0,
  });
}

export function useZhudongPaymentConfig(enabled = true) {
  return useQuery({
    queryKey: zhudongKeys.paymentConfig,
    queryFn: () => zhudongApi.getPaymentConfig(),
    enabled,
    staleTime: 60_000,
    retry: 0,
  });
}

export function useZhudongRedeemHistory(options?: {
  page?: number;
  pageSize?: number;
  redeemType?: string;
  enabled?: boolean;
}) {
  const page = Math.max(1, options?.page ?? 1);
  const pageSize = options?.pageSize ?? 20;
  const redeemType = options?.redeemType?.trim() || undefined;
  return useQuery({
    queryKey: zhudongKeys.redeemHistory(page, pageSize, redeemType),
    queryFn: () => zhudongApi.getRedeemHistory(page, pageSize, redeemType),
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    staleTime: 30_000,
    retry: 0,
  });
}

// === Usage & Quick Key Queries ===

export function useZhudongUsageSnapshot(
  params?: Sub2UsageSnapshotQuery,
  enabled = true,
) {
  const normalized: Sub2UsageSnapshotQuery = {
    ...(params?.startDate?.trim()
      ? { startDate: params.startDate.trim() }
      : {}),
    ...(params?.endDate?.trim() ? { endDate: params.endDate.trim() } : {}),
    ...(params?.timezone?.trim() ? { timezone: params.timezone.trim() } : {}),
  };
  return useQuery({
    queryKey: zhudongKeys.usageSnapshot(normalized),
    queryFn: () => zhudongApi.fetchUsageSnapshot(normalized),
    enabled,
    placeholderData: keepPreviousData,
    // Matches Sub2API snapshot-v2 45s backend cache to avoid Heavy rate limit bursts
    staleTime: 45_000,
    retry: 0,
  });
}

export function useZhudongLogs(input?: ZhudongLogsQuery, enabled = true) {
  const normalizedInput: ZhudongLogsQuery = {
    page: Math.max(1, input?.page ?? 1),
    ...(input?.pageSize !== undefined ? { pageSize: input.pageSize } : {}),
    ...(input?.modelName?.trim() ? { modelName: input.modelName.trim() } : {}),
    ...(input?.tokenName?.trim() ? { tokenName: input.tokenName.trim() } : {}),
    ...(typeof input?.apiKeyId === "number" && input.apiKeyId > 0
      ? { apiKeyId: input.apiKeyId }
      : {}),
    ...(typeof input?.groupId === "number" && input.groupId > 0
      ? { groupId: input.groupId }
      : {}),
    ...(typeof input?.startTimestamp === "number" && input.startTimestamp > 0
      ? { startTimestamp: Math.floor(input.startTimestamp) }
      : {}),
    ...(typeof input?.endTimestamp === "number" && input.endTimestamp > 0
      ? { endTimestamp: Math.floor(input.endTimestamp) }
      : {}),
    ...(input?.startDate?.trim() ? { startDate: input.startDate.trim() } : {}),
    ...(input?.endDate?.trim() ? { endDate: input.endDate.trim() } : {}),
    ...(input?.timezone?.trim() ? { timezone: input.timezone.trim() } : {}),
    ...(input?.billingType?.trim()
      ? {
          billingType:
            input.billingType.trim() as ZhudongLogsQuery["billingType"],
        }
      : {}),
  };
  return useQuery({
    queryKey: zhudongKeys.logs(normalizedInput),
    queryFn: () => zhudongApi.fetchLogs(normalizedInput),
    enabled,
    placeholderData: keepPreviousData,
    staleTime: 15_000,
    retry: 0,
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

// === Auth Mutations ===

export function useZhudongLoginWithPassword() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: (input: PasswordLoginInput) =>
      zhudongApi.loginWithPassword(input),
    onSuccess: async (result, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      if (!result.requires2fa && result.session) {
        await applyZhudongSessionSnapshot(queryClient, result.session);
      }
    },
  });
}

export function useZhudongLoginWith2fa() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: (input: TwoFactorLoginInput) => zhudongApi.loginWith2fa(input),
    onSuccess: async (snapshot, _vars, mutationSeq) => {
      if (mutationSeq !== authMutationSeq) return;
      await applyZhudongSessionSnapshot(queryClient, snapshot);
    },
  });
}

export function useZhudongLoginWithPersonalApiKey() {
  const queryClient = useQueryClient();
  return useMutation({
    onMutate: () => ++authMutationSeq,
    mutationFn: (input: PersonalApiKeyLoginInput) =>
      zhudongApi.loginWithPersonalApiKey(input),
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
      await applyZhudongSessionSnapshot(queryClient, snapshot, {
        forceRefresh: true,
      });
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

// === API Keys Mutations ===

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

export function useZhudongUpdateToken() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: ZhudongUpdateTokenInput) =>
      zhudongApi.updateToken(input),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.keyRotationGate,
      });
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

export function useZhudongSaveLocalTokenSecret() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { id: number; apiKey: string }) =>
      zhudongApi.saveLocalTokenSecret(params.id, params.apiKey),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
    },
    onError: (error) => {
      const code = parseZhudongError(error).code;
      if (
        code === "LOCAL_KEY_PREFIX_MISMATCH" ||
        code === "API_KEY_NOT_FOUND"
      ) {
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.tokensRoot,
        });
      }
    },
  });
}

export function useZhudongUpdateTokenModelLimits() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (params: { id: number; enabled: boolean; models: string[] }) =>
      zhudongApi.updateTokenModelLimits(
        params.id,
        params.enabled,
        params.models,
      ),
    onSuccess: (_data, vars) => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.tokenModelLimits(vars.id),
      });
    },
  });
}

export function useZhudongClearTokenModelLimits() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: number) => zhudongApi.clearTokenModelLimits(id),
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.tokensRoot });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.tokenModelLimits(id),
      });
    },
  });
}

// === Subscriptions, Payment & Redeem Mutations ===

export function useZhudongBalancePaySubscription() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (planId: number) => zhudongApi.balancePaySubscription(planId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.session });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.subscriptions,
      });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.boosts });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.plans });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.availableGroups,
      });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.modelPlaza });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.usageSnapshotRoot,
      });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.logsRoot });
    },
  });
}

export function useZhudongCreatePaymentOrder() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: Sub2CreatePaymentOrderInput) =>
      zhudongApi.createPaymentOrder(input),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.paymentOrdersRoot,
      });
    },
  });
}

export function useZhudongVerifyPaymentOrder() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (outTradeNo: string) =>
      zhudongApi.verifyPaymentOrder(outTradeNo),
    onSuccess: (result) => {
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.paymentOrdersRoot,
      });
      const status = result.status?.trim().toUpperCase();
      if (status === "COMPLETED" || status === "PAID" || status === "SUCCESS") {
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.session });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.subscriptions,
        });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.boosts });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.plans });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.availableGroups,
        });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.modelPlaza,
        });
      }
    },
  });
}

export function useZhudongCancelPaymentOrder() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (orderId: number) => zhudongApi.cancelPaymentOrder(orderId),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.paymentOrdersRoot,
      });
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
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.redeemHistoryRoot,
      });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.subscriptions,
      });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.boosts });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.plans });
      void queryClient.invalidateQueries({
        queryKey: zhudongKeys.availableGroups,
      });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.modelPlaza });
      void queryClient.invalidateQueries({ queryKey: zhudongKeys.logsRoot });
    },
  });
}

export function useZhudongProbeApiKey() {
  return useMutation({
    mutationFn: (apiKey?: string) => zhudongApi.probeApiKey(apiKey),
  });
}

// === Bridge & Desktop Mutations ===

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
    onError: (error) => {
      const code = parseZhudongError(error).code;
      if (
        code === "LOCAL_KEY_SECRET_STALE" ||
        code === "LOCAL_KEY_SECRET_MISSING" ||
        code === "API_KEY_NOT_FOUND"
      ) {
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.tokensRoot,
        });
      }
    },
  });
}

export function useZhudongBatchInjectProviders() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (requests: ZhudongInjectRequest[]) =>
      zhudongApi.batchInjectProviders(requests),
    onError: (error) => {
      const code = parseZhudongError(error).code;
      if (
        code === "LOCAL_KEY_SECRET_STALE" ||
        code === "LOCAL_KEY_SECRET_MISSING" ||
        code === "API_KEY_NOT_FOUND"
      ) {
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.tokensRoot,
        });
      }
    },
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
    teardownDesktopInstallerListenerIfIdle();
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
let desktopInstallerUnlisten: (() => void) | null = null;
let desktopInstallerListenerDisposed = false;

function teardownDesktopInstallerListenerIfIdle() {
  if (
    desktopInstallerListeners.size > 0 ||
    desktopInstallerState.busyApps.size > 0
  ) {
    return;
  }
  desktopInstallerListenerDisposed = true;
  const unlisten = desktopInstallerUnlisten;
  desktopInstallerUnlisten = null;
  desktopInstallerListenerPromise = null;
  unlisten?.();
}

function ensureDesktopInstallerListener(): Promise<void> {
  desktopInstallerListenerDisposed = false;
  desktopInstallerListenerPromise ??= zhudongApi
    .onInstallerProgress((payload) => {
      applyDesktopInstallerProgress(payload);
    })
    .then((unlisten) => {
      if (desktopInstallerListenerDisposed) {
        unlisten();
        return;
      }
      desktopInstallerUnlisten?.();
      desktopInstallerUnlisten = unlisten;
    })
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
  teardownDesktopInstallerListenerIfIdle();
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
