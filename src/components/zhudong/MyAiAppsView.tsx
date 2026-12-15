import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  BookOpen,
  Check,
  CheckCircle2,
  Copy,
  Download,
  Globe,
  KeyRound,
  Layers,
  Loader2,
  MessageCircle,
  PlayCircle,
  Plus,
  PowerOff,
  RefreshCw,
  RotateCcw,
  RotateCw,
  Shield,
  Sparkles,
  Trash2,
  Wallet,
  Zap,
} from "lucide-react";
import { toast } from "@/lib/toast";
import type { AppId } from "@/lib/api/types";
import { providersApi } from "@/lib/api/providers";
import { settingsApi } from "@/lib/api/settings";
import {
  DEFAULT_QUOTA_PER_UNIT,
  formatCny,
  zhudongApi,
  type ZhudongAppSyncStatus,
  type ZhudongBridgedProvider,
  type ZhudongDesktopInstallerAppId,
  type ZhudongInjectRequest,
  type ZhudongToken,
} from "@/lib/api/zhudong";
import {
  deriveCodexCatalogExtraModels,
  getGroupRatioBadge,
  getZhudongConfigAppId,
  inspectGroupModelOptions,
  ZHUDONG_APPS,
  ZHUDONG_DOCS_URL,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_QQ_GROUP,
  ZHUDONG_SITE_HOST,
  ZHUDONG_SITE_ORIGIN,
  type ZhudongAppSpec,
  type ZhudongManagedAppId,
} from "@/config/zhudongCatalog";
import {
  useZhudongAppsSyncStatus,
  useZhudongBatchInjectProviders,
  useZhudongClearTokenModelLimits,
  useZhudongCreateToken,
  useZhudongDeactivateProvider,
  useZhudongDeleteToken,
  useZhudongDesktopClients,
  useZhudongDesktopInstaller,
  useZhudongInjectProvider,
  useZhudongMigrateLegacyProviders,
  useZhudongPricing,
  useZhudongRestartAndOpenApp,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongSwitchOfficial,
  useZhudongTokens,
} from "@/hooks/useZhudong";
import { useAppMode } from "@/lib/query/proxy";
import { CLAUDE_DESKTOP_STATUS_QUERY_KEY } from "@/lib/query/queries";
import { useTrayAppPageSeen } from "@/hooks/useTrayNavigation";
import { useStreamCheck } from "@/hooks/useStreamCheck";
import {
  isDesktopManagedTool,
  toolDisplayName,
  useToolManagement,
} from "@/components/apps/useToolManagement";
import { ToolUpgradeConfirmDialog } from "@/components/settings/ToolUpgradeConfirmDialog";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { AppGlyph } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { copyText } from "@/lib/clipboard";
import { isUpdateAvailable } from "@/lib/version";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

interface MyAiAppsViewProps {
  initialAppId?: ZhudongManagedAppId;
  focusRequest?: { app: ZhudongManagedAppId; nonce: number } | null;
  onFocusHandled?: () => void;
  onOpenLogin: () => void;
  onOpenTutorial: () => void;
  onNavigateWallet: () => void;
  onNavigateTools: () => void;
}

const FLAGSHIP_APP_IDS: ZhudongManagedAppId[] = ZHUDONG_APPS.map((a) => a.id);
const FLAGSHIP_CONFIG_APP_IDS: AppId[] = Array.from(
  new Set(ZHUDONG_APPS.map((a) => getZhudongConfigAppId(a))),
);

// 未安装软件时的优先顺序（优先 7 款官方桌面客户端：WorkBuddy、DeepSeek、DSH Desktop、Codex、Kimi Code、OpenCode、Claude Desktop）
const DOMESTIC_POPULAR_ORDER: readonly ZhudongManagedAppId[] = [
  "workbuddy",
  "dsh",
  "dsh-desktop",
  "codex",
  "kimi",
  "opencode",
  "claude-desktop",
  "claude",
  "openclaw",
  "gemini",
  "hermes",
  "pi",
  "omp",
];

function getLinkedBatchApps(appId: ZhudongManagedAppId): ZhudongManagedAppId[] {
  const target = ZHUDONG_APPS.find((a) => a.id === appId);
  if (!target) return [appId];
  const configAppId = getZhudongConfigAppId(target);
  return ZHUDONG_APPS.filter(
    (a) => getZhudongConfigAppId(a) === configAppId,
  ).map((a) => a.id);
}

function getActiveZhudongProvider(
  sync: ZhudongAppSyncStatus | undefined,
): ZhudongBridgedProvider | undefined {
  if (!sync) return undefined;
  if (sync.activeProviderId) {
    const exact = sync.zhudongProviders.find(
      (p) => p.id === sync.activeProviderId,
    );
    if (exact) return exact;
  }
  return sync.zhudongProviders.find((p) => p.isActive || p.inLiveConfig);
}

function isAppActiveLegacyDomain(
  sync: ZhudongAppSyncStatus | undefined,
): boolean {
  if (!sync?.isActive) return false;
  const activeProvider = getActiveZhudongProvider(sync);
  if (activeProvider?.usesLegacyDomain) return true;
  return sync.zhudongProviders.some(
    (p) => (p.isActive || p.inLiveConfig) && Boolean(p.usesLegacyDomain),
  );
}

function getDomesticPriorityRank(appId: ZhudongManagedAppId): number {
  const idx = DOMESTIC_POPULAR_ORDER.indexOf(appId);
  return idx === -1 ? DOMESTIC_POPULAR_ORDER.length : idx;
}

function getDesktopInstallerId(
  appId: ZhudongManagedAppId,
): ZhudongDesktopInstallerAppId | null {
  if (
    appId === "workbuddy" ||
    appId === "dsh" ||
    appId === "dsh-desktop" ||
    appId === "codex" ||
    appId === "kimi" ||
    appId === "opencode" ||
    appId === "claude-desktop"
  ) {
    return appId;
  }
  return null;
}

const STREAM_CHECK_UNSUPPORTED_APPS = new Set<AppId>([
  "dsh",
  "workbuddy",
  "kimi",
]);

function isRecommendedGroup(
  group: string | null | undefined,
  recommendedGroups: readonly string[],
): boolean {
  if (!group) return false;
  return recommendedGroups.includes(group);
}

function isClaudeSafeModelId(model: string): boolean {
  const lower = model.trim().toLowerCase();
  return lower.startsWith("claude-") || lower.startsWith("anthropic/claude-");
}

function batchNeedsProxyRoute(
  app: ZhudongAppSpec,
  model: string,
  apiFormat: string,
): boolean {
  if (!app.supportsLocalProxy) return false;
  if (app.id === "claude") return apiFormat !== "anthropic";
  if (app.id === "claude-desktop") {
    return apiFormat !== "anthropic" || !isClaudeSafeModelId(model);
  }
  if (app.id === "codex") return apiFormat !== "openai_responses";
  if (app.id === "grokbuild") {
    return apiFormat !== "openai_responses" && apiFormat !== "openai_chat";
  }
  return false;
}

function deriveApiFormat(appId: AppId, model: string): string {
  const lower = model.trim().toLowerCase();
  if (appId === "claude" || appId === "claude-desktop") {
    return lower.startsWith("claude-") || lower.startsWith("claude")
      ? "anthropic"
      : "openai_chat";
  }
  if (appId === "codex") {
    if (lower.startsWith("claude")) return "anthropic";
    if (
      lower.startsWith("gpt") ||
      lower.startsWith("o1") ||
      lower.startsWith("o3") ||
      lower.startsWith("o4")
    ) {
      return "openai_responses";
    }
    return "openai_chat";
  }
  if (appId === "gemini") {
    return lower.startsWith("gemini") ? "gemini_native" : "openai_chat";
  }
  return "openai_chat";
}

function isTokenExpired(token: ZhudongToken, nowMs = Date.now()): boolean {
  return token.expiredTime > 0 && token.expiredTime * 1000 <= nowMs;
}

function isTokenDepleted(token: ZhudongToken): boolean {
  return token.id > 0 && !token.unlimitedQuota && token.remainQuota <= 0;
}

function isTokenUsable(token: ZhudongToken, nowMs = Date.now()): boolean {
  return (
    token.status === 1 &&
    !isTokenExpired(token, nowMs) &&
    !isTokenDepleted(token)
  );
}

function deriveClaudeTierModels(
  model: string,
  modelOptions: readonly string[],
): { haikuModel: string; sonnetModel: string; opusModel: string } {
  const lowerModel = model.trim().toLowerCase();
  const findTier = (tier: "haiku" | "sonnet" | "opus") => {
    if (lowerModel.includes(tier)) return model;
    return modelOptions.find((id) => id.toLowerCase().includes(tier)) ?? model;
  };
  return {
    haikuModel: findTier("haiku"),
    sonnetModel: findTier("sonnet"),
    opusModel: findTier("opus"),
  };
}

export function MyAiAppsView({
  initialAppId,
  focusRequest,
  onFocusHandled,
  onOpenLogin,
  onOpenTutorial,
  onNavigateWallet,
  onNavigateTools,
}: MyAiAppsViewProps) {
  const [selectedAppId, setSelectedAppId] = useState<ZhudongManagedAppId>(
    () => {
      const candidate = focusRequest?.app ?? initialAppId;
      return candidate && FLAGSHIP_APP_IDS.includes(candidate)
        ? candidate
        : "workbuddy";
    },
  );
  const userManuallySelectedAppRef = useRef(
    Boolean(focusRequest?.app || initialAppId),
  );
  const autoSelectedInitialRef = useRef(false);
  const appStripRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const el = appStripRef.current;
    if (!el) return;
    const onWheel = (event: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth) return;
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
      if (event.deltaY === 0) return;
      const nextScrollLeft = el.scrollLeft + event.deltaY;
      const atLeftEdge = el.scrollLeft <= 0 && event.deltaY < 0;
      const atRightEdge =
        el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 &&
        event.deltaY > 0;
      if (atLeftEdge || atRightEdge) return;
      event.preventDefault();
      el.scrollLeft = nextScrollLeft;
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  const onFocusHandledRef = useRef(onFocusHandled);
  onFocusHandledRef.current = onFocusHandled;

  useEffect(() => {
    if (initialAppId && FLAGSHIP_APP_IDS.includes(initialAppId)) {
      userManuallySelectedAppRef.current = true;
      setSelectedAppId(initialAppId);
    }
  }, [initialAppId]);

  useEffect(() => {
    if (!focusRequest) return;
    if (FLAGSHIP_APP_IDS.includes(focusRequest.app)) {
      userManuallySelectedAppRef.current = true;
      setSelectedAppId(focusRequest.app);
    }
    onFocusHandledRef.current?.();
  }, [focusRequest]);

  const selectedApp = useMemo(
    () => ZHUDONG_APPS.find((a) => a.id === selectedAppId) ?? ZHUDONG_APPS[0],
    [selectedAppId],
  );
  const selectedConfigAppId = getZhudongConfigAppId(selectedApp);

  useTrayAppPageSeen(selectedConfigAppId);

  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;
  const isAuthenticated = Boolean(session?.authenticated);
  const isAccountLoggedIn =
    isAuthenticated &&
    (session?.authMode === "web_session" ||
      session?.authMode === "access_token");
  const isApiKeyMode = isAuthenticated && session?.authMode === "api_key";

  // Standardized 1-based pagination matching Rust zhudong_list_tokens
  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: isAuthenticated,
  });
  const syncStatusQuery = useZhudongAppsSyncStatus(FLAGSHIP_CONFIG_APP_IDS);
  const pricingQuery = useZhudongPricing(true);
  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const docsUrl =
    siteStatusQuery.data?.status?.docsLink?.trim() || ZHUDONG_DOCS_URL;
  const qqGroup =
    siteStatusQuery.data?.status?.qqGroup?.trim() || ZHUDONG_QQ_GROUP;

  const createTokenMutation = useZhudongCreateToken();
  const deleteTokenMutation = useZhudongDeleteToken();
  const clearModelLimitsMutation = useZhudongClearTokenModelLimits();
  const injectMutation = useZhudongInjectProvider();
  const batchInjectMutation = useZhudongBatchInjectProviders();
  const migrateLegacyMutation = useZhudongMigrateLegacyProviders();
  const switchOfficialMutation = useZhudongSwitchOfficial();
  const deactivateMutation = useZhudongDeactivateProvider();
  const restartAndOpenMutation = useZhudongRestartAndOpenApp();
  const desktopInstaller = useZhudongDesktopInstaller(true);
  const desktopClientsQuery = useZhudongDesktopClients(true);

  const {
    toolVersionByName,
    installReports,
    busyTools,
    toolProgress,
    pendingUpgrade,
    handleRunToolAction,
    handleConfirmUpgrade,
    handleCancelUpgrade,
  } = useToolManagement(undefined, { autoCheckVersions: false });

  const { checkProvider, isChecking } = useStreamCheck(selectedConfigAppId);

  const [selectedModels, setSelectedModels] = useState<Record<string, string>>(
    {},
  );
  const [proxyModeByApp, setProxyModeByApp] = useState<
    Partial<Record<AppId, boolean>>
  >({});

  // Create Token modal state
  const [createOpen, setCreateOpen] = useState(false);
  const [newTokenName, setNewTokenName] = useState("");
  const [newTokenGroup, setNewTokenGroup] = useState<string>(
    selectedApp.recommendedGroups[0] ?? ZHUDONG_FALLBACK_GROUPS[0].name,
  );
  const [newTokenUnlimited, setNewTokenUnlimited] = useState(true);
  const [newTokenBudgetCny, setNewTokenBudgetCny] = useState("20");
  const [injectAfterCreate, setInjectAfterCreate] = useState(true);

  // Batch inject modal state
  const [batchOpen, setBatchOpen] = useState(false);
  const [batchSelectedApps, setBatchSelectedApps] = useState<
    ZhudongManagedAppId[]
  >(["workbuddy", "dsh", "dsh-desktop", "codex", "opencode", "claude-desktop"]);
  const [batchTokenByApp, setBatchTokenByApp] = useState<
    Partial<Record<ZhudongManagedAppId, number>>
  >({});

  const [deleteTarget, setDeleteTarget] = useState<ZhudongToken | null>(null);
  const [injectingKeys, setInjectingKeys] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [deactivatingKeys, setDeactivatingKeys] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [clearingLimitTokenIds, setClearingLimitTokenIds] = useState<
    ReadonlySet<number>
  >(() => new Set());
  const [quickCreating, setQuickCreating] = useState(false);
  const [restartingAppId, setRestartingAppId] =
    useState<ZhudongManagedAppId | null>(null);
  const [probingGatewayApps, setProbingGatewayApps] = useState<
    ReadonlySet<AppId>
  >(() => new Set());

  const userTouchedProxyAppsRef = useRef<Set<AppId>>(new Set());
  const deletingRef = useRef(false);
  const createSubmittingRef = useRef(false);
  const quickCreatingRef = useRef(false);
  const batchSubmittingRef = useRef(false);
  const injectingKeysRef = useRef<Set<string>>(new Set());
  const deactivatingKeysRef = useRef<Set<string>>(new Set());
  const clearingLimitTokenIdsRef = useRef<Set<number>>(new Set());
  const probingGatewayAppsRef = useRef<Set<AppId>>(new Set());

  // Clear per-account ephemeral selections and targets whenever user / auth state changes
  useEffect(() => {
    setSelectedModels({});
    setDeleteTarget(null);
    setBatchTokenByApp({});
    userTouchedProxyAppsRef.current.clear();
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);

  const quotaPerUnit = session?.quotaPerUnit ?? DEFAULT_QUOTA_PER_UNIT;

  const syncByApp = useMemo(() => {
    const map = new Map<
      AppId,
      NonNullable<typeof syncStatusQuery.data>[number]
    >();
    for (const item of syncStatusQuery.data ?? []) {
      map.set(item.app, item);
    }
    return map;
  }, [syncStatusQuery.data]);

  const claudeDesktopStatusQuery = useQuery({
    queryKey: CLAUDE_DESKTOP_STATUS_QUERY_KEY,
    queryFn: () => providersApi.getClaudeDesktopStatus(),
    staleTime: 60_000,
    retry: false,
  });

  const desktopInstalledByApp = useMemo<
    Partial<Record<ZhudongManagedAppId, boolean>>
  >(
    () => ({
      "claude-desktop": Boolean(
        desktopClientsQuery.data?.claudeDesktop ||
          claudeDesktopStatusQuery.data?.installed,
      ),
      workbuddy: Boolean(desktopClientsQuery.data?.workbuddy),
      dsh: Boolean(desktopClientsQuery.data?.dsh),
      "dsh-desktop": Boolean(desktopClientsQuery.data?.dshDesktop),
      codex: Boolean(desktopClientsQuery.data?.codex),
      kimi: Boolean(desktopClientsQuery.data?.kimi),
      opencode: Boolean(desktopClientsQuery.data?.opencode),
    }),
    [
      claudeDesktopStatusQuery.data?.installed,
      desktopClientsQuery.data?.claudeDesktop,
      desktopClientsQuery.data?.codex,
      desktopClientsQuery.data?.dsh,
      desktopClientsQuery.data?.dshDesktop,
      desktopClientsQuery.data?.kimi,
      desktopClientsQuery.data?.opencode,
      desktopClientsQuery.data?.workbuddy,
    ],
  );

  const sortedApps = useMemo(() => {
    const isInstalledApp = (app: ZhudongAppSpec) => {
      if (desktopInstalledByApp[app.id]) return true;
      if (app.toolName) {
        const toolVer = toolVersionByName.get(app.toolName);
        return Boolean(
          (toolVer?.version && !toolVer.installed_but_broken) ||
            (!toolVer?.installed_but_broken &&
              (installReports?.[app.toolName]?.installs.length ?? 0) > 0),
        );
      }
      return false;
    };

    return [...ZHUDONG_APPS].sort((a, b) => {
      const aInstalled = isInstalledApp(a) ? 0 : 1;
      const bInstalled = isInstalledApp(b) ? 0 : 1;
      if (aInstalled !== bInstalled) return aInstalled - bInstalled;

      const aActive = syncByApp.get(getZhudongConfigAppId(a))?.isActive ? 0 : 1;
      const bActive = syncByApp.get(getZhudongConfigAppId(b))?.isActive ? 0 : 1;
      if (aActive !== bActive) return aActive - bActive;

      return getDomesticPriorityRank(a.id) - getDomesticPriorityRank(b.id);
    });
  }, [desktopInstalledByApp, installReports, syncByApp, toolVersionByName]);

  // 首次完成本机安装探测后，若用户尚未手动点选卡片，自动选中排在首位的软件（已安装优先，否则 WorkBuddy）
  useEffect(() => {
    if (userManuallySelectedAppRef.current || autoSelectedInitialRef.current) {
      return;
    }
    const cliReady = installReports !== null;
    const desktopReady =
      !desktopClientsQuery.isPending && !claudeDesktopStatusQuery.isLoading;
    if (!cliReady || !desktopReady) return;
    autoSelectedInitialRef.current = true;
    const topApp = sortedApps[0];
    if (topApp && topApp.id !== selectedAppId) {
      setSelectedAppId(topApp.id);
    }
  }, [
    claudeDesktopStatusQuery.isLoading,
    desktopClientsQuery.isPending,
    installReports,
    selectedAppId,
    sortedApps,
  ]);

  const currentAppSync = syncByApp.get(selectedConfigAppId);
  const currentActiveProvider = getActiveZhudongProvider(currentAppSync);
  const currentAppActiveLegacy = isAppActiveLegacyDomain(currentAppSync);
  const currentAppLegacyEndpoint = currentActiveProvider?.usesLegacyDomain
    ? currentActiveProvider.endpoint
    : currentAppSync?.zhudongProviders.find(
        (p) => (p.isActive || p.inLiveConfig) && p.usesLegacyDomain,
      )?.endpoint;

  const legacyDomainApps = useMemo(
    () =>
      (syncStatusQuery.data ?? []).filter(
        (item) =>
          item.hasLegacyDomain ||
          item.zhudongProviders.some((p) => p.usesLegacyDomain),
      ),
    [syncStatusQuery.data],
  );

  const legacyDomainAppNames = useMemo(() => {
    const names: string[] = [];
    const seen = new Set<string>();
    for (const item of legacyDomainApps) {
      let label: string;
      if (
        item.app === "dsh" &&
        desktopClientsQuery.data?.dshDesktop &&
        !desktopClientsQuery.data?.dsh
      ) {
        label = "DSH Desktop";
      } else if (
        item.app === "dsh" &&
        desktopClientsQuery.data?.dshDesktop &&
        desktopClientsQuery.data?.dsh
      ) {
        label = "DeepSeek / DSH Desktop";
      } else {
        const matched = ZHUDONG_APPS.find(
          (a) => getZhudongConfigAppId(a) === item.app,
        );
        label = matched?.shortName ?? item.app;
      }
      if (!seen.has(label)) {
        seen.add(label);
        names.push(label);
      }
    }
    return names;
  }, [
    desktopClientsQuery.data?.dsh,
    desktopClientsQuery.data?.dshDesktop,
    legacyDomainApps,
  ]);

  const hasLivePricing = pricingQuery.data?.source === "live";
  const hasLiveGroupFilter =
    hasLivePricing ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  const availableGroups = useMemo(() => {
    if (hasLiveGroupFilter && pricingQuery.data) {
      const names = new Set<string>();
      const list: { name: string; ratioText: string }[] = [];
      for (const g of pricingQuery.data.groups) {
        if (!g.name || g.usable === false || names.has(g.name)) continue;
        names.add(g.name);
        list.push({
          name: g.name,
          ratioText:
            g.ratioLabel?.trim() ||
            (typeof g.ratio === "number" && g.ratio > 0
              ? `${g.ratio.toFixed(2)}x`
              : "标准倍率"),
        });
      }
      if (list.length === 0) {
        return [{ name: "default", ratioText: "标准倍率" }];
      }
      return list;
    }

    const map = new Map<string, { name: string; ratioText: string }>();
    for (const g of ZHUDONG_FALLBACK_GROUPS) {
      map.set(g.name, { name: g.name, ratioText: g.ratioText });
    }
    for (const g of pricingQuery.data?.groups ?? []) {
      if (!g.name) continue;
      const existing = map.get(g.name);
      const liveRatio =
        g.ratioLabel?.trim() ||
        (typeof g.ratio === "number" && g.ratio > 0
          ? `${g.ratio.toFixed(2)}x`
          : undefined);
      map.set(g.name, {
        name: g.name,
        ratioText: liveRatio || existing?.ratioText || "标准倍率",
      });
    }
    return Array.from(map.values());
  }, [hasLiveGroupFilter, pricingQuery.data]);

  const usableGroupNameSet = useMemo(
    () => new Set(availableGroups.map((g) => g.name)),
    [availableGroups],
  );

  const liveGroupRatioByName = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of pricingQuery.data?.groups ?? []) {
      if (!g.name) continue;
      map.set(
        g.name,
        g.ratioLabel?.trim() ||
          (typeof g.ratio === "number" && g.ratio > 0
            ? `${g.ratio.toFixed(2)}x`
            : "标准倍率"),
      );
    }
    return map;
  }, [pricingQuery.data?.groups]);

  const getLiveGroupRatioBadge = (
    groupName: string | null | undefined,
  ): string => {
    if (!groupName) return getGroupRatioBadge(groupName);
    return liveGroupRatioByName.get(groupName) ?? getGroupRatioBadge(groupName);
  };

  const effectiveRecommendedGroups = useMemo(() => {
    if (hasLiveGroupFilter && availableGroups.length > 0) {
      return selectedApp.recommendedGroups.filter((g) =>
        usableGroupNameSet.has(g),
      );
    }
    return selectedApp.recommendedGroups;
  }, [
    availableGroups.length,
    hasLiveGroupFilter,
    selectedApp.recommendedGroups,
    usableGroupNameSet,
  ]);

  const primaryRecommendedGroup =
    hasLiveGroupFilter && availableGroups.length > 0
      ? (effectiveRecommendedGroups[0] ?? availableGroups[0].name)
      : (selectedApp.recommendedGroups[0] ?? ZHUDONG_FALLBACK_GROUPS[0].name);

  useEffect(() => {
    if (
      createOpen &&
      availableGroups.length > 0 &&
      !availableGroups.some((g) => g.name === newTokenGroup)
    ) {
      const nextGroup = availableGroups.some(
        (g) => g.name === primaryRecommendedGroup,
      )
        ? primaryRecommendedGroup
        : availableGroups[0].name;
      setNewTokenGroup(nextGroup);
    }
  }, [createOpen, availableGroups, newTokenGroup, primaryRecommendedGroup]);

  const getModelResolutionFor = (
    app: ZhudongAppSpec,
    group?: string | null,
    token?: ZhudongToken | null,
  ) =>
    inspectGroupModelOptions({
      app,
      group,
      token,
      hasLivePricing,
      liveModels: pricingQuery.data?.models,
    });

  const getModelOptionsFor = (
    app: ZhudongAppSpec,
    group?: string | null,
    token?: ZhudongToken | null,
  ) => getModelResolutionFor(app, group, token).options;

  const getExpectedProviderIdForToken = (token: ZhudongToken): string => {
    return token.id > 0
      ? `zhudong-tok-${token.id}`
      : `zhudong-quick-${selectedConfigAppId}`;
  };

  const getTokenBridgedProvider = (
    token: ZhudongToken,
  ): ZhudongBridgedProvider | undefined => {
    if (!currentAppSync) return undefined;
    const expectedId = getExpectedProviderIdForToken(token);
    return currentAppSync.zhudongProviders.find((p) => p.id === expectedId);
  };

  const isTokenGroupUnavailable = (token: ZhudongToken): boolean =>
    Boolean(
      isAccountLoggedIn &&
        hasLiveGroupFilter &&
        availableGroups.length > 0 &&
        token.group &&
        !usableGroupNameSet.has(token.group),
    );

  const getSelectedModelForCard = (
    cardKey: string,
    app: ZhudongAppSpec,
    group?: string | null,
    token?: ZhudongToken | null,
  ) => {
    const options = getModelOptionsFor(app, group, token);
    if (options.length === 0) return "";
    const chosen = selectedModels[cardKey];
    if (chosen && options.includes(chosen)) return chosen;
    if (token && currentAppSync) {
      const expectedId = getExpectedProviderIdForToken(token);
      const matchedProvider = currentAppSync.zhudongProviders.find(
        (p) =>
          p.id === expectedId &&
          (p.isActive ||
            p.inLiveConfig ||
            currentAppSync.activeProviderId === expectedId),
      );
      const configuredModel = matchedProvider?.model?.trim();
      if (configuredModel && options.includes(configuredModel)) {
        return configuredModel;
      }
    }
    return options[0] ?? "";
  };

  const isTokenActiveInCurrentApp = (token: ZhudongToken): boolean => {
    if (!currentAppSync?.isActive) return false;
    const expectedId = getExpectedProviderIdForToken(token);
    if (currentAppSync.activeProviderId === expectedId) return true;
    return currentAppSync.zhudongProviders.some(
      (p) => p.id === expectedId && (p.isActive || p.inLiveConfig),
    );
  };

  const sortedTokens = useMemo(() => {
    const raw = tokensQuery.data?.items ?? [];
    const nowMs = Date.now();
    return [...raw].sort((a, b) => {
      const aRec = isRecommendedGroup(a.group, effectiveRecommendedGroups)
        ? 1
        : 0;
      const bRec = isRecommendedGroup(b.group, effectiveRecommendedGroups)
        ? 1
        : 0;
      if (aRec !== bRec) return bRec - aRec;
      const aUsable = isTokenUsable(a, nowMs) ? 1 : 0;
      const bUsable = isTokenUsable(b, nowMs) ? 1 : 0;
      if (aUsable !== bUsable) return bUsable - aUsable;
      return b.id - a.id;
    });
  }, [tokensQuery.data?.items, effectiveRecommendedGroups]);

  const enabledTokens = useMemo(() => {
    const nowMs = Date.now();
    return sortedTokens.filter((tok) => isTokenUsable(tok, nowMs));
  }, [sortedTokens]);

  const hasDisplayedActiveToken =
    isAuthenticated &&
    !tokensQuery.isError &&
    sortedTokens.some((token) => isTokenActiveInCurrentApp(token));

  const displayedProviderIds = useMemo(
    () =>
      new Set(
        sortedTokens.map((token) =>
          token.id > 0
            ? `zhudong-tok-${token.id}`
            : `zhudong-quick-${selectedConfigAppId}`,
        ),
      ),
    [sortedTokens, selectedConfigAppId],
  );

  const hasUnmatchedActiveZhudongProvider = (() => {
    if (!currentAppSync?.isActive) return false;
    const activeProviders = currentAppSync.zhudongProviders.filter(
      (p) => p.isActive || p.inLiveConfig,
    );
    if (activeProviders.length > 0) {
      return activeProviders.some((p) => !displayedProviderIds.has(p.id));
    }
    if (currentAppSync.activeProviderId) {
      return !displayedProviderIds.has(currentAppSync.activeProviderId);
    }
    return !hasDisplayedActiveToken;
  })();

  const showTopDeactivateButton =
    Boolean(currentAppSync?.isActive) &&
    (!isAuthenticated ||
      tokensQuery.isError ||
      (!tokensQuery.isLoading &&
        (selectedApp.supportsOfficialSwitch
          ? !hasDisplayedActiveToken
          : hasUnmatchedActiveZhudongProvider)));

  const currentAppActionPrefix = `${selectedConfigAppId}:`;
  const hasPendingInjectCurrentApp = Array.from(injectingKeys).some((key) =>
    key.startsWith(currentAppActionPrefix),
  );
  const hasPendingDeactivateCurrentApp = Array.from(deactivatingKeys).some(
    (key) => key.startsWith(currentAppActionPrefix),
  );
  const anyActionPendingCurrentApp =
    hasPendingInjectCurrentApp ||
    hasPendingDeactivateCurrentApp ||
    quickCreating ||
    switchOfficialMutation.isPending ||
    batchInjectMutation.isPending ||
    migrateLegacyMutation.isPending;

  const hasRecommendedGroupToken = useMemo(() => {
    const targetGroups =
      effectiveRecommendedGroups.length > 0
        ? effectiveRecommendedGroups
        : [primaryRecommendedGroup];
    return enabledTokens.some((tok) =>
      isRecommendedGroup(tok.group, targetGroups),
    );
  }, [enabledTokens, effectiveRecommendedGroups, primaryRecommendedGroup]);

  const selectedToolInfo = selectedApp.toolName
    ? toolVersionByName.get(selectedApp.toolName)
    : undefined;
  const selectedToolDetecting = Boolean(
    selectedApp.toolName && installReports === null && !selectedToolInfo,
  );
  const selectedToolBroken = Boolean(selectedToolInfo?.installed_but_broken);
  const selectedToolInstalled = Boolean(
    (selectedToolInfo?.version && !selectedToolInfo.installed_but_broken) ||
      (!selectedToolInfo?.installed_but_broken &&
        selectedApp.toolName &&
        (installReports?.[selectedApp.toolName]?.installs.length ?? 0) > 0),
  );
  const selectedToolDesktopManaged = Boolean(
    selectedApp.toolName &&
      isDesktopManagedTool(selectedApp.toolName, installReports),
  );
  const selectedToolNodeGap = selectedToolInfo?.update_blocked_by_node ?? null;
  const selectedToolUpdatable = Boolean(
    selectedToolInstalled &&
      !selectedToolDesktopManaged &&
      !selectedToolNodeGap &&
      selectedToolInfo?.version &&
      selectedToolInfo.latest_version &&
      isUpdateAvailable(
        selectedToolInfo.version,
        selectedToolInfo.latest_version,
      ),
  );
  const selectedToolBusyAction = selectedApp.toolName
    ? busyTools.get(selectedApp.toolName)
    : undefined;
  const selectedToolProgress = selectedApp.toolName
    ? toolProgress.get(selectedApp.toolName)
    : undefined;
  const selectedToolProgressLine =
    selectedToolProgress?.stage === "running"
      ? selectedToolProgress.line
      : undefined;
  const selectedToolProgressPercent =
    selectedToolProgress?.stage === "running"
      ? selectedToolProgress.percent
      : undefined;
  const showSelectedToolProgress = Boolean(selectedToolBusyAction);

  const selectedDesktopInstallerId = getDesktopInstallerId(selectedApp.id);
  const selectedDesktopInstalled = Boolean(
    desktopInstalledByApp[selectedApp.id],
  );
  const selectedInstallerBusy = selectedDesktopInstallerId
    ? desktopInstaller.busyApps.has(selectedDesktopInstallerId)
    : false;
  const selectedInstallerProgress = selectedDesktopInstallerId
    ? desktopInstaller.progressByApp.get(selectedDesktopInstallerId)
    : undefined;
  const showSelectedInstallerProgress = Boolean(
    selectedDesktopInstallerId &&
      (selectedInstallerBusy ||
        (selectedInstallerProgress &&
          selectedInstallerProgress.stage !== "done" &&
          selectedInstallerProgress.stage !== "error")),
  );
  const isRestartingCurrentApp =
    restartingAppId === selectedApp.id && restartAndOpenMutation.isPending;

  const supportsLocalProxy =
    currentAppSync?.supportsLocalProxy ?? selectedApp.supportsLocalProxy;
  const appModeQuery = useAppMode(selectedConfigAppId, supportsLocalProxy);
  const backendProxyEnabled =
    supportsLocalProxy && !appModeQuery.isPlaceholderData
      ? appModeQuery.data?.mode === "route" ||
        appModeQuery.data?.mode === "stack"
      : false;

  useEffect(() => {
    if (
      !supportsLocalProxy ||
      !appModeQuery.data ||
      appModeQuery.isPlaceholderData
    ) {
      return;
    }
    if (userTouchedProxyAppsRef.current.has(selectedConfigAppId)) {
      return;
    }
    const isRouted =
      appModeQuery.data.mode === "route" || appModeQuery.data.mode === "stack";
    setProxyModeByApp((prev) =>
      prev[selectedConfigAppId] === isRouted
        ? prev
        : { ...prev, [selectedConfigAppId]: isRouted },
    );
  }, [
    selectedConfigAppId,
    supportsLocalProxy,
    appModeQuery.data,
    appModeQuery.isPlaceholderData,
  ]);

  const localProxyEnabled =
    proxyModeByApp[selectedConfigAppId] ?? backendProxyEnabled;

  const handleCopyEndpoint = async () => {
    try {
      await copyText(selectedApp.endpoint);
      toast.success(`已复制 ${selectedApp.name} 端点地址`);
    } catch (error) {
      toast.error("复制失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleCopyQq = async () => {
    try {
      await copyText(qqGroup);
      toast.success(`已复制官方 QQ 群号：${qqGroup}`);
    } catch {
      toast.info(`官方 QQ 交流群：${qqGroup}`);
    }
  };

  const handleOpenCreateModal = () => {
    if (!isAccountLoggedIn) {
      toast.info("新建站内分组密钥需要先登录诛冬账号");
      onOpenLogin();
      return;
    }
    setNewTokenName(`${selectedApp.shortName}-诛冬专属`);
    const initialGroup =
      availableGroups.length > 0 &&
      !availableGroups.some((g) => g.name === primaryRecommendedGroup)
        ? availableGroups[0].name
        : primaryRecommendedGroup;
    setNewTokenGroup(initialGroup);
    setNewTokenUnlimited(true);
    setNewTokenBudgetCny("20");
    setInjectAfterCreate(true);
    setCreateOpen(true);
  };

  const handleCreateTokenSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (createSubmittingRef.current || createTokenMutation.isPending) return;
    const name = newTokenName.trim();
    if (!name) {
      toast.error("请输入密钥名称");
      return;
    }
    let remainQuota: number | undefined;
    if (!newTokenUnlimited) {
      const cny = Number.parseFloat(newTokenBudgetCny.trim());
      if (!Number.isFinite(cny) || cny <= 0) {
        toast.error("请输入大于 0 的有效额度金额（元）");
        return;
      }
      remainQuota = Math.max(1, Math.round(cny * quotaPerUnit));
    }

    createSubmittingRef.current = true;
    const targetApp = selectedApp;
    const shouldInject = injectAfterCreate;
    let createdToken: ZhudongToken | null = null;
    let resolvedGroup = newTokenGroup || "default";
    try {
      const created = await createTokenMutation.mutateAsync({
        name,
        group: newTokenGroup,
        unlimitedQuota: newTokenUnlimited,
        remainQuota,
        expiredTime: -1,
      });
      toast.success(`已创建分组密钥「${created.name}」`);
      setCreateOpen(false);
      resolvedGroup = created.group || newTokenGroup || "default";
      createdToken = created.group
        ? created
        : { ...created, group: resolvedGroup };
    } catch (error) {
      toast.error("创建密钥失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      createSubmittingRef.current = false;
    }

    if (createdToken && shouldInject) {
      const options = getModelOptionsFor(
        targetApp,
        resolvedGroup,
        createdToken,
      );
      if (options.length === 0) {
        toast.warning(
          `密钥「${createdToken.name}」已创建，但分组「${resolvedGroup}」当前暂无可用模型，未自动写入 ${targetApp.name}`,
        );
      } else {
        await handleInjectToken(createdToken, options[0], targetApp);
      }
    }
  };

  const handleQuickCreateAndInject = async () => {
    if (quickCreatingRef.current || quickCreating) return;
    if (!isAccountLoggedIn) {
      onOpenLogin();
      return;
    }
    const targetApp = selectedApp;
    const targetConfigAppId = getZhudongConfigAppId(targetApp);
    const prefix = `${targetConfigAppId}:`;
    if (
      Array.from(injectingKeysRef.current).some((k) => k.startsWith(prefix)) ||
      Array.from(deactivatingKeysRef.current).some((k) =>
        k.startsWith(prefix),
      ) ||
      batchSubmittingRef.current
    ) {
      return;
    }
    quickCreatingRef.current = true;
    setQuickCreating(true);
    try {
      const created = await createTokenMutation.mutateAsync({
        name: `${targetApp.shortName}-${primaryRecommendedGroup.slice(0, 12)}`,
        group: primaryRecommendedGroup,
        unlimitedQuota: true,
        expiredTime: -1,
      });
      const group = created.group || primaryRecommendedGroup;
      const modelOptions = getModelOptionsFor(targetApp, group, created);
      const model = modelOptions[0] ?? "";
      if (!model) {
        toast.warning(
          `已创建「${group}」密钥，但该分组当前暂无可用模型，未自动写入 ${targetApp.name}`,
        );
        return;
      }
      const claudeTiers =
        targetApp.id === "claude" || targetApp.id === "claude-desktop"
          ? deriveClaudeTierModels(model, modelOptions)
          : {};
      const codexExtraModels =
        targetConfigAppId === "codex"
          ? deriveCodexCatalogExtraModels(model, modelOptions)
          : undefined;
      const result = await injectMutation.mutateAsync({
        app: targetConfigAppId,
        tokenId: created.id > 0 ? created.id : null,
        apiKey: created.key,
        tokenName: created.name,
        group,
        model,
        ...(codexExtraModels ? { extraModels: codexExtraModels } : {}),
        ...claudeTiers,
        apiFormat: deriveApiFormat(targetConfigAppId, model),
        activate: true,
        enableProxyRoute: supportsLocalProxy ? localProxyEnabled : false,
      });
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary ||
          `已自动创建「${primaryRecommendedGroup}」密钥并启用到 ${targetApp.name}`,
      );
    } catch (error) {
      toast.error("一键创建并接入失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      quickCreatingRef.current = false;
      setQuickCreating(false);
    }
  };

  const handleInjectToken = async (
    token: ZhudongToken,
    model: string,
    appOverride?: ZhudongAppSpec,
  ) => {
    const trimmedModel = model.trim();
    if (!trimmedModel) {
      toast.warning("该分组当前暂无可用模型，无法写入配置");
      return;
    }
    const targetApp = appOverride ?? selectedApp;
    const targetConfigAppId = getZhudongConfigAppId(targetApp);
    const prefix = `${targetConfigAppId}:`;
    if (
      Array.from(injectingKeysRef.current).some((k) => k.startsWith(prefix)) ||
      Array.from(deactivatingKeysRef.current).some((k) =>
        k.startsWith(prefix),
      ) ||
      batchSubmittingRef.current
    ) {
      return;
    }
    const keyId = `${targetConfigAppId}:tok-${token.id}`;
    const targetSync = syncByApp.get(targetConfigAppId);
    const targetSupportsLocalProxy =
      targetSync?.supportsLocalProxy ?? targetApp.supportsLocalProxy;
    const targetLocalProxyEnabled =
      proxyModeByApp[targetConfigAppId] ??
      (targetConfigAppId === selectedConfigAppId ? backendProxyEnabled : false);
    const modelOptions = getModelOptionsFor(targetApp, token.group, token);
    const claudeTiers =
      targetApp.id === "claude" || targetApp.id === "claude-desktop"
        ? deriveClaudeTierModels(trimmedModel, modelOptions)
        : {};
    const codexExtraModels =
      targetConfigAppId === "codex"
        ? deriveCodexCatalogExtraModels(trimmedModel, modelOptions)
        : undefined;
    injectingKeysRef.current.add(keyId);
    setInjectingKeys((prev) => {
      const next = new Set(prev);
      next.add(keyId);
      return next;
    });
    try {
      const result = await injectMutation.mutateAsync({
        app: targetConfigAppId,
        tokenId: token.id > 0 ? token.id : null,
        apiKey: token.key,
        tokenName: token.name,
        group: token.group || "default",
        model: trimmedModel,
        ...(codexExtraModels ? { extraModels: codexExtraModels } : {}),
        ...claudeTiers,
        apiFormat: deriveApiFormat(targetConfigAppId, trimmedModel),
        activate: true,
        enableProxyRoute: targetSupportsLocalProxy
          ? targetLocalProxyEnabled
          : false,
      });
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary ||
          `已将「${token.name}」同步并启用至 ${targetApp.name}`,
      );
    } catch (error) {
      toast.error(`写入 ${targetApp.name} 配置失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      injectingKeysRef.current.delete(keyId);
      setInjectingKeys((prev) => {
        if (!prev.has(keyId)) return prev;
        const next = new Set(prev);
        next.delete(keyId);
        return next;
      });
    }
  };

  const handleDeactivateToken = async (token?: ZhudongToken) => {
    const targetApp = selectedApp;
    const targetConfigAppId = getZhudongConfigAppId(targetApp);
    const prefix = `${targetConfigAppId}:`;
    if (
      Array.from(injectingKeysRef.current).some((k) => k.startsWith(prefix)) ||
      Array.from(deactivatingKeysRef.current).some((k) =>
        k.startsWith(prefix),
      ) ||
      batchSubmittingRef.current
    ) {
      return;
    }
    const keyId = token
      ? `${targetConfigAppId}:tok-${token.id}`
      : `${targetConfigAppId}:__active__`;
    deactivatingKeysRef.current.add(keyId);
    setDeactivatingKeys((prev) => {
      const next = new Set(prev);
      next.add(keyId);
      return next;
    });
    try {
      const result = await deactivateMutation.mutateAsync({
        app: targetConfigAppId,
        providerId: token
          ? token.id > 0
            ? `zhudong-tok-${token.id}`
            : `zhudong-quick-${targetConfigAppId}`
          : undefined,
      });
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary ||
          (targetApp.supportsOfficialSwitch
            ? `已关闭 ${targetApp.name} 的诛冬配置并还原官方配置`
            : `已从 ${targetApp.name} 移除当前诛冬配置`),
      );
    } catch (error) {
      toast.error(`关闭 ${targetApp.name} 诛冬配置失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      deactivatingKeysRef.current.delete(keyId);
      setDeactivatingKeys((prev) => {
        if (!prev.has(keyId)) return prev;
        const next = new Set(prev);
        next.delete(keyId);
        return next;
      });
    }
  };

  const handleSwitchOfficial = async () => {
    const targetApp = selectedApp;
    const targetConfigAppId = getZhudongConfigAppId(targetApp);
    try {
      const result =
        await switchOfficialMutation.mutateAsync(targetConfigAppId);
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary || `${targetApp.name} 已还原至官方账号配置`,
      );
    } catch (error) {
      toast.error("切回官方账号失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const pickDefaultBatchTokenForApp = (
    app: ZhudongAppSpec,
  ): ZhudongToken | undefined => {
    const recGroups =
      hasLiveGroupFilter && availableGroups.length > 0
        ? app.recommendedGroups.filter((g) => usableGroupNameSet.has(g))
        : app.recommendedGroups;
    const isCompatible = (t: ZhudongToken) =>
      !isTokenGroupUnavailable(t) &&
      getModelOptionsFor(app, t.group, t).length > 0;
    return (
      enabledTokens.find(
        (t) => isRecommendedGroup(t.group, recGroups) && isCompatible(t),
      ) ??
      enabledTokens.find((t) => isCompatible(t)) ??
      enabledTokens.find((t) => isRecommendedGroup(t.group, recGroups)) ??
      (hasLiveGroupFilter && availableGroups.length > 0
        ? enabledTokens.find((t) => usableGroupNameSet.has(t.group))
        : undefined) ??
      enabledTokens[0]
    );
  };

  useEffect(() => {
    if (!batchOpen || enabledTokens.length === 0) return;
    const enabledIds = new Set(enabledTokens.map((t) => t.id));
    setBatchTokenByApp((prev) => {
      let changed = false;
      const next: Partial<Record<ZhudongManagedAppId, number>> = { ...prev };
      for (const app of ZHUDONG_APPS) {
        const existing = next[app.id];
        if (existing === undefined || !enabledIds.has(existing)) {
          const match = pickDefaultBatchTokenForApp(app);
          if (match) {
            for (const linkedId of getLinkedBatchApps(app.id)) {
              next[linkedId] = match.id;
            }
            changed = true;
          }
        }
      }
      return changed ? next : prev;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    availableGroups.length,
    batchOpen,
    enabledTokens,
    hasLiveGroupFilter,
    hasLivePricing,
    pricingQuery.data?.models,
    usableGroupNameSet,
  ]);

  const handleOpenBatchModal = () => {
    if (!isAuthenticated) {
      toast.info("请先登录诛冬账户或配置单 Key 后再使用一键全家桶配置");
      onOpenLogin();
      return;
    }
    const defaults: Partial<Record<ZhudongManagedAppId, number>> = {};
    for (const app of ZHUDONG_APPS) {
      const match = pickDefaultBatchTokenForApp(app);
      if (match) {
        for (const linkedId of getLinkedBatchApps(app.id)) {
          if (defaults[linkedId] === undefined) {
            defaults[linkedId] = match.id;
          }
        }
      }
    }
    setBatchTokenByApp(defaults);
    setBatchOpen(true);
  };

  const getBatchTokenForApp = (
    appId: ZhudongManagedAppId,
  ): ZhudongToken | undefined => {
    const chosenId = batchTokenByApp[appId];
    return enabledTokens.find((t) => t.id === chosenId) ?? enabledTokens[0];
  };

  const getBatchModelForApp = (
    appSpec: ZhudongAppSpec,
    token?: ZhudongToken,
  ): string => {
    if (!token) return "";
    return getModelOptionsFor(appSpec, token.group, token)[0] ?? "";
  };

  const batchUniqueConfigCount = useMemo(() => {
    const set = new Set<AppId>();
    for (const appId of batchSelectedApps) {
      const spec = ZHUDONG_APPS.find((a) => a.id === appId);
      if (spec) set.add(getZhudongConfigAppId(spec));
    }
    return set.size;
  }, [batchSelectedApps]);

  const batchCompatibilitySummary = (() => {
    const seen = new Set<AppId>();
    let validCount = 0;
    let skippedCount = 0;
    for (const appId of batchSelectedApps) {
      const appSpec = ZHUDONG_APPS.find((a) => a.id === appId);
      if (!appSpec) continue;
      const configAppId = getZhudongConfigAppId(appSpec);
      if (seen.has(configAppId)) continue;
      seen.add(configAppId);
      const tok = getBatchTokenForApp(appId);
      if (!tok) {
        skippedCount += 1;
        continue;
      }
      const batchModel = getBatchModelForApp(appSpec, tok);
      if (isTokenGroupUnavailable(tok) || !batchModel) {
        skippedCount += 1;
      } else {
        validCount += 1;
      }
    }
    return { validCount, skippedCount };
  })();

  const bothDshBatchSelected =
    batchSelectedApps.includes("dsh") &&
    batchSelectedApps.includes("dsh-desktop");

  const handleMigrateLegacyDomains = async () => {
    if (migrateLegacyMutation.isPending) return;
    try {
      const report = await migrateLegacyMutation.mutateAsync();
      if (report.failedCount === 0 && report.migratedCount > 0) {
        toast.success(
          `已完成域名迁移：已更新 ${report.migratedCount} 项配置至 ${ZHUDONG_SITE_HOST}`,
        );
      } else if (report.failedCount > 0 && report.migratedCount > 0) {
        toast.warning(
          `部分配置迁移完成（成功 ${report.migratedCount}，失败 ${report.failedCount}）`,
          {
            description: report.errors.join("；") || undefined,
          },
        );
      } else if (report.failedCount > 0) {
        toast.error("域名迁移失败", {
          description: report.errors.join("；") || undefined,
        });
      } else {
        toast.info("未发现需要迁移的旧域名配置");
      }
    } catch (error) {
      toast.error("一键迁移旧域名失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleConfirmBatchInject = async () => {
    if (batchSubmittingRef.current || batchInjectMutation.isPending) return;
    if (batchSelectedApps.length === 0) {
      toast.warning("请至少选择一个要配置的 AI 应用");
      return;
    }
    const requests: ZhudongInjectRequest[] = [];
    const skippedApps: string[] = [];
    const seenConfigApps = new Set<AppId>();
    for (const appId of batchSelectedApps) {
      const appSpec = ZHUDONG_APPS.find((a) => a.id === appId);
      if (!appSpec) continue;
      const configAppId = getZhudongConfigAppId(appSpec);
      if (seenConfigApps.has(configAppId)) continue;
      const tok = getBatchTokenForApp(appId);
      if (!tok) continue;
      seenConfigApps.add(configAppId);
      const group = tok.group || "default";
      const modelOptions = getModelOptionsFor(appSpec, tok.group, tok);
      const batchModel = getBatchModelForApp(appSpec, tok);
      if (isTokenGroupUnavailable(tok) || !batchModel) {
        skippedApps.push(appSpec.shortName);
        continue;
      }
      const apiFormat = deriveApiFormat(configAppId, batchModel);
      const needsProxy = batchNeedsProxyRoute(appSpec, batchModel, apiFormat);
      const claudeTiers =
        appSpec.id === "claude" || appSpec.id === "claude-desktop"
          ? deriveClaudeTierModels(batchModel, modelOptions)
          : {};
      const codexExtraModels =
        configAppId === "codex"
          ? deriveCodexCatalogExtraModels(batchModel, modelOptions)
          : undefined;
      requests.push({
        app: configAppId,
        tokenId: tok.id > 0 ? tok.id : null,
        apiKey: tok.key,
        tokenName: tok.name,
        group,
        model: batchModel,
        ...(codexExtraModels ? { extraModels: codexExtraModels } : {}),
        ...claudeTiers,
        apiFormat,
        activate: true,
        enableProxyRoute: needsProxy ? true : false,
      });
    }

    if (requests.length === 0) {
      if (skippedApps.length > 0) {
        toast.warning("所选应用对应的密钥分组均无可用模型，已跳过写入", {
          description: `请为 ${skippedApps.join("、")} 切换其他可用分组的密钥`,
        });
      } else {
        toast.warning(
          "尚未找到可用（已启用）密钥，请先新建或启用至少一把 API 密钥",
        );
      }
      return;
    }

    batchSubmittingRef.current = true;
    try {
      const results = await batchInjectMutation.mutateAsync(requests);
      for (const req of requests) {
        userTouchedProxyAppsRef.current.delete(req.app);
      }
      const okCount = results.filter(
        (r) => r.activated || r.proxyRouted,
      ).length;
      toast.success(
        batchUniqueConfigCount < batchSelectedApps.length
          ? `全家桶配置完成：已写入 ${results.length} 份配置（覆盖 ${batchSelectedApps.length} 款客户端，激活 ${okCount} 份）`
          : `全家桶配置完成：已写入 ${results.length} 款应用（激活 ${okCount} 款）`,
        {
          description:
            skippedApps.length > 0
              ? `已跳过无可用模型的应用：${skippedApps.join("、")}`
              : undefined,
        },
      );
      setBatchOpen(false);
    } catch (error) {
      toast.error("一键全家桶配置失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      batchSubmittingRef.current = false;
    }
  };

  const handleRestartAndOpenApp = async () => {
    if (restartingAppId !== null || restartAndOpenMutation.isPending) return;
    const targetApp = selectedApp;
    setRestartingAppId(targetApp.id);
    try {
      const result = await restartAndOpenMutation.mutateAsync(targetApp.id);
      toast.success(result.message || `已打开 ${targetApp.name}`);
    } catch (error) {
      toast.error(`打开 ${targetApp.name} 失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      setRestartingAppId((prev) => (prev === targetApp.id ? null : prev));
    }
  };

  const handleSpeedCheck = async () => {
    const targetApp = selectedApp;
    const targetConfigAppId = getZhudongConfigAppId(targetApp);
    const targetSync = currentAppSync;
    if (
      targetSync?.activeProviderId &&
      !targetSync.isOfficialActive &&
      !STREAM_CHECK_UNSUPPORTED_APPS.has(targetConfigAppId)
    ) {
      await checkProvider(
        targetSync.activeProviderId,
        targetSync.activeProviderName || `${targetApp.name} · 诛冬API`,
        targetConfigAppId,
      );
      return;
    }

    if (probingGatewayAppsRef.current.has(targetConfigAppId)) return;
    probingGatewayAppsRef.current.add(targetConfigAppId);
    setProbingGatewayApps((prev) => {
      const next = new Set(prev);
      next.add(targetConfigAppId);
      return next;
    });
    const started = performance.now();
    try {
      const status = await zhudongApi.getSiteStatus(activeBaseUrl);
      const latencyMs = Math.max(1, Math.round(performance.now() - started));
      toast.success(`诛冬网关连通正常（${latencyMs}ms）`, {
        description: status.systemName
          ? `${status.systemName} · ${activeBaseUrl}`
          : activeBaseUrl,
        closeButton: true,
      });
    } catch (error) {
      toast.error("诛冬网关不可达", {
        description: extractErrorMessage(error) || activeBaseUrl,
        closeButton: true,
      });
    } finally {
      probingGatewayAppsRef.current.delete(targetConfigAppId);
      setProbingGatewayApps((prev) => {
        if (!prev.has(targetConfigAppId)) return prev;
        const next = new Set(prev);
        next.delete(targetConfigAppId);
        return next;
      });
    }
  };

  const handleClearTokenModelLimits = async (
    token: ZhudongToken,
    groupModels: readonly string[],
  ) => {
    if (!isAccountLoggedIn || token.id <= 0) return;
    if (clearingLimitTokenIdsRef.current.has(token.id)) return;
    clearingLimitTokenIdsRef.current.add(token.id);
    setClearingLimitTokenIds((prev) => {
      const next = new Set(prev);
      next.add(token.id);
      return next;
    });
    try {
      await clearModelLimitsMutation.mutateAsync(token.id);
      const tokenSuffix = `:tok-${token.id}`;
      setSelectedModels((prev) => {
        let changed = false;
        const next: Record<string, string> = {};
        for (const [k, v] of Object.entries(prev)) {
          if (k.endsWith(tokenSuffix)) {
            changed = true;
          } else {
            next[k] = v;
          }
        }
        return changed ? next : prev;
      });
      const modelsHint =
        groupModels.length > 0
          ? `，当前分组可用模型：${groupModels.slice(0, 4).join("、")}${groupModels.length > 4 ? " 等" : ""}`
          : "";
      const activeHint = isTokenActiveInCurrentApp(token)
        ? "；请点击「更新」将正确模型重新写入客户端"
        : "";
      toast.success(
        `已解除密钥「${token.name}」的模型限制${modelsHint}${activeHint}`,
      );
    } catch (error) {
      toast.error("解除令牌模型限制失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      clearingLimitTokenIdsRef.current.delete(token.id);
      setClearingLimitTokenIds((prev) => {
        if (!prev.has(token.id)) return prev;
        const next = new Set(prev);
        next.delete(token.id);
        return next;
      });
    }
  };

  const handleDeleteToken = async () => {
    if (!deleteTarget || deletingRef.current) return;
    const target = deleteTarget;
    deletingRef.current = true;
    try {
      await deleteTokenMutation.mutateAsync(target.id);
      toast.success(`已删除密钥「${target.name}」`);
    } catch (error) {
      toast.error("删除密钥失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      deletingRef.current = false;
      setDeleteTarget(null);
    }
  };

  const activeProviderChecking =
    probingGatewayApps.has(selectedConfigAppId) ||
    (currentAppSync?.activeProviderId
      ? isChecking(currentAppSync.activeProviderId, selectedConfigAppId)
      : false);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <AppPageHeader
        icon={
          <Sparkles className="h-5 w-5 text-action-text" strokeWidth={1.7} />
        }
        title="我的 AI 应用"
        actions={
          <div className="flex shrink-0 items-center gap-1.5">
            <Button
              type="button"
              variant="neutral"
              size="compact"
              onClick={onOpenTutorial}
            >
              <PlayCircle className="h-3.5 w-3.5 text-action-text" />
              使用教程
            </Button>
            <Button
              type="button"
              variant="neutral"
              size="compact"
              onClick={() => {
                void settingsApi.openExternal(activeBaseUrl).catch((error) => {
                  toast.error("打开官网失败", {
                    description: extractErrorMessage(error) || undefined,
                  });
                });
              }}
            >
              <Globe className="h-3.5 w-3.5 text-action-text" />
              访问官网
            </Button>
            <Button
              type="button"
              variant="quiet"
              size="compact"
              onClick={() => {
                void settingsApi.openExternal(docsUrl).catch((error) => {
                  toast.error("打开官网文档失败", {
                    description: extractErrorMessage(error) || undefined,
                  });
                });
              }}
              className="hidden lg:inline-flex"
            >
              <BookOpen className="h-3.5 w-3.5" />
              官网文档
            </Button>
            <Button
              type="button"
              variant="quiet"
              size="compact"
              onClick={onNavigateWallet}
            >
              <Wallet className="h-3.5 w-3.5" />
              快速充值
            </Button>
            <Button
              type="button"
              variant="quiet"
              size="compact"
              onClick={() => void handleCopyQq()}
              className="hidden xl:inline-flex"
            >
              <MessageCircle className="h-3.5 w-3.5" />
              QQ群 {qqGroup}
            </Button>
          </div>
        }
      />

      <div
        id="main-content"
        className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-stable px-6 pb-10 pt-4"
      >
        <div className="mx-auto flex w-full max-w-[1060px] flex-col gap-5">
          {/* 0. Legacy Domain Migration Banner */}
          {legacyDomainApps.length > 0 && (
            <section
              aria-label="旧域名迁移提醒"
              className="flex flex-wrap items-center justify-between gap-3 rounded-panel border border-warning/45 bg-warning-soft px-4 py-3 text-warning-text"
            >
              <div className="flex min-w-0 flex-1 items-start gap-2.5">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                <div className="min-w-0 space-y-0.5">
                  <div className="text-[13px] font-semibold">
                    检测到 {legacyDomainApps.length}{" "}
                    款客户端配置仍在使用旧域名（已停用），建议立即迁移至新域名{" "}
                    {ZHUDONG_SITE_HOST}
                  </div>
                  {legacyDomainAppNames.length > 0 && (
                    <div className="text-[12px] opacity-90">
                      待迁移客户端：{legacyDomainAppNames.join("、")}
                    </div>
                  )}
                </div>
              </div>
              <Button
                type="button"
                variant="solid"
                size="compact"
                disabled={migrateLegacyMutation.isPending}
                onClick={() => void handleMigrateLegacyDomains()}
                className="shrink-0"
              >
                {migrateLegacyMutation.isPending ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <RefreshCw className="h-3.5 w-3.5" />
                )}
                一键迁移全部至 {ZHUDONG_SITE_HOST}
              </Button>
            </section>
          )}

          {/* 1. Horizontal Scrollable 12-App Selector Strip */}
          <section aria-label="AI 应用切换栏" className="space-y-2">
            <div className="flex items-center justify-between">
              <span className="text-caption font-medium text-fg-2">
                选择要管理的 AI 客户端（已安装优先，推荐 WorkBuddy、DeepSeek、
                DSH Desktop、Codex 等官方桌面端）
              </span>
              <button
                type="button"
                onClick={onNavigateTools}
                className="text-caption font-medium text-action-text hover:underline"
              >
                前往客户端安装中心 →
              </button>
            </div>
            <div
              ref={appStripRef}
              className="zd-h-scroll flex gap-2 overflow-x-auto pb-1.5"
            >
              {sortedApps.map((app) => {
                const isSelected = app.id === selectedAppId;
                const sync = syncByApp.get(getZhudongConfigAppId(app));
                const activeLegacy = isAppActiveLegacyDomain(sync);
                const toolVer = app.toolName
                  ? toolVersionByName.get(app.toolName)
                  : undefined;
                const isDesktopAppInstalled = Boolean(
                  desktopInstalledByApp[app.id],
                );
                const isToolInstalled = app.toolName
                  ? Boolean(
                      (toolVer?.version && !toolVer.installed_but_broken) ||
                        (!toolVer?.installed_but_broken &&
                          (installReports?.[app.toolName]?.installs.length ??
                            0) > 0),
                    )
                  : false;
                return (
                  <button
                    key={app.id}
                    type="button"
                    onClick={() => {
                      userManuallySelectedAppRef.current = true;
                      setSelectedAppId(app.id);
                    }}
                    className={cn(
                      "group relative flex shrink-0 items-center gap-2.5 rounded-panel border px-3.5 py-2.5 text-start transition-[transform,border-color,background-color,box-shadow] duration-150 active:scale-[0.985]",
                      isSelected
                        ? "border-[var(--zd-brand-border)] bg-surface shadow-v7-sm ring-1 ring-[var(--zd-brand-border)]"
                        : "border-border bg-card/70 hover:border-border-strong hover:bg-surface",
                    )}
                  >
                    <AppGlyph
                      app={getZhudongConfigAppId(app)}
                      badge={app.glyphBadge}
                      size={20}
                      badgeClassName="bg-surface"
                    />
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span
                          className={cn(
                            "whitespace-nowrap text-[13px] font-semibold",
                            isSelected
                              ? "text-fg-1"
                              : "text-fg-2 group-hover:text-fg-1",
                          )}
                        >
                          {app.shortName}
                        </span>
                        {sync?.isActive && (
                          <span
                            title={
                              activeLegacy ? "旧域名待迁移" : "已启用诛冬API"
                            }
                            className={cn(
                              "h-2 w-2 shrink-0 rounded-full",
                              activeLegacy
                                ? "bg-warning shadow-[0_0_0_3px_var(--warning-soft)]"
                                : "bg-success shadow-[0_0_0_3px_var(--success-soft)]",
                            )}
                          />
                        )}
                      </div>
                      <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-fg-3">
                        {app.isDesktopClient ? (
                          isDesktopAppInstalled ? (
                            <span className="font-medium text-success-text">
                              已安装 · 桌面端
                            </span>
                          ) : isToolInstalled ? (
                            <span className="font-medium text-success-text">
                              已安装
                            </span>
                          ) : desktopClientsQuery.isPending ? (
                            <span>检测中...</span>
                          ) : app.featured ? (
                            <span className="font-medium text-action-text">
                              桌面端 · 推荐
                            </span>
                          ) : (
                            <span>未安装 · 桌面端</span>
                          )
                        ) : app.toolName ? (
                          toolVer?.installed_but_broken ? (
                            <span className="font-medium text-warning-text">
                              客户端异常
                            </span>
                          ) : isToolInstalled ? (
                            <span className="font-medium text-success-text">
                              已安装
                            </span>
                          ) : installReports === null && !toolVer ? (
                            <span>检测中...</span>
                          ) : (
                            <span>未安装</span>
                          )
                        ) : (
                          <span>桌面端</span>
                        )}
                        {sync?.isActive && (
                          <>
                            <span>·</span>
                            {activeLegacy ? (
                              <span className="font-medium text-warning-text">
                                旧域名待迁移
                              </span>
                            ) : (
                              <span className="font-medium text-action-text">
                                诛冬生效
                              </span>
                            )}
                          </>
                        )}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </section>

          {/* 2. Selected App Workspace Header & Action Toolbar */}
          <section className="zd-hero rounded-panel p-5">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="flex min-w-0 items-start gap-3.5">
                <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-border bg-surface shadow-v7-sm">
                  <AppGlyph
                    app={selectedConfigAppId}
                    badge={selectedApp.glyphBadge}
                    size={26}
                    badgeClassName="bg-surface"
                  />
                </div>
                <div className="min-w-0 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="m-0 text-[18px] font-semibold text-fg-1">
                      {selectedApp.name}
                    </h2>
                    <span className="rounded-full bg-subtle px-2 py-0.5 text-[11px] font-medium text-fg-2">
                      {selectedApp.protocol}
                    </span>
                    {currentAppSync?.isActive ? (
                      currentAppActiveLegacy ? (
                        <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2.5 py-0.5 text-[11px] font-semibold text-warning-text">
                          <AlertTriangle className="h-3 w-3" />
                          旧域名待迁移
                          {currentAppSync.activeProviderName
                            ? ` · ${currentAppSync.activeProviderName}`
                            : ""}
                        </span>
                      ) : (
                        <span className="inline-flex items-center gap-1 rounded-full bg-success-soft px-2.5 py-0.5 text-[11px] font-semibold text-success-text">
                          <Check className="h-3 w-3" />
                          诛冬线路生效中
                          {currentAppSync.activeProviderName
                            ? ` · ${currentAppSync.activeProviderName}`
                            : ""}
                          {currentActiveProvider?.model
                            ? ` · 模型 ${currentActiveProvider.model}`
                            : ""}
                        </span>
                      )
                    ) : currentAppSync?.isOfficialActive ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-subtle px-2.5 py-0.5 text-[11px] font-medium text-fg-2">
                        <Shield className="h-3 w-3" />
                        官方原版配置
                      </span>
                    ) : (
                      <span className="inline-flex items-center gap-1 rounded-full bg-subtle px-2.5 py-0.5 text-[11px] font-medium text-fg-3">
                        尚未接入诛冬线路
                      </span>
                    )}
                  </div>
                  <p className="m-0 text-caption text-fg-2">
                    {selectedApp.tagline}
                  </p>
                </div>
              </div>

              {/* Quick actions */}
              <div className="flex flex-wrap items-center gap-2">
                {selectedDesktopInstallerId ? (
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    disabled={selectedInstallerBusy}
                    aria-busy={selectedInstallerBusy}
                    title={
                      selectedDesktopInstallerId === "codex"
                        ? "下载并启动 OpenAI 官方 Codex 桌面客户端安装向导（Windows 为官方 MSIX，macOS 为 DMG）"
                        : `下载并启动 ${selectedApp.name} 官方图形安装向导（可自选安装位置并创建桌面快捷方式）`
                    }
                    onClick={() =>
                      void desktopInstaller.downloadAndLaunch(
                        selectedDesktopInstallerId,
                        selectedApp.name,
                      )
                    }
                  >
                    {selectedInstallerBusy ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Download className="h-3.5 w-3.5" />
                    )}
                    {selectedInstallerBusy
                      ? "正在下载..."
                      : selectedDesktopInstalled
                        ? "重下安装包"
                        : "下载官方安装包"}
                  </Button>
                ) : (
                  selectedApp.toolName && (
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      disabled={
                        Boolean(selectedToolBusyAction) || selectedToolDetecting
                      }
                      title={
                        selectedToolDetecting
                          ? "正在检测本机客户端安装状态"
                          : selectedToolBroken
                            ? "检测到客户端运行异常，点击前往客户端安装中心排查"
                            : selectedToolNodeGap
                              ? `需要 Node ${selectedToolNodeGap.required}（当前 ${selectedToolNodeGap.current}），点击前往客户端安装中心查看`
                              : selectedToolDesktopManaged
                                ? "由桌面客户端管理更新，点击前往客户端安装中心查看"
                                : selectedToolInstalled &&
                                    !selectedToolUpdatable
                                  ? "已是最新或已安装，点击前往客户端安装中心管理"
                                  : undefined
                      }
                      onClick={() => {
                        if (selectedToolDetecting) return;
                        if (selectedToolBroken) {
                          onNavigateTools();
                        } else if (selectedToolUpdatable) {
                          void handleRunToolAction(
                            [selectedApp.toolName!],
                            "update",
                          );
                        } else if (selectedToolInstalled) {
                          onNavigateTools();
                        } else {
                          void handleRunToolAction(
                            [selectedApp.toolName!],
                            "install",
                          );
                        }
                      }}
                    >
                      {selectedToolBusyAction || selectedToolDetecting ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : selectedToolBroken ? (
                        <AlertTriangle className="h-3.5 w-3.5 text-warning-text" />
                      ) : selectedToolUpdatable ? (
                        <ArrowUpCircle className="h-3.5 w-3.5 text-action-text" />
                      ) : selectedToolInstalled ? (
                        <CheckCircle2 className="h-3.5 w-3.5 text-success-text" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                      {selectedToolBusyAction
                        ? "处理中..."
                        : selectedToolDetecting
                          ? "检测中..."
                          : selectedToolBroken
                            ? "客户端异常"
                            : selectedToolUpdatable
                              ? `升级客户端 (${selectedToolInfo?.latest_version})`
                              : selectedToolInstalled
                                ? selectedToolNodeGap
                                  ? `v${selectedToolInfo?.version} (需升级 Node)`
                                  : selectedToolInfo?.version
                                    ? `已安装 v${selectedToolInfo.version}`
                                    : "已安装"
                                : "安装客户端"}
                    </Button>
                  )
                )}

                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  disabled={activeProviderChecking}
                  onClick={() => void handleSpeedCheck()}
                >
                  {activeProviderChecking ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Activity className="h-3.5 w-3.5" />
                  )}
                  连通性测速
                </Button>

                {showTopDeactivateButton && (
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    disabled={anyActionPendingCurrentApp}
                    title={
                      selectedApp.supportsOfficialSwitch
                        ? `关闭当前诛冬配置并自动还原 ${selectedApp.name} 原有配置（若无则还原官方）`
                        : `从 ${selectedApp.name} 当前配置中移除诛冬配置（保留站内密钥）`
                    }
                    onClick={() => void handleDeactivateToken()}
                    className="text-danger-text hover:bg-danger-soft"
                  >
                    {deactivatingKeys.has(
                      `${selectedConfigAppId}:__active__`,
                    ) ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <PowerOff className="h-3.5 w-3.5" />
                    )}
                    关闭当前配置
                  </Button>
                )}

                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={handleOpenBatchModal}
                >
                  <Layers className="h-3.5 w-3.5 text-action-text" />
                  一键全家桶配置
                </Button>

                <Button
                  type="button"
                  variant="solid"
                  size="compact"
                  onClick={handleOpenCreateModal}
                >
                  <Plus className="h-3.5 w-3.5" />
                  新建分组密钥
                </Button>

                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  disabled={
                    restartingAppId !== null || restartAndOpenMutation.isPending
                  }
                  aria-busy={isRestartingCurrentApp}
                  title={`重启并打开 ${selectedApp.name}（使最新诛冬配置立即生效）`}
                  onClick={() => void handleRestartAndOpenApp()}
                >
                  {isRestartingCurrentApp ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <RotateCw className="h-3.5 w-3.5 text-action-text" />
                  )}
                  {isRestartingCurrentApp ? "正在启动..." : "重启并打开客户端"}
                </Button>
              </div>
            </div>

            {showSelectedToolProgress && (
              <div className="mt-3 space-y-2 rounded-control border border-border bg-subtle px-3 py-2.5 text-caption text-fg-2">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-action-text" />
                    <span
                      className="min-w-0 flex-1 truncate font-mono text-[12px]"
                      title={selectedToolProgressLine}
                    >
                      {selectedToolProgress?.stage === "queued"
                        ? "排队等待前序工具安装完成..."
                        : selectedToolProgressLine ||
                          "正在连接下载源并准备安装..."}
                    </span>
                  </div>
                  {typeof selectedToolProgressPercent === "number" && (
                    <span className="shrink-0 font-semibold tabular-nums text-action-text">
                      {selectedToolProgressPercent}%
                    </span>
                  )}
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/60">
                  {selectedToolProgress?.stage === "queued" ? (
                    <div className="h-full w-1/6 rounded-full bg-fg-3 opacity-30" />
                  ) : typeof selectedToolProgressPercent === "number" ? (
                    <div
                      className="h-full rounded-full bg-action transition-[width] duration-200"
                      style={{ width: `${selectedToolProgressPercent}%` }}
                    />
                  ) : (
                    <div className="tool-progress-indeterminate h-full rounded-full bg-action opacity-85" />
                  )}
                </div>
              </div>
            )}

            {showSelectedInstallerProgress && (
              <div className="mt-3 space-y-2 rounded-control border border-border bg-subtle px-3 py-2.5 text-caption text-fg-2">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-action-text" />
                    <span
                      className="min-w-0 flex-1 truncate font-mono text-[12px]"
                      title={selectedInstallerProgress?.line}
                    >
                      {selectedInstallerProgress?.line ||
                        `正在获取 ${selectedApp.name} 官方最新安装包...`}
                    </span>
                  </div>
                  {typeof selectedInstallerProgress?.percent === "number" && (
                    <span className="shrink-0 font-semibold tabular-nums text-action-text">
                      {selectedInstallerProgress.percent}%
                    </span>
                  )}
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/60">
                  {typeof selectedInstallerProgress?.percent === "number" ? (
                    <div
                      className="h-full rounded-full bg-action transition-[width] duration-200"
                      style={{ width: `${selectedInstallerProgress.percent}%` }}
                    />
                  ) : (
                    <div className="tool-progress-indeterminate h-full rounded-full bg-action opacity-85" />
                  )}
                </div>
              </div>
            )}

            {/* Endpoint + Local Proxy Bar */}
            <div className="mt-4 flex flex-wrap items-center justify-between gap-3 border-t border-border pt-3.5">
              <div className="flex flex-wrap items-center gap-3 text-caption">
                <div className="flex items-center gap-1.5">
                  <span className="text-fg-3">API 端点</span>
                  <button
                    type="button"
                    onClick={() => void handleCopyEndpoint()}
                    className="inline-flex items-center gap-1.5 rounded-md border border-border bg-surface px-2.5 py-1 font-mono text-[12px] text-fg-1 transition-colors hover:border-[var(--zd-brand-border)] hover:text-action-text"
                  >
                    <span>{selectedApp.endpoint}</span>
                    <Copy className="h-3 w-3 text-fg-3" />
                  </button>
                </div>
                <span className="hidden text-fg-3 md:inline">
                  {selectedApp.endpointNote}
                </span>
                {currentAppActiveLegacy && (
                  <span className="inline-flex items-center gap-1 rounded-md border border-warning/40 bg-warning-soft px-2 py-0.5 text-[11.5px] font-medium text-warning-text">
                    <AlertTriangle className="h-3 w-3 shrink-0" />
                    {currentAppLegacyEndpoint ? (
                      <>
                        当前实际生效旧域名：
                        <span className="font-mono">
                          {currentAppLegacyEndpoint}
                        </span>
                      </>
                    ) : (
                      `当前实际生效旧域名，请迁移至 ${ZHUDONG_SITE_HOST}`
                    )}
                  </span>
                )}
              </div>

              {supportsLocalProxy && isAuthenticated && (
                <label
                  title="勾选后将在点击下方「启用」或「更新」时经由本地反代路由转发请求"
                  className={cn(
                    "inline-flex items-center gap-2 rounded-control border border-border bg-surface px-2.5 py-1 text-caption",
                    anyActionPendingCurrentApp
                      ? "cursor-not-allowed opacity-60"
                      : "cursor-pointer",
                  )}
                >
                  <Switch
                    size="sm"
                    disabled={!isAuthenticated || anyActionPendingCurrentApp}
                    checked={localProxyEnabled}
                    onCheckedChange={(checked) => {
                      userTouchedProxyAppsRef.current.add(selectedConfigAppId);
                      setProxyModeByApp((prev) => ({
                        ...prev,
                        [selectedConfigAppId]: checked,
                      }));
                      if (currentAppSync?.isActive) {
                        toast.info("已切换路由选项，点击下方「更新」即可生效");
                      }
                    }}
                  />
                  <span className="font-medium text-fg-1">
                    启用时经由本地反代
                  </span>
                  <span className="hidden text-[11px] text-fg-3 sm:inline">
                    （点击启用/更新生效）
                  </span>
                </label>
              )}
            </div>

            {/* Config Backup & Restore Trust Tip */}
            <div className="mt-3 flex items-center gap-2 rounded-control border border-border bg-subtle/70 px-3 py-1.5 text-[12px] text-fg-2">
              <Shield className="h-3.5 w-3.5 shrink-0 text-success-text" />
              <span>
                自动保留原有配置：配置前自动备份您原有的第三方密钥，关闭诛冬线路时自动还原
              </span>
            </div>
          </section>

          {/* 3. Token & Group Cards Section */}
          <section className="space-y-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <h3 className="m-0 text-section text-fg-1">
                  可用分组密钥（优先展示 {selectedApp.shortName} 推荐线路）
                </h3>
                <span className="rounded-full bg-subtle px-2 py-0.5 text-[11px] font-medium text-fg-2">
                  推荐：{primaryRecommendedGroup}
                </span>
              </div>
              {isAuthenticated && (
                <Button
                  type="button"
                  variant="quiet"
                  size="compact"
                  disabled={tokensQuery.isFetching || pricingQuery.isFetching}
                  onClick={() =>
                    void Promise.allSettled([
                      tokensQuery.refetch(),
                      pricingQuery.refetch(),
                    ])
                  }
                >
                  <RefreshCw
                    className={cn(
                      "h-3.5 w-3.5",
                      (tokensQuery.isFetching || pricingQuery.isFetching) &&
                        "animate-spin",
                    )}
                  />
                  刷新密钥
                </Button>
              )}
            </div>

            {!isAuthenticated ? (
              <div className="zd-card flex flex-col items-center justify-center gap-3 rounded-panel p-8 text-center">
                <span className="flex h-12 w-12 items-center justify-center rounded-full bg-action-soft text-action-text">
                  <KeyRound className="h-5 w-5" />
                </span>
                <div className="space-y-1">
                  <h4 className="m-0 text-[15px] font-semibold text-fg-1">
                    登录诛冬账户，一键同步全部 API 密钥
                  </h4>
                  <p className="m-0 max-w-md text-caption text-fg-2">
                    支持官网安全窗口登录（完整余额/令牌管理），也支持粘贴单把{" "}
                    <span className="font-mono">sk-...</span> 密钥免登极速接入。
                  </p>
                </div>
                <div className="flex items-center gap-2 pt-1">
                  <Button
                    type="button"
                    variant="solid"
                    size="regular"
                    onClick={onOpenLogin}
                  >
                    <Zap className="h-4 w-4" />
                    立即登录 / 绑定密钥
                  </Button>
                </div>
              </div>
            ) : (
              <>
                {/* 1-Click Create & Inject Card when recommended group token is missing */}
                {isAccountLoggedIn &&
                  !tokensQuery.isLoading &&
                  !tokensQuery.isError &&
                  !hasRecommendedGroupToken &&
                  (() => {
                    const quickCreateModel =
                      getModelOptionsFor(
                        selectedApp,
                        primaryRecommendedGroup,
                      )[0] ?? "";
                    return (
                      <div className="flex flex-wrap items-center justify-between gap-4 rounded-panel border border-dashed border-[var(--zd-brand-border)] bg-primary/10 p-4">
                        <div className="space-y-1">
                          <div className="flex items-center gap-2 text-[14px] font-semibold text-fg-1">
                            <Sparkles className="h-4 w-4 text-action-text" />
                            <span>
                              尚未拥有「{primaryRecommendedGroup}
                              」分组的专用密钥
                            </span>
                          </div>
                          <p className="m-0 text-caption text-fg-2">
                            {quickCreateModel ? (
                              <>
                                点击右侧按钮将自动为您在诛冬后台创建该分组无限额密钥，并一键写入{" "}
                                {selectedApp.name}（默认模型{" "}
                                <span className="font-mono">
                                  {quickCreateModel}
                                </span>
                                ）。
                              </>
                            ) : (
                              `当前分组「${primaryRecommendedGroup}」暂无可用模型，请点击上方「新建分组密钥」选择其他可用分组。`
                            )}
                          </p>
                        </div>
                        <Button
                          type="button"
                          variant="solid"
                          size="regular"
                          disabled={
                            quickCreating ||
                            anyActionPendingCurrentApp ||
                            !quickCreateModel
                          }
                          title={
                            !quickCreateModel
                              ? `分组「${primaryRecommendedGroup}」当前暂无可用模型`
                              : undefined
                          }
                          onClick={() => void handleQuickCreateAndInject()}
                        >
                          {quickCreating ? (
                            <Loader2 className="h-4 w-4 animate-spin" />
                          ) : (
                            <Zap className="h-4 w-4" />
                          )}
                          一键为「{primaryRecommendedGroup}」创建密钥并接入
                        </Button>
                      </div>
                    );
                  })()}

                {tokensQuery.isLoading ? (
                  <div className="zd-card flex items-center justify-center gap-2 rounded-panel p-8 text-caption text-fg-2">
                    <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                    正在从诛冬控制台拉取您的 API 密钥...
                  </div>
                ) : tokensQuery.isError ? (
                  <div className="zd-card flex flex-col items-center justify-center gap-3 rounded-panel p-8 text-center">
                    <span className="flex h-11 w-11 items-center justify-center rounded-full bg-danger-soft text-danger-text">
                      <AlertTriangle className="h-5 w-5" />
                    </span>
                    <div className="space-y-1">
                      <p className="m-0 text-body font-semibold text-fg-1">
                        拉取 API 密钥列表失败
                      </p>
                      <p className="m-0 max-w-md text-caption text-danger-text">
                        {extractErrorMessage(tokensQuery.error) ||
                          "请检查网络连接或确认当前登录会话是否已过期"}
                      </p>
                    </div>
                    <div className="flex items-center gap-2 pt-1">
                      <Button
                        type="button"
                        variant="neutral"
                        size="compact"
                        disabled={tokensQuery.isFetching}
                        onClick={() => void tokensQuery.refetch()}
                      >
                        <RefreshCw
                          className={cn(
                            "h-3.5 w-3.5",
                            tokensQuery.isFetching && "animate-spin",
                          )}
                        />
                        重试
                      </Button>
                      <Button
                        type="button"
                        variant="solid"
                        size="compact"
                        onClick={onOpenLogin}
                      >
                        重新登录
                      </Button>
                    </div>
                  </div>
                ) : sortedTokens.length === 0 ? (
                  <div className="zd-card flex flex-col items-center justify-center gap-2 rounded-panel p-8 text-center">
                    <p className="m-0 text-body font-medium text-fg-1">
                      当前账户下还没有创建 API 密钥
                    </p>
                    <p className="m-0 text-caption text-fg-2">
                      点击上方按钮即可自动创建并接入推荐分组。
                    </p>
                  </div>
                ) : (
                  <div className="space-y-2.5">
                    {sortedTokens.map((token) => {
                      const recommended = isRecommendedGroup(
                        token.group,
                        effectiveRecommendedGroups,
                      );
                      const isGroupUnavailable = isTokenGroupUnavailable(token);
                      const isActive = isTokenActiveInCurrentApp(token);
                      const tokenProvider = getTokenBridgedProvider(token);
                      const isTokenLegacy = Boolean(
                        isActive && tokenProvider?.usesLegacyDomain,
                      );
                      const cardKey = `${selectedConfigAppId}:tok-${token.id}`;
                      const modelResolution = getModelResolutionFor(
                        selectedApp,
                        token.group,
                        token,
                      );
                      const modelOptions = modelResolution.options;
                      const hasModelLimitsConflict =
                        modelResolution.hasModelLimitsConflict;
                      const selectedModel = getSelectedModelForCard(
                        cardKey,
                        selectedApp,
                        token.group,
                        token,
                      );
                      const configuredModel =
                        tokenProvider?.model?.trim() || "";
                      const hasStaleWrittenModel = Boolean(
                        isActive &&
                          configuredModel &&
                          modelResolution.groupModels.length > 0 &&
                          !modelResolution.groupModels.includes(
                            configuredModel,
                          ),
                      );
                      const isDisabledStatus = token.status !== 1;
                      const isExpiredToken = isTokenExpired(token);
                      const isDepletedToken = isTokenDepleted(token);
                      const isUnavailableToken =
                        isDisabledStatus || isExpiredToken || isDepletedToken;
                      const isNoAvailableModels = modelOptions.length === 0;
                      const cannotInjectToken =
                        anyActionPendingCurrentApp ||
                        isUnavailableToken ||
                        isNoAvailableModels ||
                        isGroupUnavailable;
                      const unavailableReason = isDisabledStatus
                        ? "该密钥已禁用，无法写入配置"
                        : isExpiredToken
                          ? "该密钥已过期，无法写入配置"
                          : isDepletedToken
                            ? "该密钥额度已用尽，无法写入配置"
                            : undefined;
                      const injectDisabledTitle = unavailableReason
                        ? unavailableReason
                        : isGroupUnavailable
                          ? "该分组已在站点下架或当前账号不可用，无法写入配置"
                          : hasModelLimitsConflict
                            ? `该密钥模型限制（${(modelResolution.tokenLimits ?? []).join("、")}）与「${token.group || "default"}」分组可用模型（${modelResolution.groupModels.join("、")}）冲突，请先解除模型限制`
                            : isNoAvailableModels
                              ? "该分组当前暂无可用模型，无法写入配置"
                              : undefined;
                      const quotaLabel = token.unlimitedQuota
                        ? "无限额度"
                        : `剩余 ${formatCny(token.remainCny)}`;
                      const busyThis = injectingKeys.has(cardKey);
                      const busyDeactivate = deactivatingKeys.has(cardKey);
                      const busyClearLimits = clearingLimitTokenIds.has(
                        token.id,
                      );

                      return (
                        <div
                          key={`${token.id}-${token.maskedKey}`}
                          className={cn(
                            "zd-card flex flex-col gap-2.5 rounded-panel px-4 py-3.5 transition-all",
                            isActive &&
                              "border-[var(--zd-brand-border)] ring-1 ring-[var(--zd-brand-border)]",
                            isUnavailableToken && "opacity-65",
                          )}
                        >
                          <div className="flex flex-wrap items-center justify-between gap-4">
                            <div className="min-w-0 flex-1 space-y-1.5">
                              <div className="flex flex-wrap items-center gap-2">
                                <span className="truncate text-[14px] font-semibold text-fg-1">
                                  {token.name}
                                </span>
                                {isApiKeyMode && token.id === 0 && (
                                  <span className="rounded-full px-2 py-0.5 text-[10.5px] font-semibold zd-amber-pill">
                                    单 Key 极速模式
                                  </span>
                                )}
                                {recommended && (
                                  <span className="rounded-full px-2 py-0.5 text-[10.5px] font-semibold zd-amber-pill">
                                    推荐线路
                                  </span>
                                )}
                                {isActive &&
                                  (isTokenLegacy ? (
                                    <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-warning-text">
                                      <AlertTriangle className="h-3 w-3" />
                                      旧域名待迁移
                                    </span>
                                  ) : (
                                    <span className="inline-flex items-center gap-1 rounded-full bg-success-soft px-2 py-0.5 text-[10.5px] font-semibold text-success-text">
                                      <Check className="h-3 w-3" />
                                      使用中
                                    </span>
                                  ))}
                                {hasModelLimitsConflict && (
                                  <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-warning-text">
                                    <AlertTriangle className="h-3 w-3" />
                                    模型限制冲突
                                  </span>
                                )}
                                {!hasModelLimitsConflict &&
                                  hasStaleWrittenModel && (
                                    <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-warning-text">
                                      <AlertTriangle className="h-3 w-3" />
                                      已写入模型待更新
                                    </span>
                                  )}
                                {isDisabledStatus && (
                                  <span className="rounded-full bg-danger-soft px-2 py-0.5 text-[10.5px] font-medium text-danger-text">
                                    已禁用
                                  </span>
                                )}
                                {isExpiredToken && (
                                  <span className="rounded-full bg-danger-soft px-2 py-0.5 text-[10.5px] font-medium text-danger-text">
                                    已过期
                                  </span>
                                )}
                                {isDepletedToken && (
                                  <span className="rounded-full bg-danger-soft px-2 py-0.5 text-[10.5px] font-medium text-danger-text">
                                    额度已用尽
                                  </span>
                                )}
                              </div>

                              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] text-fg-2">
                                <span className="inline-flex items-center gap-1 rounded bg-subtle px-1.5 py-0.5 font-medium text-fg-1">
                                  {token.group ||
                                    (isApiKeyMode && token.id === 0
                                      ? "自动识别分组"
                                      : "default")}
                                  {token.group && (
                                    <span className="text-action-text">
                                      · {getLiveGroupRatioBadge(token.group)}
                                    </span>
                                  )}
                                </span>
                                {isGroupUnavailable && (
                                  <span
                                    className="rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-medium text-warning-text"
                                    title="该分组已在站点下架或当前账号不可用，建议新建可用分组密钥"
                                  >
                                    分组已下架或不可用
                                  </span>
                                )}
                                <span className="tabular-nums">
                                  {quotaLabel}
                                </span>
                                <button
                                  type="button"
                                  onClick={() => {
                                    void (async () => {
                                      let rawKey = token.key;
                                      if (
                                        (rawKey.includes("*") ||
                                          rawKey.includes("•")) &&
                                        token.id > 0
                                      ) {
                                        rawKey =
                                          await zhudongApi.revealTokenKey(
                                            token.id,
                                          );
                                      }
                                      if (
                                        !rawKey ||
                                        rawKey.includes("*") ||
                                        rawKey.includes("•")
                                      ) {
                                        throw new Error(
                                          "未能获取完整明文密钥，请刷新后重试",
                                        );
                                      }
                                      await copyText(rawKey);
                                      toast.success(
                                        `已复制密钥「${token.name}」`,
                                      );
                                    })().catch((error) =>
                                      toast.error("复制密钥失败", {
                                        description:
                                          extractErrorMessage(error) ||
                                          undefined,
                                      }),
                                    );
                                  }}
                                  className="inline-flex items-center gap-1 font-mono text-fg-3 hover:text-action-text"
                                  title="点击复制完整 sk- 密钥"
                                >
                                  {token.maskedKey}
                                  <Copy className="h-3 w-3" />
                                </button>
                              </div>
                            </div>

                            <div className="flex flex-wrap items-center gap-2">
                              <Select
                                disabled={modelOptions.length === 0}
                                value={
                                  modelOptions.length > 0 ? selectedModel : ""
                                }
                                onValueChange={(value) =>
                                  setSelectedModels((prev) => ({
                                    ...prev,
                                    [cardKey]: value,
                                  }))
                                }
                              >
                                <SelectTrigger
                                  aria-label={`为 ${token.name} 选择默认模型`}
                                  className="h-control-sm w-[195px] font-mono text-[12px]"
                                >
                                  <SelectValue
                                    placeholder={
                                      hasModelLimitsConflict
                                        ? "模型限制与分组冲突"
                                        : "该分组暂无可用模型"
                                    }
                                  />
                                </SelectTrigger>
                                <SelectContent>
                                  {modelOptions.map((m) => (
                                    <SelectItem
                                      key={m}
                                      value={m}
                                      className="font-mono text-[12px]"
                                    >
                                      {m}
                                    </SelectItem>
                                  ))}
                                </SelectContent>
                              </Select>

                              {isActive ? (
                                <>
                                  <Button
                                    type="button"
                                    variant="neutral"
                                    size="compact"
                                    disabled={cannotInjectToken}
                                    title={
                                      injectDisabledTitle ??
                                      "按当前所选模型重新写入配置"
                                    }
                                    onClick={() =>
                                      void handleInjectToken(
                                        token,
                                        selectedModel,
                                      )
                                    }
                                  >
                                    {busyThis ? (
                                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                    ) : (
                                      <RefreshCw className="h-3.5 w-3.5" />
                                    )}
                                    更新
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="neutral"
                                    size="compact"
                                    disabled={anyActionPendingCurrentApp}
                                    title={
                                      selectedApp.supportsOfficialSwitch
                                        ? `关闭该密钥并自动还原 ${selectedApp.name} 原有配置（若无则还原官方）`
                                        : `从 ${selectedApp.name} 当前配置中移除（保留站内密钥）`
                                    }
                                    onClick={() =>
                                      void handleDeactivateToken(token)
                                    }
                                    className="text-danger-text hover:bg-danger-soft"
                                  >
                                    {busyDeactivate ? (
                                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                    ) : (
                                      <PowerOff className="h-3.5 w-3.5" />
                                    )}
                                    关闭
                                  </Button>
                                </>
                              ) : (
                                <Button
                                  type="button"
                                  variant="solid"
                                  size="compact"
                                  disabled={cannotInjectToken}
                                  title={injectDisabledTitle}
                                  onClick={() =>
                                    void handleInjectToken(token, selectedModel)
                                  }
                                  className="min-w-[92px]"
                                >
                                  {busyThis ? (
                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                  ) : (
                                    <>
                                      启用
                                      <ArrowRight className="h-3.5 w-3.5" />
                                    </>
                                  )}
                                </Button>
                              )}

                              {isAccountLoggedIn && token.id > 0 && (
                                <Button
                                  type="button"
                                  variant="quiet"
                                  size="icon-compact"
                                  aria-label={`删除密钥 ${token.name}`}
                                  onClick={() => setDeleteTarget(token)}
                                  className="text-fg-3 hover:text-danger-text"
                                >
                                  <Trash2 className="h-3.5 w-3.5" />
                                </Button>
                              )}
                            </div>
                          </div>

                          {hasModelLimitsConflict && (
                            <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-control border border-warning/40 bg-warning-soft/80 px-3 py-2 text-[12px] text-warning-text">
                              <span className="min-w-0 flex-1 leading-relaxed">
                                该密钥在后台设置了模型白名单（
                                <span className="font-mono">
                                  {(modelResolution.tokenLimits ?? []).join(
                                    "、",
                                  )}
                                </span>
                                ），但「{token.group || "default"}
                                」分组仅支持{" "}
                                <span className="font-mono font-semibold">
                                  {modelResolution.groupModels.join("、")}
                                </span>
                                ，已拦截错误写入。
                              </span>
                              {isAccountLoggedIn && token.id > 0 && (
                                <Button
                                  type="button"
                                  variant="solid"
                                  size="compact"
                                  disabled={busyClearLimits}
                                  onClick={() =>
                                    void handleClearTokenModelLimits(
                                      token,
                                      modelResolution.groupModels,
                                    )
                                  }
                                  className="shrink-0"
                                >
                                  {busyClearLimits ? (
                                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                  ) : (
                                    <RefreshCw className="h-3.5 w-3.5" />
                                  )}
                                  一键解除限制
                                </Button>
                              )}
                            </div>
                          )}

                          {!hasModelLimitsConflict && hasStaleWrittenModel && (
                            <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-warning/40 bg-warning-soft/70 px-3 py-2 text-[12px] text-warning-text">
                              <span className="min-w-0 flex-1 leading-relaxed">
                                当前客户端已写入模型{" "}
                                <span className="font-mono font-semibold">
                                  {configuredModel}
                                </span>{" "}
                                不属于「{token.group || "default"}」分组（可用：
                                <span className="font-mono font-semibold">
                                  {modelResolution.groupModels.join("、")}
                                </span>
                                ），请点击上方「更新」重写为正确模型。
                              </span>
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </>
            )}
          </section>

          {/* 4. Pinned Bottom Official Account Restore Row */}
          {selectedApp.supportsOfficialSwitch && (
            <section className="rounded-panel border border-border bg-muted/60 px-4 py-3.5">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex items-center gap-3">
                  <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-border bg-surface text-fg-2">
                    <RotateCcw className="h-4 w-4" />
                  </span>
                  <div>
                    <div className="flex items-center gap-2 text-[13.5px] font-semibold text-fg-1">
                      <span>官方账号（原版配置）</span>
                      {currentAppSync?.isOfficialActive && (
                        <span className="rounded-full bg-success-soft px-2 py-0.5 text-[10.5px] font-semibold text-success-text">
                          当前生效
                        </span>
                      )}
                    </div>
                    <p className="m-0 text-caption text-fg-2">
                      需要临时使用官方订阅或 OAuth 登录时，可随时一键将{" "}
                      {selectedApp.name} 切回原版官方配置，不丢失诛冬配置。
                    </p>
                  </div>
                </div>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  disabled={
                    anyActionPendingCurrentApp ||
                    Boolean(currentAppSync?.isOfficialActive)
                  }
                  onClick={() => void handleSwitchOfficial()}
                >
                  {switchOfficialMutation.isPending ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <RotateCcw className="h-3.5 w-3.5" />
                  )}
                  {currentAppSync?.isOfficialActive
                    ? "✓ 官方使用中"
                    : "切回官方 →"}
                </Button>
              </div>
            </section>
          )}
        </div>
      </div>

      {/* Create New Group Token Modal */}
      <Dialog
        open={createOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && createTokenMutation.isPending) return;
          setCreateOpen(nextOpen);
        }}
      >
        <DialogContent
          className="max-w-md"
          onInteractOutside={(e) => {
            if (createTokenMutation.isPending) e.preventDefault();
          }}
          onEscapeKeyDown={(e) => {
            if (createTokenMutation.isPending) e.preventDefault();
          }}
        >
          <DialogHeader>
            <DialogTitle>新建诛冬分组密钥</DialogTitle>
            <DialogDescription>
              为 {selectedApp.name} 创建一把专用分组 API
              密钥，便于精细隔离费用与线路。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => void handleCreateTokenSubmit(e)}
            className="space-y-4 px-6 pb-2"
          >
            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                密钥名称
              </span>
              <Input
                value={newTokenName}
                onChange={(e) => setNewTokenName(e.target.value)}
                placeholder="例如：Claude Code 专属"
              />
            </label>

            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                绑定线路分组
              </span>
              <Select value={newTokenGroup} onValueChange={setNewTokenGroup}>
                <SelectTrigger>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {availableGroups.map((g) => (
                    <SelectItem key={g.name} value={g.name}>
                      {g.name} ({g.ratioText})
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </label>

            <div className="flex items-center justify-between rounded-control border border-border bg-muted/50 px-3 py-2.5">
              <div>
                <div className="text-body font-medium text-fg-1">不限额度</div>
                <div className="text-caption text-fg-3">
                  直接共享账户总余额（推荐）
                </div>
              </div>
              <Switch
                checked={newTokenUnlimited}
                onCheckedChange={setNewTokenUnlimited}
              />
            </div>

            {!newTokenUnlimited && (
              <label className="block space-y-1.5">
                <span className="text-caption font-medium text-fg-1">
                  密钥额度上限（元 ¥）
                </span>
                <Input
                  type="number"
                  min="0.01"
                  step="any"
                  value={newTokenBudgetCny}
                  onChange={(e) => setNewTokenBudgetCny(e.target.value)}
                />
              </label>
            )}

            <label className="flex cursor-pointer items-center justify-between rounded-control border border-border px-3 py-2.5">
              <span className="text-body text-fg-1">
                创建成功后立即注入并启用到 {selectedApp.name}
              </span>
              <Switch
                checked={injectAfterCreate}
                onCheckedChange={setInjectAfterCreate}
              />
            </label>

            <DialogFooter className="px-0">
              <Button
                type="button"
                variant="neutral"
                disabled={createTokenMutation.isPending}
                onClick={() => setCreateOpen(false)}
              >
                取消
              </Button>
              <Button
                type="submit"
                variant="solid"
                disabled={createTokenMutation.isPending}
              >
                {createTokenMutation.isPending && (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                )}
                确认创建
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* One-Click Batch Inject Modal */}
      <Dialog
        open={batchOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && batchInjectMutation.isPending) return;
          setBatchOpen(nextOpen);
        }}
      >
        <DialogContent
          className="max-w-xl"
          onInteractOutside={(e) => {
            if (batchInjectMutation.isPending) e.preventDefault();
          }}
          onEscapeKeyDown={(e) => {
            if (batchInjectMutation.isPending) e.preventDefault();
          }}
        >
          <DialogHeader>
            <DialogTitle>一键全家桶配置</DialogTitle>
            <DialogDescription>
              勾选需要接入诛冬API 的 AI
              应用，一次性写入配置文件并同步到系统托盘。
            </DialogDescription>
          </DialogHeader>
          <div className="max-h-[55vh] space-y-2 overflow-y-auto px-6 py-1">
            <div className="flex items-center gap-2 rounded-control border border-border bg-subtle/70 px-3 py-2 text-[12px] text-fg-2">
              <Shield className="h-3.5 w-3.5 shrink-0 text-success-text" />
              <span>
                自动保留原有配置：配置前自动备份您原有的第三方密钥，关闭诛冬线路时自动还原
              </span>
            </div>
            {!tokensQuery.isLoading && enabledTokens.length === 0 && (
              <div className="mb-2 flex flex-wrap items-center justify-between gap-3 rounded-panel border border-dashed border-[var(--zd-brand-border)] bg-primary/10 px-3.5 py-2.5 text-caption">
                <div className="space-y-0.5">
                  <div className="font-semibold text-fg-1">
                    当前暂无可用的已启用 API 密钥
                  </div>
                  <div className="text-fg-2">
                    请先创建一把分组密钥，或检查账户密钥是否已启用。
                  </div>
                </div>
                {isAccountLoggedIn && (
                  <Button
                    type="button"
                    variant="solid"
                    size="compact"
                    disabled={batchInjectMutation.isPending}
                    onClick={() => {
                      setBatchOpen(false);
                      handleOpenCreateModal();
                    }}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    立即新建密钥
                  </Button>
                )}
              </div>
            )}
            {ZHUDONG_APPS.map((app) => {
              const checked = batchSelectedApps.includes(app.id);
              const batchToken = getBatchTokenForApp(app.id);
              const batchResolution = batchToken
                ? getModelResolutionFor(app, batchToken.group, batchToken)
                : null;
              const batchModel = batchResolution?.options[0] ?? "";
              const batchLimitsConflict = Boolean(
                batchResolution?.hasModelLimitsConflict,
              );
              const batchGroupUnavailable = Boolean(
                batchToken && isTokenGroupUnavailable(batchToken),
              );
              const isBatchRowIncompatible = Boolean(
                batchToken && (!batchModel || batchGroupUnavailable),
              );
              return (
                <div
                  key={app.id}
                  className={cn(
                    "flex flex-wrap items-center justify-between gap-3 rounded-panel border px-3.5 py-2.5 transition-colors",
                    checked
                      ? isBatchRowIncompatible
                        ? "border-warning/50 bg-warning-soft/40"
                        : "border-[var(--zd-brand-border)] bg-primary/10"
                      : "border-border bg-surface",
                  )}
                >
                  <label className="flex cursor-pointer items-center gap-2.5">
                    <input
                      type="checkbox"
                      className="ui-checkbox"
                      checked={checked}
                      onChange={(e) => {
                        setBatchSelectedApps((prev) =>
                          e.target.checked
                            ? [...prev, app.id]
                            : prev.filter((id) => id !== app.id),
                        );
                      }}
                    />
                    <AppGlyph
                      app={getZhudongConfigAppId(app)}
                      badge={app.glyphBadge}
                      size={18}
                      badgeClassName="bg-surface"
                    />
                    <div>
                      <div className="flex flex-wrap items-center gap-1.5 text-body font-semibold text-fg-1">
                        <span>{app.name}</span>
                        {bothDshBatchSelected &&
                          (app.id === "dsh" || app.id === "dsh-desktop") && (
                            <span className="rounded-full bg-subtle px-2 py-0.5 text-[10.5px] font-medium text-fg-2">
                              与 DSH Desktop / DeepSeek 共用 ~/.dsh 配置
                            </span>
                          )}
                        {isBatchRowIncompatible && (
                          <span className="rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-medium text-warning-text">
                            {batchGroupUnavailable
                              ? "分组不可用 · 将跳过"
                              : batchLimitsConflict
                                ? "模型限制冲突 · 将跳过"
                                : "无可用模型 · 将跳过"}
                          </span>
                        )}
                      </div>
                      <div
                        className={cn(
                          "font-mono text-[11px]",
                          isBatchRowIncompatible
                            ? "text-warning-text"
                            : "text-fg-3",
                        )}
                      >
                        {!batchToken ? (
                          "暂无已启用密钥"
                        ) : isBatchRowIncompatible ? (
                          batchLimitsConflict ? (
                            "当前密钥模型限制与所属分组不匹配，请先解除限制或切换右侧密钥（否则批量写入时将跳过）"
                          ) : (
                            "当前密钥分组无可用模型，请切换右侧密钥（否则批量写入时将跳过）"
                          )
                        ) : (
                          <>
                            默认模型：{batchModel}
                            {!bothDshBatchSelected && app.id === "dsh-desktop"
                              ? "（与 DeepSeek 桌面端共享配置）"
                              : ""}
                          </>
                        )}
                      </div>
                    </div>
                  </label>

                  {enabledTokens.length > 0 && (
                    <Select
                      value={String(
                        batchTokenByApp[app.id] ?? enabledTokens[0]?.id ?? "",
                      )}
                      onValueChange={(value) => {
                        const nextTokenId = Number(value);
                        setBatchTokenByApp((prev) => {
                          const next = { ...prev, [app.id]: nextTokenId };
                          for (const linkedId of getLinkedBatchApps(app.id)) {
                            next[linkedId] = nextTokenId;
                          }
                          return next;
                        });
                      }}
                    >
                      <SelectTrigger className="h-control-sm w-[200px] text-[12px]">
                        <SelectValue placeholder="选择密钥" />
                      </SelectTrigger>
                      <SelectContent>
                        {enabledTokens.map((tok) => (
                          <SelectItem key={tok.id} value={String(tok.id)}>
                            {tok.name} ({tok.group || "default"})
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  )}
                </div>
              );
            })}
          </div>
          <DialogFooter>
            <span className="me-auto text-caption text-fg-3">
              {batchCompatibilitySummary.skippedCount > 0
                ? `已选择 ${batchSelectedApps.length} 款应用（将写入 ${batchCompatibilitySummary.validCount} 份，跳过 ${batchCompatibilitySummary.skippedCount} 份不兼容）`
                : batchUniqueConfigCount < batchSelectedApps.length
                  ? `已选择 ${batchSelectedApps.length} 款应用（将写入 ${batchUniqueConfigCount} 份配置）`
                  : `已选择 ${batchSelectedApps.length} 款应用`}
            </span>
            <Button
              type="button"
              variant="neutral"
              disabled={batchInjectMutation.isPending}
              onClick={() => setBatchOpen(false)}
            >
              取消
            </Button>
            <Button
              type="button"
              variant="solid"
              disabled={
                batchInjectMutation.isPending ||
                enabledTokens.length === 0 ||
                tokensQuery.isLoading ||
                (batchSelectedApps.length > 0 &&
                  batchCompatibilitySummary.validCount === 0)
              }
              title={
                batchSelectedApps.length > 0 &&
                batchCompatibilitySummary.validCount === 0
                  ? "所选应用的密钥分组暂无可用模型，请切换其他密钥"
                  : undefined
              }
              onClick={() => void handleConfirmBatchInject()}
            >
              {batchInjectMutation.isPending && (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              )}
              立即批量写入配置
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Delete Token Confirmation */}
      <ConfirmDialog
        isOpen={Boolean(deleteTarget)}
        title="确认删除此 API 密钥？"
        message={
          deleteTarget
            ? `删除密钥「${deleteTarget.name}」后，正在使用该密钥的客户端将无法继续调用诛冬API，此操作不可撤销。`
            : ""
        }
        variant="destructive"
        confirmText="确认删除"
        pending={deleteTokenMutation.isPending}
        onConfirm={() => void handleDeleteToken()}
        onCancel={() => {
          if (!deleteTokenMutation.isPending) {
            setDeleteTarget(null);
          }
        }}
      />

      {/* CLI Upgrade Confirmation if triggered from MyAiAppsView */}
      <ToolUpgradeConfirmDialog
        isOpen={Boolean(pendingUpgrade)}
        plans={pendingUpgrade?.plans ?? []}
        displayName={toolDisplayName}
        onConfirm={handleConfirmUpgrade}
        onCancel={handleCancelUpgrade}
      />
    </div>
  );
}
