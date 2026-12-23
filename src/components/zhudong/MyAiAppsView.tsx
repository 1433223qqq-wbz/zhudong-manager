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
  Edit3,
  ExternalLink,
  Globe,
  KeyRound,
  Layers,
  Loader2,
  Lock,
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
  canWriteKeysWithSession,
  formatCny,
  getAuthModeLabel,
  isAccountAuthMode,
  isJwtAuthMode,
  isServerPricingSource,
  isSubscriptionGroup,
  parseZhudongError,
  zhudongApi,
  type Sub2KeyVerificationInput,
  type ZhudongAppSyncStatus,
  type ZhudongBridgedProvider,
  type ZhudongDesktopInstallerAppId,
  type ZhudongInjectRequest,
  type ZhudongToken,
} from "@/lib/api/zhudong";
import {
  buildZhudongSiteUrl,
  deriveCodexCatalogExtraModels,
  formatGroupRatioText,
  getGroupRatioBadge,
  getZhudongConfigAppId,
  inspectGroupModelOptions,
  isChatCapableModel,
  resolveAppRecommendedGroups,
  resolveZhudongExternalUrl,
  ZHUDONG_APPS,
  ZHUDONG_DOCS_URL,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_QQ_GROUP,
  ZHUDONG_SITE_HOST,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_SITE_PATHS,
  type LiveGroupRecommendationCandidate,
  type ZhudongAppSpec,
  type ZhudongManagedAppId,
} from "@/config/zhudongCatalog";
import {
  useZhudongAppsSyncStatus,
  useZhudongAvailableGroups,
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
  useZhudongQuickKeyBilling,
  useZhudongRestartAndOpenApp,
  useZhudongSaveLocalTokenSecret,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongSwitchOfficial,
  useZhudongTokens,
  useZhudongUpdateToken,
  useZhudongUpdateTokenModelLimits,
  useZhudongVerificationFactors,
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
import { copySecretText, copyText } from "@/lib/clipboard";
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
  if (token.expiresAt) {
    const expMs = Date.parse(token.expiresAt);
    if (Number.isFinite(expMs) && expMs <= nowMs) return true;
  }
  return token.expiredTime > 0 && token.expiredTime * 1000 <= nowMs;
}

function isTokenDepleted(token: ZhudongToken): boolean {
  return token.id > 0 && !token.unlimitedQuota && token.remainCny <= 0;
}

function isTokenActiveStatus(token: ZhudongToken): boolean {
  return token.status === 1 || token.statusText?.toLowerCase() === "active";
}

function isTokenUsable(token: ZhudongToken, nowMs = Date.now()): boolean {
  return (
    isTokenActiveStatus(token) &&
    !isTokenExpired(token, nowMs) &&
    !isTokenDepleted(token)
  );
}

function isTokenPlaintextAvailable(token: ZhudongToken): boolean {
  if (token.id <= 0) {
    return true;
  }
  if (token.hasPlaintext) {
    return true;
  }
  const raw = token.key?.trim() ?? "";
  return (
    raw.length >= 16 &&
    !raw.includes("*") &&
    !raw.includes("•") &&
    !raw.includes("...")
  );
}

function formatExpiryShort(iso: string | null | undefined): string {
  if (!iso) return "永不过期";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return iso;
  return new Date(ms).toLocaleDateString("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  });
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
    isAuthenticated && isAccountAuthMode(session?.authMode);
  const isJwt = isAuthenticated && isJwtAuthMode(session?.authMode);
  const isPersonalApiKeyMode =
    isAuthenticated && session?.authMode === "personal_api_key";
  const isPersonalApiKeyReadOnly =
    isPersonalApiKeyMode && !session?.allowApiKeyWrite;
  const canWriteKeys = canWriteKeysWithSession(session);
  const isApiKeyMode = isAuthenticated && session?.authMode === "api_key";

  // Standardized 1-based pagination matching Rust zhudong_list_tokens
  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: isAuthenticated,
  });
  const availableGroupsQuery = useZhudongAvailableGroups(isAccountLoggedIn);
  const verificationFactorsQuery = useZhudongVerificationFactors(isJwt);
  const quickKeyBillingQuery = useZhudongQuickKeyBilling(isApiKeyMode);
  const syncStatusQuery = useZhudongAppsSyncStatus(FLAGSHIP_CONFIG_APP_IDS);
  const pricingQuery = useZhudongPricing(true);
  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const profileUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.profile,
  );
  const purchaseUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.purchase,
  );
  const keyUsageUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.keyUsage,
  );
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const docsUrl = resolveZhudongExternalUrl(
    siteStatusQuery.data?.status?.publicSettings?.docUrl ||
      siteStatusQuery.data?.status?.docsLink,
    activeBaseUrl,
    ZHUDONG_DOCS_URL,
  );
  const qqGroup =
    siteStatusQuery.data?.status?.qqGroup?.trim() || ZHUDONG_QQ_GROUP;

  const createTokenMutation = useZhudongCreateToken();
  const updateTokenMutation = useZhudongUpdateToken();
  const deleteTokenMutation = useZhudongDeleteToken();
  const saveLocalSecretMutation = useZhudongSaveLocalTokenSecret();
  const updateModelLimitsMutation = useZhudongUpdateTokenModelLimits();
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
  const [newTokenExtraGroupIds, setNewTokenExtraGroupIds] = useState<number[]>(
    [],
  );
  const [newTokenUnlimited, setNewTokenUnlimited] = useState(true);
  const [newTokenBudgetCny, setNewTokenBudgetCny] = useState("20");
  const [newTokenExpiresDays, setNewTokenExpiresDays] = useState("0");
  const [injectAfterCreate, setInjectAfterCreate] = useState(true);
  const [createVerifyMethod, setCreateVerifyMethod] = useState<
    "password" | "totp"
  >("password");
  const [createVerifySecret, setCreateVerifySecret] = useState("");

  // Save local plaintext modal state (Action ① for remote hashed keys)
  const [saveSecretTarget, setSaveSecretTarget] = useState<ZhudongToken | null>(
    null,
  );
  const [saveSecretInput, setSaveSecretInput] = useState("");

  // Rotate key modal state (Action ② for remote hashed keys & key rotation)
  const [rotateTarget, setRotateTarget] = useState<ZhudongToken | null>(null);
  const [rotateVerifyMethod, setRotateVerifyMethod] = useState<
    "password" | "totp"
  >("password");
  const [rotateVerifySecret, setRotateVerifySecret] = useState("");

  // Edit key & model limits modal state
  const [editTarget, setEditTarget] = useState<ZhudongToken | null>(null);
  const [editName, setEditName] = useState("");
  const [editGroup, setEditGroup] = useState("");
  const [editActive, setEditActive] = useState(true);
  const [editUnlimited, setEditUnlimited] = useState(true);
  const [editBudgetCny, setEditBudgetCny] = useState("20");
  const [editExpiresDays, setEditExpiresDays] = useState("");
  const [editModelLimitsEnabled, setEditModelLimitsEnabled] = useState(false);
  const [editModelLimitsText, setEditModelLimitsText] = useState("");

  // Inline 403 write-permission hint for uak_ users
  const [writeForbiddenNotice, setWriteForbiddenNotice] = useState<
    string | null
  >(null);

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

  const mountedRef = useRef(true);
  const accountRunIdRef = useRef(0);
  const userTouchedProxyAppsRef = useRef<Set<AppId>>(new Set());
  const deletingRef = useRef(false);
  const createSubmittingRef = useRef(false);
  const editSubmittingRef = useRef(false);
  const rotateSubmittingRef = useRef(false);
  const saveSecretSubmittingRef = useRef(false);
  const quickCreatingRef = useRef(false);
  const batchSubmittingRef = useRef(false);
  const injectingKeysRef = useRef<Set<string>>(new Set());
  const deactivatingKeysRef = useRef<Set<string>>(new Set());
  const clearingLimitTokenIdsRef = useRef<Set<number>>(new Set());
  const probingGatewayAppsRef = useRef<Set<AppId>>(new Set());

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Clear per-account ephemeral selections and targets whenever user / auth state changes
  useEffect(() => {
    accountRunIdRef.current += 1;
    setSelectedModels({});
    setDeleteTarget(null);
    setSaveSecretTarget(null);
    setSaveSecretInput("");
    setRotateTarget(null);
    setRotateVerifySecret("");
    setEditTarget(null);
    setCreateOpen(false);
    setCreateVerifySecret("");
    setWriteForbiddenNotice(null);
    setBatchOpen(false);
    setBatchTokenByApp({});
    userTouchedProxyAppsRef.current.clear();
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);

  // Clear stale 403 write-permission notice as soon as write access is enabled
  useEffect(() => {
    if (canWriteKeys) {
      setWriteForbiddenNotice(null);
    }
  }, [canWriteKeys]);

  const verificationFactors = verificationFactorsQuery.data;
  const requiresKeyVerification = Boolean(
    isJwt &&
      !verificationFactors?.bypassedByApiKey &&
      (verificationFactors?.required ??
        siteStatusQuery.data?.status?.publicSettings
          ?.apiKeyCreateVerificationEnabled ??
        false),
  );
  const verifySupportsPassword = verificationFactors?.passwordEnabled !== false;
  const verifySupportsTotp = Boolean(verificationFactors?.totpEnabled);

  useEffect(() => {
    if (!verifySupportsPassword && verifySupportsTotp) {
      setCreateVerifyMethod("totp");
      setRotateVerifyMethod("totp");
    } else if (!verifySupportsTotp) {
      setCreateVerifyMethod("password");
      setRotateVerifyMethod("password");
    }
  }, [verifySupportsPassword, verifySupportsTotp]);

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

  const hasLivePricing = isServerPricingSource(pricingQuery.data?.source);
  const hasAvailableGroupsResponse =
    isAccountLoggedIn &&
    availableGroupsQuery.isSuccess &&
    Array.isArray(availableGroupsQuery.data);
  const hasLiveGroupFilter =
    hasLivePricing ||
    hasAvailableGroupsResponse ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  const pricingGroupLookup = useMemo(() => {
    const byId = new Map<
      number,
      NonNullable<typeof pricingQuery.data>["groups"][number]
    >();
    const byName = new Map<
      string,
      NonNullable<typeof pricingQuery.data>["groups"][number]
    >();
    for (const g of pricingQuery.data?.groups ?? []) {
      if (typeof g.id === "number" && g.id > 0) {
        byId.set(g.id, g);
      }
      if (g.name?.trim()) {
        byName.set(g.name.trim(), g);
      }
    }
    return { byId, byName };
  }, [pricingQuery.data?.groups]);

  const groupIdByName = useMemo(() => {
    const map = new Map<string, number>();
    for (const g of availableGroupsQuery.data ?? []) {
      if (g.name && typeof g.id === "number" && g.id > 0) {
        map.set(g.name, g.id);
      }
    }
    for (const g of pricingQuery.data?.groups ?? []) {
      if (g.name && typeof g.id === "number" && g.id > 0 && !map.has(g.name)) {
        map.set(g.name, g.id);
      }
    }
    return map;
  }, [availableGroupsQuery.data, pricingQuery.data?.groups]);

  const availableGroups = useMemo(() => {
    if (hasAvailableGroupsResponse && availableGroupsQuery.data) {
      const seen = new Set<string>();
      const list: {
        id: number | null;
        name: string;
        ratioText: string;
        platform: string;
        billingType: string;
        subscriptionType: string;
        isSubscription: boolean;
      }[] = [];
      for (const g of availableGroupsQuery.data) {
        const name = g.name?.trim();
        if (!name || seen.has(name)) continue;
        if (g.status && g.status.toLowerCase() === "disabled") continue;
        seen.add(name);
        const liveMeta =
          (g.id > 0 ? pricingGroupLookup.byId.get(g.id) : undefined) ??
          pricingGroupLookup.byName.get(name);
        const isSub = isSubscriptionGroup(g) || isSubscriptionGroup(liveMeta);
        const ratioText = formatGroupRatioText({
          ratio: liveMeta?.ratio ?? g.rateMultiplier,
          rateMultiplier: g.rateMultiplier,
          userRateMultiplier:
            g.userRateMultiplier ?? liveMeta?.userRateMultiplier,
          effectiveMultiplier: liveMeta?.effectiveMultiplier,
          ratioLabel: liveMeta?.ratioLabel,
          billingLabel: liveMeta?.billingLabel,
          billingType: liveMeta?.billingType,
          subscriptionType: g.subscriptionType || liveMeta?.subscriptionType,
          isSubscription: isSub,
        });
        list.push({
          id: g.id > 0 ? g.id : null,
          name,
          ratioText,
          platform: g.platform || liveMeta?.platform || "",
          billingType: liveMeta?.billingType || "",
          subscriptionType:
            g.subscriptionType || liveMeta?.subscriptionType || "",
          isSubscription: isSub,
        });
      }
      return list;
    }

    if (hasLiveGroupFilter && pricingQuery.data) {
      const names = new Set<string>();
      const list: {
        id: number | null;
        name: string;
        ratioText: string;
        platform: string;
        billingType: string;
        subscriptionType: string;
        isSubscription: boolean;
      }[] = [];
      for (const g of pricingQuery.data.groups) {
        const name = g.name?.trim();
        if (!name || g.usable === false || names.has(name)) continue;
        names.add(name);
        list.push({
          id: typeof g.id === "number" && g.id > 0 ? g.id : null,
          name,
          ratioText: formatGroupRatioText(g),
          platform: g.platform || "",
          billingType: g.billingType || "",
          subscriptionType: g.subscriptionType || "",
          isSubscription: isSubscriptionGroup(g),
        });
      }
      return list;
    }

    const map = new Map<
      string,
      {
        id: number | null;
        name: string;
        ratioText: string;
        platform: string;
        billingType: string;
        subscriptionType: string;
        isSubscription: boolean;
      }
    >();
    for (const g of ZHUDONG_FALLBACK_GROUPS) {
      map.set(g.name, {
        id: g.groupId ?? null,
        name: g.name,
        ratioText: g.ratioText,
        platform: "",
        billingType: g.ratioText.includes("按次")
          ? "per_call"
          : g.numericRatio === 0
            ? "subscription"
            : "token",
        subscriptionType: g.numericRatio === 0 ? "subscription" : "standard",
        isSubscription: g.numericRatio === 0,
      });
    }
    for (const g of pricingQuery.data?.groups ?? []) {
      const name = g.name?.trim();
      if (!name) continue;
      const existing = map.get(name);
      const liveRatio = formatGroupRatioText(g);
      map.set(name, {
        id:
          typeof g.id === "number" && g.id > 0 ? g.id : (existing?.id ?? null),
        name,
        ratioText: liveRatio || existing?.ratioText || "标准倍率",
        platform: g.platform || existing?.platform || "",
        billingType: g.billingType || existing?.billingType || "",
        subscriptionType:
          g.subscriptionType || existing?.subscriptionType || "",
        isSubscription:
          isSubscriptionGroup(g) || Boolean(existing?.isSubscription),
      });
    }
    return Array.from(map.values());
  }, [
    availableGroupsQuery.data,
    hasAvailableGroupsResponse,
    hasLiveGroupFilter,
    pricingGroupLookup,
    pricingQuery.data,
  ]);

  const usableGroupNameSet = useMemo(
    () => new Set(availableGroups.map((g) => g.name)),
    [availableGroups],
  );

  const liveModelsByGroup = useMemo(() => {
    const map = new Map<
      string,
      NonNullable<typeof pricingQuery.data>["models"]
    >();
    for (const m of pricingQuery.data?.models ?? []) {
      for (const rawGroup of m.groups) {
        const g = rawGroup.trim();
        if (!g) continue;
        const bucket = map.get(g);
        if (bucket) {
          bucket.push(m);
        } else {
          map.set(g, [m]);
        }
      }
    }
    return map;
  }, [pricingQuery.data?.models]);

  const liveGroupRecommendations = useMemo<LiveGroupRecommendationCandidate[]>(
    () =>
      availableGroups.map((g) => ({
        name: g.name,
        platform: g.platform,
        billingType: g.billingType,
        subscriptionType: g.subscriptionType,
        isSubscription: g.isSubscription,
        usable: true,
        models: liveModelsByGroup.get(g.name) ?? [],
      })),
    [availableGroups, liveModelsByGroup],
  );

  const liveGroupRatioByName = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of pricingQuery.data?.groups ?? []) {
      const name = g.name?.trim();
      if (!name) continue;
      map.set(name, formatGroupRatioText(g));
    }
    for (const g of availableGroups) {
      if (g.name && g.ratioText) {
        map.set(g.name, g.ratioText);
      }
    }
    return map;
  }, [availableGroups, pricingQuery.data?.groups]);

  const getLiveGroupRatioBadge = (
    groupName: string | null | undefined,
  ): string => {
    const trimmed = groupName?.trim();
    if (!trimmed) return getGroupRatioBadge(groupName);
    const live = liveGroupRatioByName.get(trimmed);
    if (live) return live;
    if (hasLiveGroupFilter) return "标准倍率";
    return getGroupRatioBadge(trimmed);
  };

  const getRecommendedGroupsForApp = (app: ZhudongAppSpec): string[] =>
    resolveAppRecommendedGroups({
      app,
      liveGroups: liveGroupRecommendations,
      hasLiveGroups: hasLiveGroupFilter && liveGroupRecommendations.length > 0,
    });

  const effectiveRecommendedGroups = useMemo(
    () =>
      resolveAppRecommendedGroups({
        app: selectedApp,
        liveGroups: liveGroupRecommendations,
        hasLiveGroups:
          hasLiveGroupFilter && liveGroupRecommendations.length > 0,
      }),
    [hasLiveGroupFilter, liveGroupRecommendations, selectedApp],
  );

  const firstChatAvailableGroup = useMemo(() => {
    const found = liveGroupRecommendations.find((g) => {
      const models = g.models ?? [];
      if (models.length === 0) return true;
      return models.some((m) => isChatCapableModel(m.id, m));
    });
    return found?.name ?? availableGroups[0]?.name;
  }, [availableGroups, liveGroupRecommendations]);

  const primaryRecommendedGroup =
    hasLiveGroupFilter && availableGroups.length > 0
      ? (effectiveRecommendedGroups[0] ??
        firstChatAvailableGroup ??
        availableGroups[0].name)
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
      const aPlain = isTokenPlaintextAvailable(a) ? 1 : 0;
      const bPlain = isTokenPlaintextAvailable(b) ? 1 : 0;
      if (aPlain !== bPlain) return bPlain - aPlain;
      return b.id - a.id;
    });
  }, [tokensQuery.data?.items, effectiveRecommendedGroups]);

  const enabledTokens = useMemo(() => {
    const nowMs = Date.now();
    return sortedTokens.filter(
      (tok) => isTokenUsable(tok, nowMs) && isTokenPlaintextAvailable(tok),
    );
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

  const handleKeyWriteError = (actionTitle: string, error: unknown) => {
    const parsed = parseZhudongError(error);
    if (parsed.code === "PERSONAL_API_KEY_FORBIDDEN") {
      const msg =
        "当前个人接口密钥（uak_）未开启密钥写权限，请前往官网 /profile 开启「允许 API Key 写操作 (allow_api_key_write)」或切换为账密登录（JWT）。";
      setWriteForbiddenNotice(msg);
      toast.warning(`${actionTitle}被拦截（仅只读权限）`, {
        description: msg,
      });
      return;
    }
    if (parsed.code === "RATE_LIMITED") {
      const waitHint =
        parsed.retryAfterSeconds != null
          ? `请在 ${parsed.retryAfterSeconds} 秒后再试。`
          : "建/轮换密钥接口每分钟限 10 次，请稍后再试。";
      toast.warning(`${actionTitle}触发限流`, {
        description: waitHint,
      });
      return;
    }
    toast.error(actionTitle, {
      description: parsed.message || extractErrorMessage(error) || undefined,
    });
  };

  const buildVerificationPayload = (
    method: "password" | "totp",
    secret: string,
  ): Sub2KeyVerificationInput | undefined => {
    if (!requiresKeyVerification) return undefined;
    const trimmed = secret.trim();
    if (!trimmed) return undefined;
    if (method === "totp") {
      return { method: "totp", totpCode: trimmed };
    }
    return { method: "password", password: trimmed };
  };

  const handleOpenCreateModal = (presetGroup?: string, presetName?: string) => {
    if (!isAccountLoggedIn) {
      toast.info("新建站内分组密钥需要先登录诛冬账号");
      onOpenLogin();
      return;
    }
    if (isPersonalApiKeyReadOnly) {
      const msg =
        "当前个人接口密钥（uak_）处于只读模式，新建密钥前请先在官网 /profile 开启写权限（allow_api_key_write），或切换为账密登录（JWT）。";
      setWriteForbiddenNotice(msg);
      toast.warning("个人接口密钥当前仅只读", { description: msg });
      return;
    }
    setNewTokenName(presetName || `${selectedApp.shortName}-诛冬专属`);
    const desiredGroup = presetGroup?.trim() || primaryRecommendedGroup;
    const initialGroup =
      availableGroups.length > 0 &&
      !availableGroups.some((g) => g.name === desiredGroup)
        ? availableGroups[0].name
        : desiredGroup;
    setNewTokenGroup(initialGroup);
    setNewTokenExtraGroupIds([]);
    setNewTokenUnlimited(true);
    setNewTokenBudgetCny("20");
    setNewTokenExpiresDays("0");
    setCreateVerifySecret("");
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
    let quotaCny = 0;
    if (!newTokenUnlimited) {
      const cny = Number.parseFloat(newTokenBudgetCny.trim());
      if (!Number.isFinite(cny) || cny <= 0) {
        toast.error("请输入大于 0 的有效额度金额（人民币元）");
        return;
      }
      quotaCny = cny;
    }
    const parsedDays = Number.parseInt(newTokenExpiresDays.trim(), 10);
    const expiresInDays =
      Number.isFinite(parsedDays) && parsedDays > 0 ? parsedDays : undefined;

    let verification: Sub2KeyVerificationInput | undefined;
    if (requiresKeyVerification) {
      verification = buildVerificationPayload(
        createVerifyMethod,
        createVerifySecret,
      );
      if (!verification) {
        toast.error(
          createVerifyMethod === "totp"
            ? "请输入 6 位 2FA 动态口令完成安全验证"
            : "请输入账户登录密码完成安全验证",
        );
        return;
      }
    }

    const primaryGroupId = groupIdByName.get(newTokenGroup) ?? null;
    const mergedGroupIds =
      primaryGroupId !== null
        ? Array.from(new Set([primaryGroupId, ...newTokenExtraGroupIds]))
        : newTokenExtraGroupIds.length > 0
          ? [...newTokenExtraGroupIds]
          : undefined;

    const runId = accountRunIdRef.current;
    createSubmittingRef.current = true;
    const targetApp = selectedApp;
    const shouldInject = injectAfterCreate;
    let createdToken: ZhudongToken | null = null;
    let resolvedGroup = newTokenGroup || "default";
    try {
      const created = await createTokenMutation.mutateAsync({
        name,
        group: newTokenGroup,
        ...(primaryGroupId !== null ? { groupId: primaryGroupId } : {}),
        ...(mergedGroupIds && mergedGroupIds.length > 1
          ? { groupIds: mergedGroupIds }
          : {}),
        unlimitedQuota: newTokenUnlimited,
        quotaCny: newTokenUnlimited ? 0 : quotaCny,
        ...(expiresInDays !== undefined ? { expiresInDays } : {}),
        ...(verification ? { verification } : {}),
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      toast.success(`已创建管家托管密钥「${created.name}」`, {
        description: "完整明文已自动加密保存至本机安全库，可随时一键注入客户端",
      });
      setWriteForbiddenNotice(null);
      setCreateVerifySecret("");
      setCreateOpen(false);
      resolvedGroup = created.group || newTokenGroup || "default";
      createdToken = created.group
        ? created
        : { ...created, group: resolvedGroup };
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("创建密钥失败", error);
    } finally {
      createSubmittingRef.current = false;
    }

    if (
      createdToken &&
      shouldInject &&
      mountedRef.current &&
      accountRunIdRef.current === runId
    ) {
      const resolution = getModelResolutionFor(
        targetApp,
        resolvedGroup,
        createdToken,
      );
      if (resolution.options.length === 0) {
        toast.warning(
          resolution.isNonChatOnlyGroup
            ? `密钥「${createdToken.name}」已创建，但分组「${resolvedGroup}」仅含生图/工具模型，不适用于对话编程客户端，未自动写入 ${targetApp.name}`
            : `密钥「${createdToken.name}」已创建，但分组「${resolvedGroup}」当前暂无可用模型，未自动写入 ${targetApp.name}`,
        );
      } else {
        await handleInjectToken(createdToken, resolution.options[0], targetApp);
      }
    }
  };

  const handleOpenSaveSecretModal = (token: ZhudongToken) => {
    setSaveSecretTarget(token);
    setSaveSecretInput("");
  };

  const handleSaveLocalSecretSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (
      !saveSecretTarget ||
      saveSecretSubmittingRef.current ||
      saveLocalSecretMutation.isPending
    ) {
      return;
    }
    const cleaned = saveSecretInput.trim();
    if (!cleaned || !cleaned.startsWith("sk-") || cleaned.length < 16) {
      toast.error("请粘贴完整的 sk-... 明文密钥");
      return;
    }
    const expectedPrefix = saveSecretTarget.keyPrefix?.trim();
    if (expectedPrefix && expectedPrefix.startsWith("sk-")) {
      const literalPrefix = expectedPrefix.split(/[*•…]|\.\.\./)[0].trim();
      if (literalPrefix.length > 3 && !cleaned.startsWith(literalPrefix)) {
        toast.warning(
          `粘贴的密钥前缀与「${saveSecretTarget.name}」记录的 ${expectedPrefix} 不一致，请核对是否为同一把密钥`,
        );
        return;
      }
    }
    const runId = accountRunIdRef.current;
    const target = saveSecretTarget;
    saveSecretSubmittingRef.current = true;
    try {
      await saveLocalSecretMutation.mutateAsync({
        id: target.id,
        apiKey: cleaned,
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      toast.success(`已为「${target.name}」补录本地加密明文`, {
        description: "现在可以直接一键注入到 AI 客户端或复制明文",
      });
      setSaveSecretTarget(null);
      setSaveSecretInput("");
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      toast.error("补录本地明文失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      saveSecretSubmittingRef.current = false;
    }
  };

  const handleOpenRotateModal = (token: ZhudongToken) => {
    if (isPersonalApiKeyReadOnly) {
      const msg =
        "轮换密钥需要写权限，请先前往官网 /profile 开启个人接口密钥写权限（allow_api_key_write），或切换账密登录（JWT）。";
      setWriteForbiddenNotice(msg);
      toast.warning("个人接口密钥当前仅只读", { description: msg });
      return;
    }
    setRotateTarget(token);
    setRotateVerifySecret("");
  };

  const handleRotateTokenSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (
      !rotateTarget ||
      rotateSubmittingRef.current ||
      updateTokenMutation.isPending
    ) {
      return;
    }
    let verification: Sub2KeyVerificationInput | undefined;
    if (requiresKeyVerification) {
      verification = buildVerificationPayload(
        rotateVerifyMethod,
        rotateVerifySecret,
      );
      if (!verification) {
        toast.error(
          rotateVerifyMethod === "totp"
            ? "请输入 6 位 2FA 动态口令以确认轮换密钥"
            : "请输入账户登录密码以确认轮换密钥",
        );
        return;
      }
    }
    const runId = accountRunIdRef.current;
    const target = rotateTarget;
    rotateSubmittingRef.current = true;
    try {
      const updated = await updateTokenMutation.mutateAsync({
        id: target.id,
        regenerateKey: true,
        ...(verification ? { verification } : {}),
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      setWriteForbiddenNotice(null);
      setRotateTarget(null);
      setRotateVerifySecret("");
      const activeInApp = isTokenActiveInCurrentApp(target);
      toast.success(`已轮换并缓存新密钥「${updated.name}」`, {
        description: activeInApp
          ? "新明文已加密保存至本机，请点击卡片上的「更新」将新密钥重新写入当前客户端。"
          : "新明文已自动加密保存至本机安全库，旧密钥已失效。",
      });
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("轮换密钥失败", error);
    } finally {
      rotateSubmittingRef.current = false;
    }
  };

  const handleOpenEditModal = (token: ZhudongToken) => {
    if (isPersonalApiKeyReadOnly) {
      const msg =
        "编辑密钥与模型限制需要写权限，请先在官网 /profile 开启 allow_api_key_write 或切换账密登录（JWT）。";
      setWriteForbiddenNotice(msg);
      toast.warning("个人接口密钥当前仅只读", { description: msg });
      return;
    }
    setEditTarget(token);
    setEditName(token.name);
    setEditGroup(token.group || availableGroups[0]?.name || "default");
    setEditActive(isTokenActiveStatus(token));
    setEditUnlimited(token.unlimitedQuota);
    setEditBudgetCny(token.quotaCny > 0 ? String(token.quotaCny) : "20");
    setEditExpiresDays("");
    setEditModelLimitsEnabled(Boolean(token.modelLimitsEnabled));
    const listText =
      token.modelLimitsList && token.modelLimitsList.length > 0
        ? token.modelLimitsList.join(", ")
        : token.modelLimits || "";
    setEditModelLimitsText(listText);
  };

  const handleEditTokenSubmit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (
      !editTarget ||
      editSubmittingRef.current ||
      updateTokenMutation.isPending ||
      updateModelLimitsMutation.isPending
    ) {
      return;
    }
    const trimmedName = editName.trim();
    if (!trimmedName) {
      toast.error("密钥名称不能为空");
      return;
    }
    let quotaCny = 0;
    if (!editUnlimited) {
      const parsed = Number.parseFloat(editBudgetCny.trim());
      if (!Number.isFinite(parsed) || parsed <= 0) {
        toast.error("请输入大于 0 的有效额度上限（元）");
        return;
      }
      quotaCny = parsed;
    }
    const parsedDays = editExpiresDays.trim()
      ? Number.parseInt(editExpiresDays.trim(), 10)
      : Number.NaN;
    const expiresInDays =
      Number.isFinite(parsedDays) && parsedDays > 0 ? parsedDays : undefined;
    const nextGroupId = groupIdByName.get(editGroup) ?? editTarget.groupId;
    const parsedLimitModels = editModelLimitsText
      .split(/[,，\n\s]+/)
      .map((s) => s.trim())
      .filter(Boolean);

    const runId = accountRunIdRef.current;
    const target = editTarget;
    editSubmittingRef.current = true;
    try {
      await updateTokenMutation.mutateAsync({
        id: target.id,
        name: trimmedName,
        ...(nextGroupId != null && nextGroupId > 0
          ? { groupId: nextGroupId }
          : {}),
        status: editActive ? "active" : "inactive",
        quotaCny: editUnlimited ? 0 : quotaCny,
        ...(expiresInDays !== undefined ? { expiresInDays } : {}),
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      await updateModelLimitsMutation.mutateAsync({
        id: target.id,
        enabled: editModelLimitsEnabled,
        models: editModelLimitsEnabled ? parsedLimitModels : [],
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      setWriteForbiddenNotice(null);
      setEditTarget(null);
      toast.success(`已更新密钥「${trimmedName}」配置与模型限制`);
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("更新密钥配置失败", error);
    } finally {
      editSubmittingRef.current = false;
    }
  };

  const handleQuickCreateAndInject = async () => {
    if (quickCreatingRef.current || quickCreating) return;
    if (!isAccountLoggedIn) {
      onOpenLogin();
      return;
    }
    if (isPersonalApiKeyReadOnly) {
      const msg =
        "当前个人接口密钥（uak_）处于只读模式，请先前往官网 /profile 开启写权限（allow_api_key_write）或切换账密登录（JWT）。";
      setWriteForbiddenNotice(msg);
      toast.warning("个人接口密钥当前仅只读", { description: msg });
      return;
    }
    if (requiresKeyVerification) {
      toast.info(
        "当前站点开启了创建密钥安全验证，请输入密码或 2FA 验证码后确认创建",
      );
      handleOpenCreateModal(
        primaryRecommendedGroup,
        `${selectedApp.shortName}-${primaryRecommendedGroup.slice(0, 12)}`,
      );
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
    const runId = accountRunIdRef.current;
    quickCreatingRef.current = true;
    setQuickCreating(true);
    try {
      const primaryGroupId = groupIdByName.get(primaryRecommendedGroup) ?? null;
      const created = await createTokenMutation.mutateAsync({
        name: `${targetApp.shortName}-${primaryRecommendedGroup.slice(0, 12)}`,
        group: primaryRecommendedGroup,
        ...(primaryGroupId !== null ? { groupId: primaryGroupId } : {}),
        unlimitedQuota: true,
        quotaCny: 0,
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      const group = created.group || primaryRecommendedGroup;
      const resolution = getModelResolutionFor(targetApp, group, created);
      const modelOptions = resolution.options;
      const model = modelOptions[0] ?? "";
      if (!model) {
        toast.warning(
          resolution.isNonChatOnlyGroup
            ? `已创建「${group}」密钥，但该分组仅含生图/工具模型，不适用于对话编程客户端，未自动写入 ${targetApp.name}`
            : `已创建「${group}」密钥，但该分组当前暂无可用模型，未自动写入 ${targetApp.name}`,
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
        keyPrefix: created.keyPrefix || null,
        tokenName: created.name,
        group,
        model,
        ...(codexExtraModels ? { extraModels: codexExtraModels } : {}),
        ...claudeTiers,
        apiFormat: deriveApiFormat(targetConfigAppId, model),
        activate: true,
        enableProxyRoute: supportsLocalProxy ? localProxyEnabled : false,
      });
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary ||
          `已自动创建「${primaryRecommendedGroup}」密钥并启用到 ${targetApp.name}`,
      );
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("一键创建并接入失败", error);
    } finally {
      quickCreatingRef.current = false;
      if (mountedRef.current) {
        setQuickCreating(false);
      }
    }
  };

  const handleInjectToken = async (
    token: ZhudongToken,
    model: string,
    appOverride?: ZhudongAppSpec,
  ) => {
    if (!isTokenPlaintextAvailable(token)) {
      toast.warning("该密钥本地暂无明文，无法写入客户端", {
        description:
          "请点击卡片下方的「补录本地明文」「轮换生成新密钥」或「新建管家托管密钥」。",
      });
      return;
    }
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
    const runId = accountRunIdRef.current;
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
        keyPrefix: token.keyPrefix || null,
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
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      userTouchedProxyAppsRef.current.delete(targetConfigAppId);
      toast.success(
        result.configSummary ||
          `已将「${token.name}」同步并启用至 ${targetApp.name}`,
      );
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      toast.error(`写入 ${targetApp.name} 配置失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      injectingKeysRef.current.delete(keyId);
      if (mountedRef.current) {
        setInjectingKeys((prev) => {
          if (!prev.has(keyId)) return prev;
          const next = new Set(prev);
          next.delete(keyId);
          return next;
        });
      }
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
    const recGroups = getRecommendedGroupsForApp(app);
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
        keyPrefix: tok.keyPrefix || null,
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

    const runId = accountRunIdRef.current;
    batchSubmittingRef.current = true;
    try {
      const results = await batchInjectMutation.mutateAsync(requests);
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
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
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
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
    const runId = accountRunIdRef.current;
    clearingLimitTokenIdsRef.current.add(token.id);
    setClearingLimitTokenIds((prev) => {
      const next = new Set(prev);
      next.add(token.id);
      return next;
    });
    try {
      await clearModelLimitsMutation.mutateAsync(token.id);
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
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
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("解除令牌模型限制失败", error);
    } finally {
      clearingLimitTokenIdsRef.current.delete(token.id);
      if (mountedRef.current) {
        setClearingLimitTokenIds((prev) => {
          if (!prev.has(token.id)) return prev;
          const next = new Set(prev);
          next.delete(token.id);
          return next;
        });
      }
    }
  };

  const handleDeleteToken = async () => {
    if (!deleteTarget || deletingRef.current) return;
    const runId = accountRunIdRef.current;
    const target = deleteTarget;
    deletingRef.current = true;
    try {
      await deleteTokenMutation.mutateAsync(target.id);
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      toast.success(`已删除密钥「${target.name}」`);
    } catch (error) {
      if (!mountedRef.current || accountRunIdRef.current !== runId) return;
      handleKeyWriteError("删除密钥失败", error);
    } finally {
      deletingRef.current = false;
      if (mountedRef.current) {
        setDeleteTarget(null);
      }
    }
  };

  const activeProviderChecking =
    probingGatewayApps.has(selectedConfigAppId) ||
    (currentAppSync?.activeProviderId
      ? isChecking(currentAppSync.activeProviderId, selectedConfigAppId)
      : false);

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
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
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto overflow-x-hidden scroll-stable px-6 pb-10 pt-4"
      >
        <div className="mx-auto flex w-full min-w-0 max-w-[1060px] flex-col gap-5">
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
                  onClick={() => handleOpenCreateModal()}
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
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex min-w-0 flex-wrap items-center gap-2">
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
                  disabled={
                    tokensQuery.isFetching ||
                    pricingQuery.isFetching ||
                    availableGroupsQuery.isFetching
                  }
                  onClick={() => {
                    const tasks: Promise<unknown>[] = [
                      tokensQuery.refetch(),
                      pricingQuery.refetch(),
                      syncStatusQuery.refetch(),
                      siteStatusQuery.refetch(),
                    ];
                    if (isAccountLoggedIn) {
                      tasks.push(availableGroupsQuery.refetch());
                    }
                    if (isJwt) {
                      tasks.push(verificationFactorsQuery.refetch());
                    }
                    if (isApiKeyMode) {
                      tasks.push(quickKeyBillingQuery.refetch());
                    }
                    void Promise.allSettled(tasks);
                  }}
                >
                  <RefreshCw
                    className={cn(
                      "h-3.5 w-3.5",
                      (tokensQuery.isFetching ||
                        pricingQuery.isFetching ||
                        availableGroupsQuery.isFetching) &&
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
                    支持原生账密登录（含 2FA）、个人接口密钥（
                    <span className="font-mono">uak_...</span>
                    ）或单把 <span className="font-mono">sk-...</span>{" "}
                    密钥免登极速接入。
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
                {/* 403 PERSONAL_API_KEY_FORBIDDEN or read-only uak_ guidance banner */}
                {(writeForbiddenNotice || isPersonalApiKeyReadOnly) && (
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-panel border border-warning/45 bg-warning-soft/80 px-4 py-3 text-[12.5px] text-warning-text">
                    <div className="flex min-w-0 flex-1 items-start gap-2">
                      <Lock className="mt-0.5 h-4 w-4 shrink-0" />
                      <div className="min-w-0 space-y-0.5">
                        <div className="font-semibold">
                          个人接口密钥（uak_）当前处于只读模式
                        </div>
                        <div className="opacity-90">
                          {writeForbiddenNotice ||
                            "如需在管家内新建、编辑、轮换或删除 API 密钥，请前往官网安全设置开启 allow_api_key_write，或切换为账密登录（JWT）。"}
                        </div>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Button
                        type="button"
                        variant="solid"
                        size="compact"
                        onClick={() => {
                          void settingsApi
                            .openExternal(profileUrl)
                            .catch((error) => {
                              toast.error("打开官网安全设置失败", {
                                description:
                                  extractErrorMessage(error) || undefined,
                              });
                            });
                        }}
                      >
                        前往 /profile 开启写权限
                        <ExternalLink className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="neutral"
                        size="compact"
                        onClick={onOpenLogin}
                      >
                        切换账密登录
                      </Button>
                    </div>
                  </div>
                )}

                {/* Rich sk- Quick Mode /v1/account/key & /v1/account/groups info panel */}
                {isApiKeyMode && (
                  <div className="zd-card space-y-2.5 rounded-panel p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="rounded-full px-2.5 py-0.5 text-[11px] font-semibold zd-amber-pill">
                          {getAuthModeLabel("api_key")}
                        </span>
                        <span className="text-[13.5px] font-semibold text-fg-1">
                          {quickKeyBillingQuery.data?.accountKey?.name ||
                            session?.quickKeyLabel ||
                            "当前推理密钥"}
                        </span>
                        {quickKeyBillingQuery.data?.accountKey && (
                          <span
                            className={cn(
                              "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                              quickKeyBillingQuery.data.accountKey.isUsable
                                ? "bg-success-soft text-success-text"
                                : "bg-danger-soft text-danger-text",
                            )}
                          >
                            {quickKeyBillingQuery.data.accountKey.isUsable
                              ? "状态正常"
                              : quickKeyBillingQuery.data.accountKey
                                  .unusableCause ||
                                quickKeyBillingQuery.data.accountKey.status ||
                                "不可用"}
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-1.5">
                        <Button
                          type="button"
                          variant="quiet"
                          size="compact"
                          disabled={quickKeyBillingQuery.isFetching}
                          onClick={() => void quickKeyBillingQuery.refetch()}
                        >
                          <RefreshCw
                            className={cn(
                              "h-3.5 w-3.5",
                              quickKeyBillingQuery.isFetching && "animate-spin",
                            )}
                          />
                          刷新密钥状态
                        </Button>
                        <Button
                          type="button"
                          variant="quiet"
                          size="compact"
                          onClick={() => {
                            void settingsApi
                              .openExternal(keyUsageUrl)
                              .catch(() => undefined);
                          }}
                        >
                          密钥自查页
                          <ExternalLink className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </div>

                    {quickKeyBillingQuery.isLoading ? (
                      <div className="flex items-center gap-2 text-caption text-fg-2">
                        <Loader2 className="h-3.5 w-3.5 animate-spin text-action-text" />
                        正在拉取 /v1/account/key 与绑定分组信息...
                      </div>
                    ) : quickKeyBillingQuery.data?.accountKey ? (
                      <div className="space-y-2 text-[12px] text-fg-2">
                        <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                          <span>
                            额度：
                            <strong className="font-mono tabular-nums text-fg-1">
                              {!quickKeyBillingQuery.data.accountKey
                                .quotaLimited
                                ? quickKeyBillingQuery.data.accountBalanceCny !=
                                  null
                                  ? `共享余额 ${formatCny(quickKeyBillingQuery.data.accountBalanceCny, 2)}`
                                  : "不限额度"
                                : `剩余 ${formatCny(quickKeyBillingQuery.data.accountKey.quotaRemainingCny, 2)} / ${formatCny(quickKeyBillingQuery.data.accountKey.quotaLimitCny, 2)}`}
                            </strong>
                          </span>
                          <span>
                            已消费：
                            <strong className="font-mono tabular-nums text-fg-1">
                              {formatCny(
                                quickKeyBillingQuery.data.accountKey
                                  .quotaUsedCny,
                                2,
                              )}
                            </strong>
                          </span>
                          <span>
                            有效期：
                            <strong className="text-fg-1">
                              {formatExpiryShort(
                                quickKeyBillingQuery.data.accountKey.expiresAt,
                              )}
                            </strong>
                            {quickKeyBillingQuery.data.accountKey
                              .daysUntilExpiry != null && (
                              <span className="ms-1 text-fg-3">
                                （剩{" "}
                                {
                                  quickKeyBillingQuery.data.accountKey
                                    .daysUntilExpiry
                                }{" "}
                                天）
                              </span>
                            )}
                          </span>
                          {quickKeyBillingQuery.data.accountKey
                            .concurrencyLimit != null && (
                            <span>
                              并发上限：
                              <strong className="font-mono text-fg-1">
                                {
                                  quickKeyBillingQuery.data.accountKey
                                    .concurrencyLimit
                                }
                              </strong>
                            </span>
                          )}
                          {quickKeyBillingQuery.data.accountKey.routeMode && (
                            <span>
                              路由模式：
                              <strong className="font-mono text-fg-1">
                                {quickKeyBillingQuery.data.accountKey.routeMode}
                              </strong>
                            </span>
                          )}
                        </div>

                        {quickKeyBillingQuery.data.accountKey.groups.length >
                          0 && (
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-fg-3">可用分组：</span>
                            {quickKeyBillingQuery.data.accountKey.groups.map(
                              (g) => (
                                <span
                                  key={g.id}
                                  className="inline-flex items-center gap-1 rounded bg-subtle px-2 py-0.5 text-[11px] font-medium text-fg-1"
                                >
                                  {g.name}
                                  <span className="font-mono text-action-text">
                                    {formatGroupRatioText(g)}
                                  </span>
                                </span>
                              ),
                            )}
                          </div>
                        )}

                        {!quickKeyBillingQuery.data.accountKey.isUsable && (
                          <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-danger/40 bg-danger-soft px-3 py-2 text-[12px] text-danger-text">
                            <span>
                              该密钥当前不可用于推理调用（原因：
                              {quickKeyBillingQuery.data.accountKey
                                .unusableCause ||
                                quickKeyBillingQuery.data.message ||
                                "已过期、已耗尽或已禁用"}
                              ）。
                            </span>
                            <Button
                              type="button"
                              variant="neutral"
                              size="compact"
                              onClick={() => {
                                void settingsApi
                                  .openExternal(purchaseUrl)
                                  .catch(() => undefined);
                              }}
                            >
                              前往充值 / 续费
                              <ExternalLink className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        )}
                      </div>
                    ) : quickKeyBillingQuery.data ? (
                      <div className="text-[12px] text-fg-2">
                        {quickKeyBillingQuery.data.message ||
                          "已完成单 Key 基础探测，可直接使用下方卡片接入客户端。"}
                      </div>
                    ) : null}
                  </div>
                )}

                {/* 1-Click Create & Inject Card when recommended group token is missing */}
                {isAccountLoggedIn &&
                  !tokensQuery.isLoading &&
                  !tokensQuery.isError &&
                  !hasRecommendedGroupToken &&
                  (() => {
                    const quickCreateRes = getModelResolutionFor(
                      selectedApp,
                      primaryRecommendedGroup,
                    );
                    const quickCreateModel = quickCreateRes.options[0] ?? "";
                    return (
                      <div className="flex flex-wrap items-center justify-between gap-4 rounded-panel border border-dashed border-[var(--zd-brand-border)] bg-primary/10 p-4">
                        <div className="min-w-0 flex-1 basis-[260px] space-y-1">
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
                            ) : quickCreateRes.isNonChatOnlyGroup ? (
                              `当前分组「${primaryRecommendedGroup}」仅含生图/工具模型，不适用于对话编程客户端，请点击上方「新建分组密钥」选择对话分组。`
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
                              ? quickCreateRes.isNonChatOnlyGroup
                                ? `分组「${primaryRecommendedGroup}」仅含生图/工具模型，不适用于对话编程客户端`
                                : `分组「${primaryRecommendedGroup}」当前暂无可用模型`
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
                      const isNonChatOnlyGroup =
                        modelResolution.isNonChatOnlyGroup;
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
                          !isNonChatOnlyGroup &&
                          modelResolution.groupModels.length > 0 &&
                          !modelResolution.groupModels.includes(
                            configuredModel,
                          ),
                      );
                      const isDisabledStatus = !isTokenActiveStatus(token);
                      const isExpiredToken = isTokenExpired(token);
                      const isDepletedToken = isTokenDepleted(token);
                      const hasLocalPlaintext =
                        isTokenPlaintextAvailable(token);
                      const isRemoteHashedOnly =
                        token.id > 0 && !hasLocalPlaintext;
                      const isUnavailableToken =
                        isDisabledStatus || isExpiredToken || isDepletedToken;
                      const isNoAvailableModels = modelOptions.length === 0;
                      const cannotInjectToken =
                        anyActionPendingCurrentApp ||
                        isUnavailableToken ||
                        isRemoteHashedOnly ||
                        isNoAvailableModels ||
                        isGroupUnavailable;
                      const unavailableReason = isDisabledStatus
                        ? "该密钥已禁用，无法写入配置"
                        : isExpiredToken
                          ? "该密钥已过期，无法写入配置"
                          : isDepletedToken
                            ? "该密钥额度已用尽，无法写入配置"
                            : isRemoteHashedOnly
                              ? "该密钥仅前缀可见（服务端哈希存储），请先补录本地明文、轮换新密钥或新建托管密钥"
                              : undefined;
                      const injectDisabledTitle = unavailableReason
                        ? unavailableReason
                        : isGroupUnavailable
                          ? "该分组已在站点下架或当前账号不可用，无法写入配置"
                          : isNonChatOnlyGroup
                            ? "该分组仅含生图/工具模型，不适用于对话编程客户端"
                            : hasModelLimitsConflict
                              ? `该密钥模型限制（${(modelResolution.tokenLimits ?? []).join("、")}）与「${token.group || "default"}」分组可用模型（${modelResolution.groupModels.join("、")}）冲突，请先解除模型限制`
                              : isNoAvailableModels
                                ? "该分组当前暂无可用模型，无法写入配置"
                                : undefined;
                      const quotaLabel = token.unlimitedQuota
                        ? "不限额度"
                        : `剩余 ${formatCny(token.remainCny, 2)}`;
                      const busyThis = injectingKeys.has(cardKey);
                      const busyDeactivate = deactivatingKeys.has(cardKey);
                      const busyClearLimits = clearingLimitTokenIds.has(
                        token.id,
                      );

                      return (
                        <div
                          key={`${token.id}-${token.maskedKey}`}
                          className={cn(
                            "zd-card flex min-w-0 flex-col gap-2.5 rounded-panel px-4 py-3.5 transition-all",
                            isActive &&
                              "border-[var(--zd-brand-border)] ring-1 ring-[var(--zd-brand-border)]",
                            isUnavailableToken && "opacity-65",
                          )}
                        >
                          <div className="flex flex-wrap items-center justify-between gap-3">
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
                                {isNonChatOnlyGroup && (
                                  <span
                                    title="该分组仅含生图/工具模型，不适用于对话编程客户端"
                                    className="rounded-full bg-subtle px-2 py-0.5 text-[10.5px] font-semibold text-fg-2"
                                  >
                                    仅生图/工具模型
                                  </span>
                                )}
                                {isRemoteHashedOnly && (
                                  <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-warning-text">
                                    <Lock className="h-3 w-3" />
                                    仅前缀可见（服务端哈希存储）
                                  </span>
                                )}
                                {token.needsRotation && (
                                  <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[10.5px] font-semibold text-warning-text">
                                    建议轮换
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
                                {token.expiresAt && (
                                  <span className="text-[11px] text-fg-3">
                                    到期：{formatExpiryShort(token.expiresAt)}
                                  </span>
                                )}
                                {isRemoteHashedOnly ? (
                                  <span
                                    className="inline-flex items-center gap-1 font-mono text-fg-3"
                                    title="服务端仅保存哈希，无法直接复制明文"
                                  >
                                    {token.keyPrefix || token.maskedKey}
                                  </span>
                                ) : (
                                  <button
                                    type="button"
                                    onClick={() => {
                                      const runId = accountRunIdRef.current;
                                      void (async () => {
                                        let rawKey =
                                          token.id > 0
                                            ? await zhudongApi.revealTokenKey(
                                                token.id,
                                              )
                                            : token.key;
                                        if (
                                          !mountedRef.current ||
                                          accountRunIdRef.current !== runId
                                        ) {
                                          return;
                                        }
                                        if (
                                          !rawKey ||
                                          rawKey.includes("*") ||
                                          rawKey.includes("•")
                                        ) {
                                          throw new Error(
                                            "本地安全库暂无此密钥明文，请先补录明文或轮换密钥",
                                          );
                                        }
                                        await copySecretText(rawKey);
                                        if (
                                          !mountedRef.current ||
                                          accountRunIdRef.current !== runId
                                        ) {
                                          return;
                                        }
                                        toast.success(
                                          `已复制密钥「${token.name}」`,
                                          {
                                            description:
                                              "为保护密钥安全，若剪贴板未变更将在 60 秒后尝试自动清理。",
                                          },
                                        );
                                      })().catch((error) => {
                                        if (
                                          !mountedRef.current ||
                                          accountRunIdRef.current !== runId
                                        ) {
                                          return;
                                        }
                                        const parsed = parseZhudongError(error);
                                        if (
                                          parsed.code ===
                                          "LOCAL_KEY_SECRET_MISSING"
                                        ) {
                                          handleOpenSaveSecretModal(token);
                                          return;
                                        }
                                        if (
                                          parsed.code ===
                                            "LOCAL_KEY_SECRET_STALE" ||
                                          parsed.code === "API_KEY_NOT_FOUND"
                                        ) {
                                          void tokensQuery.refetch();
                                          toast.warning(
                                            "本地缓存的密钥已失效",
                                            {
                                              description:
                                                parsed.message ||
                                                extractErrorMessage(error) ||
                                                undefined,
                                            },
                                          );
                                          return;
                                        }
                                        toast.error("复制密钥失败", {
                                          description:
                                            parsed.message ||
                                            extractErrorMessage(error) ||
                                            undefined,
                                        });
                                      });
                                    }}
                                    className="inline-flex items-center gap-1 font-mono text-fg-3 hover:text-action-text"
                                    title="点击复制完整 sk- 密钥（来自本机加密安全库）"
                                  >
                                    {token.maskedKey || token.keyPrefix}
                                    <Copy className="h-3 w-3" />
                                  </button>
                                )}
                              </div>
                            </div>

                            <div className="flex max-w-full flex-wrap items-center gap-2">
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
                                      isNonChatOnlyGroup
                                        ? "仅含生图/工具模型"
                                        : hasModelLimitsConflict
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
                                <div className="inline-flex items-center gap-0.5">
                                  <Button
                                    type="button"
                                    variant="quiet"
                                    size="icon-compact"
                                    aria-label={`编辑密钥 ${token.name}`}
                                    title={
                                      canWriteKeys
                                        ? "编辑名称、额度、分组与模型白名单"
                                        : "需开启个人密钥写权限或账密登录"
                                    }
                                    onClick={() => handleOpenEditModal(token)}
                                    className="text-fg-3 hover:text-action-text"
                                  >
                                    <Edit3 className="h-3.5 w-3.5" />
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="quiet"
                                    size="icon-compact"
                                    aria-label={`轮换密钥 ${token.name}`}
                                    title={
                                      canWriteKeys
                                        ? "轮换生成新明文密钥（旧密钥立即失效）"
                                        : "需开启个人密钥写权限或账密登录"
                                    }
                                    onClick={() => handleOpenRotateModal(token)}
                                    className="text-fg-3 hover:text-action-text"
                                  >
                                    <RotateCw className="h-3.5 w-3.5" />
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="quiet"
                                    size="icon-compact"
                                    aria-label={`删除密钥 ${token.name}`}
                                    onClick={() => {
                                      if (isPersonalApiKeyReadOnly) {
                                        handleKeyWriteError(
                                          "删除密钥失败",
                                          "[PERSONAL_API_KEY_FORBIDDEN]",
                                        );
                                        return;
                                      }
                                      setDeleteTarget(token);
                                    }}
                                    className="text-fg-3 hover:text-danger-text"
                                  >
                                    <Trash2 className="h-3.5 w-3.5" />
                                  </Button>
                                </div>
                              )}
                            </div>
                          </div>

                          {/* Non-chat-only group hint (e.g. GPT生图) */}
                          {isNonChatOnlyGroup && (
                            <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border bg-subtle/80 px-3 py-2 text-[12px] text-fg-2">
                              <span className="min-w-0 flex-1 basis-[240px] leading-snug">
                                该分组仅含生图/工具模型
                                {modelResolution.filteredNonChatModels.length >
                                0
                                  ? `（如 ${modelResolution.filteredNonChatModels.slice(0, 3).join("、")}${modelResolution.filteredNonChatModels.length > 3 ? " 等" : ""}）`
                                  : ""}
                                ，不适用于对话编程客户端，请使用对话分组密钥或通过
                                API 直接调用。
                              </span>
                            </div>
                          )}

                          {/* Explicit 3-action panel for remote hashed keys without cached local plaintext */}
                          {isRemoteHashedOnly && (
                            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 rounded-control border border-warning/40 bg-warning-soft/65 px-3 py-2 text-[12px] text-warning-text">
                              <span className="min-w-0 flex-1 basis-[260px] leading-snug">
                                服务端仅存哈希，本地无明文，需托管后才能注入客户端：
                              </span>
                              <div className="flex max-w-full flex-wrap items-center gap-1.5">
                                <Button
                                  type="button"
                                  variant="neutral"
                                  size="compact"
                                  onClick={() =>
                                    handleOpenSaveSecretModal(token)
                                  }
                                >
                                  <KeyRound className="h-3.5 w-3.5" />
                                  补录本地明文
                                </Button>
                                <Button
                                  type="button"
                                  variant="neutral"
                                  size="compact"
                                  onClick={() => handleOpenRotateModal(token)}
                                >
                                  <RotateCw className="h-3.5 w-3.5" />
                                  轮换新密钥
                                </Button>
                                <Button
                                  type="button"
                                  variant="solid"
                                  size="compact"
                                  onClick={() =>
                                    handleOpenCreateModal(
                                      token.group || primaryRecommendedGroup,
                                      `${selectedApp.shortName}-托管密钥`,
                                    )
                                  }
                                >
                                  <Plus className="h-3.5 w-3.5" />
                                  新建托管密钥
                                </Button>
                              </div>
                            </div>
                          )}

                          {hasModelLimitsConflict && (
                            <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-control border border-warning/40 bg-warning-soft/80 px-3 py-2 text-[12px] text-warning-text">
                              <span className="min-w-0 flex-1 basis-[240px] leading-relaxed">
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
          if (!nextOpen) {
            setCreateVerifySecret("");
          }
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
            <DialogTitle>新建诛冬管家托管密钥</DialogTitle>
            <DialogDescription>
              为 {selectedApp.name} 创建一把专用分组 API
              密钥，完整明文将在创建瞬间加密缓存至本机安全库。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => void handleCreateTokenSubmit(e)}
            className="max-h-[70vh] space-y-3.5 overflow-y-auto px-6 pb-2"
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
                主绑定线路分组
              </span>
              <Select
                value={newTokenGroup}
                onValueChange={(value) => {
                  setNewTokenGroup(value);
                  const nextId = groupIdByName.get(value);
                  if (nextId != null) {
                    setNewTokenExtraGroupIds((prev) =>
                      prev.filter((id) => id !== nextId),
                    );
                  }
                }}
              >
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
              {getModelResolutionFor(selectedApp, newTokenGroup)
                .isNonChatOnlyGroup && (
                <p className="m-0 rounded-control border border-warning/40 bg-warning-soft/60 px-2.5 py-1.5 text-[11.5px] text-warning-text">
                  该分组仅含生图/工具模型，不适用于对话编程客户端；创建后仅保存密钥供
                  API 调用，不会自动写入 {selectedApp.name}。
                </p>
              )}
            </label>

            {availableGroups.filter(
              (g) => g.id !== null && g.name !== newTokenGroup,
            ).length > 0 && (
              <div className="space-y-1.5">
                <span className="text-caption font-medium text-fg-1">
                  附加可访问分组（可选，多分组路由）
                </span>
                <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto rounded-control border border-border bg-muted/30 p-2">
                  {availableGroups
                    .filter((g) => g.id !== null && g.name !== newTokenGroup)
                    .map((g) => {
                      const gid = g.id!;
                      const checked = newTokenExtraGroupIds.includes(gid);
                      return (
                        <button
                          key={gid}
                          type="button"
                          onClick={() =>
                            setNewTokenExtraGroupIds((prev) =>
                              checked
                                ? prev.filter((id) => id !== gid)
                                : [...prev, gid],
                            )
                          }
                          className={cn(
                            "rounded-full border px-2 py-0.5 text-[11px] transition-colors",
                            checked
                              ? "border-action bg-action-soft font-semibold text-action-text"
                              : "border-border bg-surface text-fg-2 hover:text-fg-1",
                          )}
                        >
                          {checked ? "✓ " : "+ "}
                          {g.name}
                        </button>
                      );
                    })}
                </div>
              </div>
            )}

            <div className="flex items-center justify-between rounded-control border border-border bg-muted/50 px-3 py-2.5">
              <div>
                <div className="text-body font-medium text-fg-1">不限额度</div>
                <div className="text-caption text-fg-3">
                  quota = 0，直接共享账户总余额（推荐）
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
                  密钥额度上限（人民币 ¥，1:1 直扣）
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

            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">有效期</span>
              <Select
                value={newTokenExpiresDays}
                onValueChange={setNewTokenExpiresDays}
              >
                <SelectTrigger>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="0">永不过期</SelectItem>
                  <SelectItem value="7">7 天</SelectItem>
                  <SelectItem value="30">30 天</SelectItem>
                  <SelectItem value="90">90 天</SelectItem>
                  <SelectItem value="365">365 天</SelectItem>
                </SelectContent>
              </Select>
            </label>

            {requiresKeyVerification ? (
              <div className="space-y-2 rounded-control border border-[var(--zd-brand-border)] bg-action-soft/50 p-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-fg-1">
                    <Lock className="h-3.5 w-3.5 text-action-text" />
                    创建密钥安全验证
                  </span>
                  {verifySupportsPassword && verifySupportsTotp && (
                    <div className="inline-flex rounded bg-subtle p-0.5 text-[11px]">
                      <button
                        type="button"
                        onClick={() => {
                          setCreateVerifyMethod("password");
                          setCreateVerifySecret("");
                        }}
                        className={cn(
                          "rounded px-2 py-0.5 font-medium",
                          createVerifyMethod === "password"
                            ? "bg-surface text-fg-1 shadow-sm"
                            : "text-fg-2",
                        )}
                      >
                        账户密码
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setCreateVerifyMethod("totp");
                          setCreateVerifySecret("");
                        }}
                        className={cn(
                          "rounded px-2 py-0.5 font-medium",
                          createVerifyMethod === "totp"
                            ? "bg-surface text-fg-1 shadow-sm"
                            : "text-fg-2",
                        )}
                      >
                        2FA 口令
                      </button>
                    </div>
                  )}
                </div>
                <Input
                  type={createVerifyMethod === "password" ? "password" : "text"}
                  inputMode={
                    createVerifyMethod === "totp" ? "numeric" : undefined
                  }
                  value={createVerifySecret}
                  onChange={(e) => setCreateVerifySecret(e.target.value)}
                  placeholder={
                    createVerifyMethod === "totp"
                      ? "请输入 6 位 2FA 动态验证码"
                      : "请输入当前诛冬账户登录密码"
                  }
                  className={createVerifyMethod === "totp" ? "font-mono" : ""}
                />
              </div>
            ) : (
              isPersonalApiKeyMode &&
              canWriteKeys && (
                <div className="rounded-control border border-border bg-subtle/60 px-3 py-2 text-[11.5px] text-fg-2">
                  当前使用已授权写权限的个人接口密钥（uak_），自动免密创建密钥。
                </div>
              )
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
                onClick={() => {
                  setCreateOpen(false);
                  setCreateVerifySecret("");
                }}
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

      {/* Action ①: Save Local Plaintext Secret Modal */}
      <Dialog
        open={Boolean(saveSecretTarget)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && saveLocalSecretMutation.isPending) return;
          if (!nextOpen) {
            setSaveSecretTarget(null);
            setSaveSecretInput("");
          }
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>补录本地明文密钥</DialogTitle>
            <DialogDescription>
              为「{saveSecretTarget?.name}」（前缀{" "}
              <span className="font-mono">
                {saveSecretTarget?.keyPrefix || saveSecretTarget?.maskedKey}
              </span>
              ）补录完整 <span className="font-mono">sk-...</span>{" "}
              明文。明文仅加密保存在本机钥匙串/本地库，不会上传第三方。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => void handleSaveLocalSecretSubmit(e)}
            className="space-y-4 px-6 pb-2"
          >
            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                完整 API Key 明文
              </span>
              <Input
                type="password"
                value={saveSecretInput}
                onChange={(e) => setSaveSecretInput(e.target.value)}
                placeholder="粘贴该密钥创建时保存的 sk-... 完整明文"
                className="font-mono"
              />
            </label>
            <DialogFooter className="px-0">
              <Button
                type="button"
                variant="neutral"
                disabled={saveLocalSecretMutation.isPending}
                onClick={() => {
                  setSaveSecretTarget(null);
                  setSaveSecretInput("");
                }}
              >
                取消
              </Button>
              <Button
                type="submit"
                variant="solid"
                disabled={saveLocalSecretMutation.isPending}
              >
                {saveLocalSecretMutation.isPending && (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                )}
                加密保存到本机
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Action ②: Rotate Key (regenerateKey: true) Modal */}
      <Dialog
        open={Boolean(rotateTarget)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && updateTokenMutation.isPending) return;
          if (!nextOpen) {
            setRotateTarget(null);
            setRotateVerifySecret("");
          }
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>轮换生成新密钥</DialogTitle>
            <DialogDescription>
              将重置「{rotateTarget?.name}
              」的密钥值并立即缓存新明文到本机安全库。
              <strong className="text-danger-text">
                旧密钥字符串将立即失效
              </strong>
              ，请确认没有其他未同步服务正在依赖旧密钥。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => void handleRotateTokenSubmit(e)}
            className="space-y-4 px-6 pb-2"
          >
            {requiresKeyVerification ? (
              <div className="space-y-2 rounded-control border border-[var(--zd-brand-border)] bg-action-soft/50 p-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-fg-1">
                    <Lock className="h-3.5 w-3.5 text-action-text" />
                    轮换密钥安全验证
                  </span>
                  {verifySupportsPassword && verifySupportsTotp && (
                    <div className="inline-flex rounded bg-subtle p-0.5 text-[11px]">
                      <button
                        type="button"
                        onClick={() => {
                          setRotateVerifyMethod("password");
                          setRotateVerifySecret("");
                        }}
                        className={cn(
                          "rounded px-2 py-0.5 font-medium",
                          rotateVerifyMethod === "password"
                            ? "bg-surface text-fg-1 shadow-sm"
                            : "text-fg-2",
                        )}
                      >
                        账户密码
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setRotateVerifyMethod("totp");
                          setRotateVerifySecret("");
                        }}
                        className={cn(
                          "rounded px-2 py-0.5 font-medium",
                          rotateVerifyMethod === "totp"
                            ? "bg-surface text-fg-1 shadow-sm"
                            : "text-fg-2",
                        )}
                      >
                        2FA 口令
                      </button>
                    </div>
                  )}
                </div>
                <Input
                  type={rotateVerifyMethod === "password" ? "password" : "text"}
                  inputMode={
                    rotateVerifyMethod === "totp" ? "numeric" : undefined
                  }
                  value={rotateVerifySecret}
                  onChange={(e) => setRotateVerifySecret(e.target.value)}
                  placeholder={
                    rotateVerifyMethod === "totp"
                      ? "请输入 6 位 2FA 动态验证码"
                      : "请输入当前诛冬账户登录密码"
                  }
                  className={rotateVerifyMethod === "totp" ? "font-mono" : ""}
                />
              </div>
            ) : (
              isPersonalApiKeyMode &&
              canWriteKeys && (
                <div className="rounded-control border border-border bg-subtle/60 px-3 py-2 text-[11.5px] text-fg-2">
                  当前使用写权限个人接口密钥（uak_），自动免密执行单 Key 轮换。
                </div>
              )
            )}
            <DialogFooter className="px-0">
              <Button
                type="button"
                variant="neutral"
                disabled={updateTokenMutation.isPending}
                onClick={() => {
                  setRotateTarget(null);
                  setRotateVerifySecret("");
                }}
              >
                取消
              </Button>
              <Button
                type="submit"
                variant="solid"
                disabled={updateTokenMutation.isPending}
              >
                {updateTokenMutation.isPending && (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                )}
                确认轮换并缓存新明文
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Edit Token & Model Limits Modal */}
      <Dialog
        open={Boolean(editTarget)}
        onOpenChange={(nextOpen) => {
          if (
            !nextOpen &&
            (updateTokenMutation.isPending ||
              updateModelLimitsMutation.isPending)
          ) {
            return;
          }
          if (!nextOpen) setEditTarget(null);
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>编辑密钥与模型白名单</DialogTitle>
            <DialogDescription>
              调整密钥分组、人民币额度上限、启停状态及模型白名单限制。
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => void handleEditTokenSubmit(e)}
            className="max-h-[70vh] space-y-3.5 overflow-y-auto px-6 pb-2"
          >
            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                密钥名称
              </span>
              <Input
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
              />
            </label>

            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                绑定线路分组
              </span>
              <Select value={editGroup} onValueChange={setEditGroup}>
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
              {getModelResolutionFor(selectedApp, editGroup)
                .isNonChatOnlyGroup && (
                <p className="m-0 rounded-control border border-warning/40 bg-warning-soft/60 px-2.5 py-1.5 text-[11.5px] text-warning-text">
                  该分组仅含生图/工具模型，不适用于对话编程客户端，仅适合通过
                  API 直接调用。
                </p>
              )}
            </label>

            <div className="flex items-center justify-between rounded-control border border-border bg-muted/50 px-3 py-2">
              <span className="text-body font-medium text-fg-1">启用状态</span>
              <Switch checked={editActive} onCheckedChange={setEditActive} />
            </div>

            <div className="flex items-center justify-between rounded-control border border-border bg-muted/50 px-3 py-2">
              <div>
                <div className="text-body font-medium text-fg-1">不限额度</div>
                <div className="text-[11.5px] text-fg-3">
                  关闭后可设置 1:1 人民币额度上限
                </div>
              </div>
              <Switch
                checked={editUnlimited}
                onCheckedChange={setEditUnlimited}
              />
            </div>

            {!editUnlimited && (
              <label className="block space-y-1.5">
                <span className="text-caption font-medium text-fg-1">
                  额度上限（人民币 ¥）
                </span>
                <Input
                  type="number"
                  min="0.01"
                  step="any"
                  value={editBudgetCny}
                  onChange={(e) => setEditBudgetCny(e.target.value)}
                />
              </label>
            )}

            <label className="block space-y-1.5">
              <span className="text-caption font-medium text-fg-1">
                重置有效天数（留空保持原有效期）
              </span>
              <Input
                type="number"
                min="1"
                step="1"
                value={editExpiresDays}
                onChange={(e) => setEditExpiresDays(e.target.value)}
                placeholder="例如：30（留空不改）"
              />
            </label>

            <div className="space-y-2 rounded-control border border-border p-3">
              <div className="flex items-center justify-between">
                <div>
                  <div className="text-[13px] font-medium text-fg-1">
                    模型白名单限制
                  </div>
                  <div className="text-[11px] text-fg-3">
                    仅允许该密钥调用指定的模型 ID（逗号或换行分隔）
                  </div>
                </div>
                <Switch
                  checked={editModelLimitsEnabled}
                  onCheckedChange={setEditModelLimitsEnabled}
                />
              </div>
              {editModelLimitsEnabled && (
                <Input
                  value={editModelLimitsText}
                  onChange={(e) => setEditModelLimitsText(e.target.value)}
                  placeholder="例如：claude-sonnet-5-5, gpt-6.2-astra"
                  className="font-mono text-[12px]"
                />
              )}
            </div>

            <DialogFooter className="px-0">
              <Button
                type="button"
                variant="neutral"
                disabled={
                  updateTokenMutation.isPending ||
                  updateModelLimitsMutation.isPending
                }
                onClick={() => setEditTarget(null)}
              >
                取消
              </Button>
              <Button
                type="submit"
                variant="solid"
                disabled={
                  updateTokenMutation.isPending ||
                  updateModelLimitsMutation.isPending
                }
              >
                {(updateTokenMutation.isPending ||
                  updateModelLimitsMutation.isPending) && (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                )}
                保存修改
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
                    {sortedTokens.length > 0
                      ? "当前暂无含本地明文的已启用 API 密钥"
                      : "当前暂无可用的已启用 API 密钥"}
                  </div>
                  <div className="text-fg-2">
                    {sortedTokens.length > 0
                      ? "服务端哈希存储的密钥需先在主列表「补录本地明文」或「轮换生成新密钥」，也可直接新建管家托管密钥。"
                      : "请先创建一把分组密钥，或检查账户密钥是否已启用。"}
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
              const batchNonChatOnly = Boolean(
                batchResolution?.isNonChatOnlyGroup,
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
                              : batchNonChatOnly
                                ? "仅生图/工具 · 将跳过"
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
                          batchNonChatOnly ? (
                            "该分组仅含生图/工具模型，不适用于对话编程客户端，请切换右侧密钥（否则批量写入时将跳过）"
                          ) : batchLimitsConflict ? (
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
