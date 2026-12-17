import {
  lazy,
  Suspense,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ComponentType,
  type ReactNode,
} from "react";
import {
  AlertTriangle,
  BarChart3,
  Download,
  ExternalLink,
  Gauge,
  LayoutGrid,
  Loader2,
  LogIn,
  Moon,
  RefreshCw,
  Route,
  Server,
  SlidersHorizontal,
  Sparkles,
  Sun,
  Wallet,
  Wrench,
  X,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { settingsApi } from "@/lib/api/settings";
import type { AppId } from "@/lib/api/types";
import {
  formatCny,
  getSessionBalanceCny,
  type ZhudongDesktopInstallerAppId,
} from "@/lib/api/zhudong";
import {
  buildZhudongSiteUrl,
  ZHUDONG_APP_MAP,
  ZHUDONG_SITE_PATHS,
  type ZhudongManagedAppId,
} from "@/config/zhudongCatalog";
import { useUpdate } from "@/contexts/UpdateContext";
import { getCurrentVersion } from "@/lib/updater";
import {
  useZhudongAutoSync,
  useZhudongDesktopClients,
  useZhudongDesktopInstaller,
  useZhudongEvents,
  useZhudongQuickKeyBilling,
  useZhudongRefreshProfile,
  useZhudongRestartAndOpenApp,
  useZhudongSession,
} from "@/hooks/useZhudong";
import { useTheme } from "@/components/theme-provider";
import { SkillsIcon } from "@/components/BrandIcons";
import { AutoUpdatePrompt } from "@/components/AutoUpdatePrompt";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { WindowControlsContext } from "@/components/shell/AppPageHeader";
import { discardUnsavedChanges, hasUnsavedChanges } from "@/lib/unsavedChanges";
import { DRAG_REGION_ATTR, DRAG_REGION_STYLE, isMac } from "@/lib/platform";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";
import { ZhudongBrandLogo } from "./ZhudongBrandLogo";
import { ZhudongLoginGate, type ZhudongLoginTab } from "./ZhudongLoginGate";
import { ZhudongTutorialModal } from "./ZhudongTutorialModal";
import { MyAiAppsView } from "./MyAiAppsView";
import { WalletAndBillingView } from "./WalletAndBillingView";
import { UsageCenterView } from "./UsageCenterView";
import { ModelsAndSpeedView } from "./ModelsAndSpeedView";
import { LocalRoutingView } from "./LocalRoutingView";
import { ZhudongSettingsView } from "./ZhudongSettingsView";

const loadAppsPage = () =>
  import("@/components/apps/AppsPage").then((m) => ({ default: m.AppsPage }));
const loadMcpPanel = () => import("@/components/mcp/UnifiedMcpPanel");
const loadSkillsPanel = () => import("@/components/skills/UnifiedSkillsPanel");

const AppsPage = lazy(loadAppsPage);
const UnifiedMcpPanel = lazy(loadMcpPanel);
const UnifiedSkillsPanel = lazy(loadSkillsPanel);

function prefetchZhudongPage(target: ZhudongPage) {
  if (target === "tools") {
    void loadAppsPage().catch(() => undefined);
  } else if (target === "mcp") {
    void loadMcpPanel().catch(() => undefined);
  } else if (target === "skills") {
    void loadSkillsPanel().catch(() => undefined);
  }
}

export type ZhudongPage =
  | "my-apps"
  | "tools"
  | "wallet"
  | "usage"
  | "models"
  | "routing"
  | "mcp"
  | "skills"
  | "settings";

const PAGE_STORAGE_KEY = "zhudong-last-page";
const LOGIN_GATE_DISMISSED_KEY = "zhudong-login-gate-dismissed";

const VALID_PAGES: readonly ZhudongPage[] = [
  "my-apps",
  "tools",
  "wallet",
  "usage",
  "models",
  "routing",
  "mcp",
  "skills",
  "settings",
];

function readInitialPage(): ZhudongPage {
  try {
    const saved = localStorage.getItem(PAGE_STORAGE_KEY) as ZhudongPage | null;
    if (saved && VALID_PAGES.includes(saved)) return saved;
  } catch {
    // ignore storage failures
  }
  return "my-apps";
}

function PageFallback() {
  return (
    <div className="flex flex-1 items-center justify-center gap-2 text-caption text-fg-2">
      <Loader2 className="h-4 w-4 animate-spin text-action-text" />
      <span>正在加载工作台模块...</span>
    </div>
  );
}

const DESKTOP_INSTALLER_LABELS = {
  pageTitle: "客户端安装中心",
  pageSubtitle: "下载官方桌面安装包，安装时可自选位置并自动创建桌面快捷方式",
  desktopSectionTitle: "官方桌面客户端（推荐）",
  desktopSectionHint:
    "点击「下载官方安装包」自动下载并弹出安装向导；安装完成后可直接一键「重启并打开」",
  featuredBadge: "推荐主推",
  installedBadge: "已安装",
  notInstalledBadge: "未安装",
  detectingBadge: "检测中...",
  restartAndOpen: "重启并打开",
  restartingAndOpening: "正在启动...",
  preparing: "准备中...",
  downloading: "下载中...",
  downloadInstaller: "下载官方安装包",
  redownloadInstaller: "重下安装包",
  desktopInstaller: "下载桌面安装包",
  downloadingOfficialPrefix: "正在下载官方安装包...",
  toggleMoreToolsShow: "展开更多开发者工具（终端命令版）",
  toggleMoreToolsHide: "收起开发者工具（终端命令版）",
  moreToolsHint: "普通用户只需安装上方桌面客户端，无需关注下方命令行工具",
  desktopClientsRefreshed: "已刷新桌面客户端安装状态（当前尚未安装命令行工具）",
  workbuddyDesc: "腾讯官方桌面端 AI 办公与代码助手，支持多模型自由切换",
  dshCardName: "DeepSeek 官方桌面端",
  dshDesc: "DeepSeek 官方原版桌面客户端，开箱即用支持诛冬低倍率线路",
  dshDesktopDesc:
    "开源插件化 DSH 桌面增强版（DSH NEXT），自带插件市场、多 Profile 与恢复模式，国内高速直连下载",
  codexDesc:
    "OpenAI 官方桌面端（内置 Codex 编程工作台），安装后自动读取诛冬配置",
  kimiDesc:
    "月之暗面官方 Kimi Code 桌面端，国内高速直连下载，支持 kimi-k3 长上下文",
  opencodeDesc: "开源多协议桌面端 AI 编程助手，支持 Anthropic 与 OpenAI 双通道",
  claudeDesktopDesc: "Anthropic 官方桌面协作工作台，支持 MCP 扩展与本地路由",
  dshHint:
    "支持下载 DeepSeek 官方桌面图形安装包（可自选安装位置并创建桌面快捷方式）",
  dshTooltip: "下载并启动 DeepSeek 官方桌面安装向导",
  dshDesktopTooltip:
    "下载并启动 DSH Desktop（DSH NEXT）官方图形安装向导（国内魔搭 CDN 高速直连，可自选安装位置）",
  codexHint:
    "支持下载 OpenAI 官方 Codex 桌面客户端安装包（图形化向导一键安装，无需命令行）",
  codexTooltip:
    "下载并启动 OpenAI 官方 Codex 桌面客户端安装向导（Windows 为官方 MSIX，macOS 为 DMG）",
  kimiHint:
    "支持下载 Kimi Code 官方桌面图形安装包（国内高速直连，可自选安装位置）",
  kimiTooltip:
    "下载并启动 Kimi Code 官方桌面安装向导（可自选安装位置并创建桌面快捷方式）",
  opencodeHint:
    "支持下载 OpenCode 桌面端官方图形安装包（可自选安装位置并创建桌面快捷方式）",
  opencodeTooltip: "下载并启动 OpenCode 桌面端官方图形安装向导",
  workbuddyTooltip:
    "下载并启动 WorkBuddy 官方图形安装向导（可自选安装位置并创建桌面快捷方式）",
  claudeDesktopTooltip:
    "下载并启动 Claude Desktop 官方图形安装向导（可自选安装位置并创建桌面快捷方式）",
} as const;

function ZhudongAppsPageWithInstallers({
  onCheckClientUpdate,
}: {
  onCheckClientUpdate?: () => Promise<boolean>;
}) {
  const desktopInstaller = useZhudongDesktopInstaller(true);
  const desktopClientsQuery = useZhudongDesktopClients(true);
  const restartAndOpenMutation = useZhudongRestartAndOpenApp();
  const [openingApp, setOpeningApp] = useState<string | null>(null);

  const handleRestartAndOpen = useCallback(
    async (app: ZhudongDesktopInstallerAppId) => {
      if (openingApp) return;
      setOpeningApp(app);
      try {
        const res = await restartAndOpenMutation.mutateAsync(app);
        toast.success(res.message || "已启动桌面客户端");
      } catch (error) {
        toast.error("打开桌面客户端失败", {
          description: extractErrorMessage(error) || undefined,
        });
      } finally {
        setOpeningApp(null);
      }
    },
    [openingApp, restartAndOpenMutation],
  );

  const handleRefreshDesktopClients = useCallback(async () => {
    const res = await desktopClientsQuery.refetch();
    return res.data;
  }, [desktopClientsQuery]);

  return (
    <AppsPage
      onCheckClientUpdate={onCheckClientUpdate}
      enableDesktopInstallers
      desktopInstaller={{
        ...desktopInstaller,
        desktopClients: desktopClientsQuery.data,
        isDetectingDesktopClients: desktopClientsQuery.isPending,
        openingApp,
        onRestartAndOpen: handleRestartAndOpen,
        onRefreshDesktopClients: handleRefreshDesktopClients,
        labels: DESKTOP_INSTALLER_LABELS,
      }}
    />
  );
}

interface ZhudongShellProps {
  onSwitchToExpert: (options?: { app?: AppId }) => void;
  appsUpdateAvailable?: boolean;
  envBanner?: ReactNode;
  externalNavRequest?: {
    page?: ZhudongPage;
    app?: ZhudongManagedAppId;
    nonce: number;
  } | null;
  onExternalNavHandled?: () => void;
}

type NavIcon = ComponentType<{
  className?: string;
  strokeWidth?: number | string;
}>;

const NAV_ITEMS: readonly {
  id: ZhudongPage;
  label: string;
  icon: NavIcon;
}[] = [
  { id: "my-apps", label: "我的 AI 应用", icon: Sparkles },
  { id: "tools", label: "客户端安装中心", icon: LayoutGrid },
  { id: "wallet", label: "充值与订阅", icon: Wallet },
  { id: "usage", label: "用量中心", icon: BarChart3 },
  { id: "models", label: "模型广场与测速", icon: Gauge },
  { id: "routing", label: "本地路由", icon: Route },
  { id: "mcp", label: "MCP 管理", icon: Server },
  { id: "skills", label: "Skill 仓库", icon: SkillsIcon },
  { id: "settings", label: "外观与设置", icon: SlidersHorizontal },
];

export function ZhudongShell({
  onSwitchToExpert,
  appsUpdateAvailable = false,
  envBanner,
  externalNavRequest,
  onExternalNavHandled,
}: ZhudongShellProps) {
  const { theme, setTheme } = useTheme();
  const {
    hasUpdate,
    updateInfo,
    isChecking,
    checkUpdate,
    readyUpdate,
    autoUpdateSupported,
    isInstallingUpdate,
    downloadPercent,
    installUpdateNow,
  } = useUpdate();
  const windowControls = useContext(WindowControlsContext);
  const dragRegionAttr = windowControls
    ? { "data-tauri-drag-region": true }
    : DRAG_REGION_ATTR;

  const [page, setPage] = useState<ZhudongPage>(readInitialPage);
  const [focusRequest, setFocusRequest] = useState<{
    app: ZhudongManagedAppId;
    nonce: number;
  } | null>(null);
  const [loginOpen, setLoginOpen] = useState(false);
  const [loginInitialTab, setLoginInitialTab] =
    useState<ZhudongLoginTab>("password");
  const [tutorialOpen, setTutorialOpen] = useState(false);
  const [firstCheckDone, setFirstCheckDone] = useState(false);
  const [navBlocked, setNavBlocked] = useState(false);
  const [pendingLeave, setPendingLeave] = useState<(() => void) | null>(null);
  const [isPortable, setIsPortable] = useState(false);
  const [currentVersion, setCurrentVersion] = useState("");
  const [legacyPatBannerDismissed, setLegacyPatBannerDismissed] =
    useState(false);

  const openLoginModal = useCallback(
    (initialTab: ZhudongLoginTab = "password") => {
      setLoginInitialTab(initialTab);
      setLoginOpen(true);
    },
    [],
  );

  useEffect(() => {
    if (page !== "mcp" && page !== "skills") {
      setNavBlocked(false);
    }
  }, [page]);

  // Gently warm up lazy workspace panels while idle so tab switching is instant
  useEffect(() => {
    const warmUp = () => {
      prefetchZhudongPage("tools");
      prefetchZhudongPage("mcp");
      prefetchZhudongPage("skills");
    };
    const win = window as Window & {
      requestIdleCallback?: (
        cb: () => void,
        opts?: { timeout: number },
      ) => number;
      cancelIdleCallback?: (id: number) => void;
    };
    if (typeof win.requestIdleCallback === "function") {
      const idleId = win.requestIdleCallback(warmUp, { timeout: 2200 });
      return () => win.cancelIdleCallback?.(idleId);
    }
    const timer = window.setTimeout(warmUp, 1600);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    let active = true;
    settingsApi
      .isPortable()
      .then((portable) => {
        if (active) setIsPortable(Boolean(portable));
      })
      .catch(() => {
        if (active) setIsPortable(false);
      });
    getCurrentVersion()
      .then((ver) => {
        if (active && ver) setCurrentVersion(ver);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const handleCheckAppUpdate = useCallback(async () => {
    if (isChecking) return;
    try {
      const available = await checkUpdate();
      if (available) {
        toast.info("发现诛冬AI管家新版本，点击左侧按钮即可一键更新", {
          closeButton: true,
        });
      } else {
        toast.success(
          currentVersion
            ? `当前已是最新版本 v${currentVersion}`
            : "当前已是最新版本",
          { closeButton: true },
        );
      }
    } catch (error) {
      toast.error("检查更新失败", {
        description: extractErrorMessage(error) || undefined,
        closeButton: true,
      });
    }
  }, [checkUpdate, currentVersion, isChecking]);

  const canSelfInstall = autoUpdateSupported && !isPortable;
  const isReadyForAvailableVersion = Boolean(
    updateInfo?.availableVersion &&
      readyUpdate?.version === updateInfo.availableVersion,
  );

  const handleDirectUpdate = useCallback(async () => {
    if (isInstallingUpdate) return;
    if (!canSelfInstall) {
      try {
        if (isPortable) {
          await settingsApi.openPortableUpdateDownload(
            updateInfo?.availableVersion ?? "",
          );
        } else {
          await settingsApi.checkUpdates();
        }
      } catch (error) {
        toast.error(
          isPortable ? "打开便携版下载链接失败" : "打开新版下载页面失败",
          {
            description: extractErrorMessage(error) || undefined,
            closeButton: true,
          },
        );
      }
      return;
    }

    try {
      const installed = await installUpdateNow();
      if (!installed) {
        toast.success("当前已是最新版本", { closeButton: true });
      }
    } catch (error) {
      toast.error("一键更新失败", {
        description: extractErrorMessage(error) || undefined,
        closeButton: true,
      });
    }
  }, [
    canSelfInstall,
    installUpdateNow,
    isInstallingUpdate,
    isPortable,
    updateInfo?.availableVersion,
  ]);

  const handleOpenExternalSitePath = useCallback(
    async (baseUrl: string | null | undefined, path: string, label: string) => {
      try {
        await settingsApi.openExternal(buildZhudongSiteUrl(baseUrl, path));
      } catch (error) {
        toast.error(`打开${label}失败`, {
          description: extractErrorMessage(error) || undefined,
        });
      }
    },
    [],
  );

  const lastHandledNonceRef = useRef<number | null>(null);
  const localFocusNonceRef = useRef(0);
  const onExternalNavHandledRef = useRef(onExternalNavHandled);
  onExternalNavHandledRef.current = onExternalNavHandled;

  const confirmLeave = useCallback((proceed: () => void) => {
    if (!hasUnsavedChanges()) return false;
    setPendingLeave(() => proceed);
    return true;
  }, []);

  useZhudongEvents();
  const sessionQuery = useZhudongSession();
  const refreshProfileMutation = useZhudongRefreshProfile();

  const session = sessionQuery.data;
  useZhudongAutoSync(session);

  // Reset per-session dismissal when switching out of legacy PAT mode
  useEffect(() => {
    if (!session?.legacyPatDeprecated) {
      setLegacyPatBannerDismissed(false);
    }
  }, [session?.legacyPatDeprecated]);

  const isApiKeyMode =
    Boolean(session?.authenticated) && session?.authMode === "api_key";
  const quickKeyBillingQuery = useZhudongQuickKeyBilling(isApiKeyMode);
  const quickKeyBilling = isApiKeyMode ? quickKeyBillingQuery.data : undefined;
  const quickAccountKey = quickKeyBilling?.accountKey ?? null;
  const quickKeyUnusable =
    isApiKeyMode &&
    !quickKeyBillingQuery.isLoading &&
    ((Boolean(quickKeyBilling) &&
      quickKeyBilling?.valid === false &&
      !quickKeyBilling.networkError) ||
      quickAccountKey?.isUsable === false);
  const quickKeyBillingOffline =
    isApiKeyMode &&
    !quickKeyBillingQuery.isLoading &&
    !quickKeyUnusable &&
    (quickKeyBillingQuery.isError ||
      !quickKeyBilling ||
      Boolean(quickKeyBilling.networkError));
  const quickKeyUnlimited = Boolean(
    quickKeyBilling?.unlimitedQuota ||
      (quickAccountKey && !quickAccountKey.quotaLimited) ||
      (quickKeyBilling?.billingAvailable &&
        quickKeyBilling.hardLimitUsd >= 100_000_000),
  );
  const quickKeyRemainingCny =
    quickAccountKey && quickAccountKey.quotaLimited
      ? quickAccountKey.quotaRemainingCny
      : quickKeyBilling?.remainingUsd;

  const balanceCny = getSessionBalanceCny(session);
  const sidebarBalanceText =
    balanceCny !== null
      ? formatCny(balanceCny, 2)
      : isApiKeyMode
        ? quickKeyBillingQuery.isLoading
          ? "检测中..."
          : quickKeyUnusable
            ? quickAccountKey?.unusableCause === "expired" ||
              quickKeyBilling?.errorReason === "API_KEY_EXPIRED"
              ? "密钥已过期"
              : quickAccountKey?.unusableCause === "quota_exhausted" ||
                  quickKeyBilling?.httpStatus === 402
                ? "额度已耗尽"
                : "密钥不可用"
            : quickKeyBillingOffline
              ? "离线/待探测"
              : quickKeyUnlimited
                ? "无限额度"
                : quickKeyBilling?.billingAvailable === false &&
                    !quickAccountKey
                  ? "待联网检测"
                  : typeof quickKeyRemainingCny === "number"
                    ? formatCny(quickKeyRemainingCny, 2)
                    : "离线/待探测"
        : "—";
  const sidebarBalanceTitle =
    quickKeyUnusable ||
    quickKeyBillingOffline ||
    (quickKeyBilling?.billingAvailable === false && !quickAccountKey)
      ? quickKeyBilling?.message || "暂未获取到密钥实时额度，点击右上角刷新重试"
      : undefined;

  useEffect(() => {
    try {
      localStorage.setItem(PAGE_STORAGE_KEY, page);
    } catch {
      // ignore
    }
  }, [page]);

  // Honor external navigation (Cmd+, / tray click) at most once per nonce
  useEffect(() => {
    if (!externalNavRequest) return;
    if (lastHandledNonceRef.current === externalNavRequest.nonce) return;
    if (navBlocked) {
      lastHandledNonceRef.current = externalNavRequest.nonce;
      onExternalNavHandledRef.current?.();
      toast.info("当前有进行中的安装或同步任务，请稍候切换页面");
      return;
    }
    lastHandledNonceRef.current = externalNavRequest.nonce;
    const req = externalNavRequest;
    const applyNav = () => {
      if (req.app) {
        setFocusRequest({ app: req.app, nonce: req.nonce });
      }
      if (req.page) {
        setPage(req.page);
      }
    };
    onExternalNavHandledRef.current?.();
    if (!confirmLeave(applyNav)) {
      applyNav();
    }
  }, [externalNavRequest, navBlocked, confirmLeave]);

  // First-launch gentle login gate (can be skipped forever)
  useEffect(() => {
    if (firstCheckDone || sessionQuery.isLoading) return;
    setFirstCheckDone(true);
    if (!session?.authenticated) {
      try {
        if (localStorage.getItem(LOGIN_GATE_DISMISSED_KEY) !== "1") {
          openLoginModal("password");
        }
      } catch {
        openLoginModal("password");
      }
    }
  }, [
    firstCheckDone,
    openLoginModal,
    sessionQuery.isLoading,
    session?.authenticated,
  ]);

  const [systemDark, setSystemDark] = useState(() =>
    typeof window !== "undefined"
      ? Boolean(window.matchMedia?.("(prefers-color-scheme: dark)").matches)
      : false,
  );

  useEffect(() => {
    if (
      theme !== "system" ||
      typeof window === "undefined" ||
      !window.matchMedia
    ) {
      return;
    }
    const mediaQuery = window.matchMedia("(prefers-color-scheme: dark)");
    setSystemDark(mediaQuery.matches);
    const onChange = (event: MediaQueryListEvent) =>
      setSystemDark(event.matches);
    mediaQuery.addEventListener("change", onChange);
    return () => mediaQuery.removeEventListener("change", onChange);
  }, [theme]);

  const isDarkEffective =
    theme === "dark" || (theme === "system" && systemDark);

  const handleToggleTheme = () => {
    setTheme(isDarkEffective ? "light" : "dark");
  };

  const handleRefreshProfile = async () => {
    try {
      await refreshProfileMutation.mutateAsync();
      toast.success("已刷新诛冬账户余额");
    } catch (error) {
      toast.error("刷新账户失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleNavigate = (target: ZhudongPage) => {
    if (navBlocked) {
      toast.info("当前有进行中的安装或同步任务，请稍候切换页面");
      return;
    }
    if (target === page) return;
    if (confirmLeave(() => setPage(target))) return;
    setPage(target);
  };

  const handleSwitchToExpert = (options?: { app?: AppId }) => {
    if (navBlocked) {
      toast.info("当前有进行中的安装或同步任务，请稍候切换模式");
      return;
    }
    if (confirmLeave(() => onSwitchToExpert(options))) return;
    onSwitchToExpert(options);
  };

  const handleJumpToApp = (appId: ZhudongManagedAppId) => {
    if (!ZHUDONG_APP_MAP[appId]) {
      handleSwitchToExpert({ app: appId as AppId });
      return;
    }
    if (navBlocked) {
      toast.info("当前有进行中的安装或同步任务，请稍候切换页面");
      return;
    }
    const perform = () => {
      localFocusNonceRef.current -= 1;
      setFocusRequest({ app: appId, nonce: localFocusNonceRef.current });
      setPage("my-apps");
    };
    if (confirmLeave(perform)) return;
    perform();
  };

  const handleFocusHandled = useCallback(() => {
    setFocusRequest(null);
  }, []);

  const displayName =
    session?.user?.displayName ||
    session?.user?.username ||
    (session?.authMode === "api_key"
      ? quickAccountKey?.name || session.quickKeyLabel || "单 Key 极速模式"
      : "未登录账户");

  const avatarChar =
    session?.user?.username?.slice(0, 1).toUpperCase() ||
    (session?.authMode === "api_key" ? "K" : "冬");

  const authModeBadge = !session?.authenticated
    ? "点击登录"
    : session.authMode === "password_jwt"
      ? "账密会话"
      : session.authMode === "personal_api_key"
        ? session.allowApiKeyWrite
          ? "个人密钥 · 可写"
          : "个人密钥 · 只读"
        : session.authMode === "legacy_pat"
          ? "旧版令牌"
          : "API Key 极速";

  const showLegacyPatBanner =
    Boolean(session?.authenticated && session?.legacyPatDeprecated) &&
    !legacyPatBannerDismissed;

  return (
    <div className="flex h-screen overflow-hidden bg-app text-fg-1 selection:bg-primary/25">
      {/* Left Sidebar (224px) */}
      <aside
        aria-label="诛冬AI管家导航"
        className="flex h-full w-[224px] shrink-0 flex-col border-e border-border bg-sidebar"
      >
        {/* Top Drag Region + Brand Logo */}
        <div
          className={cn(
            "flex shrink-0 items-center px-4",
            isMac() ? "h-[68px] pt-6" : "h-[52px]",
          )}
          {...dragRegionAttr}
          style={DRAG_REGION_STYLE as React.CSSProperties}
        >
          <ZhudongBrandLogo
            size={26}
            subtitle="ZHUDONG"
            className="pointer-events-none"
          />
        </div>

        {/* Account & Balance Card */}
        <div className="px-3 pb-3">
          <div className="zd-card rounded-panel p-3 space-y-2.5">
            <div className="flex items-center gap-2.5">
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-action-soft text-[13px] font-bold text-action-text border border-[var(--zd-brand-border)]">
                {avatarChar}
              </div>
              <div className="min-w-0 flex-1">
                <div className="truncate text-[13px] font-semibold text-fg-1">
                  {displayName}
                </div>
                <div className="flex items-center gap-1.5 text-[11px] text-fg-3">
                  <span
                    className={cn(
                      "h-1.5 w-1.5 rounded-full",
                      !session?.authenticated
                        ? "bg-control-off"
                        : session.legacyPatDeprecated ||
                            session.authMode === "legacy_pat"
                          ? "bg-warning"
                          : "bg-success",
                    )}
                  />
                  {session?.authenticated ? (
                    <span className="truncate">{authModeBadge}</span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => openLoginModal("password")}
                      className="text-left font-medium text-action-text hover:underline"
                    >
                      {authModeBadge}
                    </button>
                  )}
                </div>
              </div>
              {session?.authenticated && (
                <button
                  type="button"
                  title="刷新余额"
                  aria-label="刷新账户余额"
                  disabled={refreshProfileMutation.isPending}
                  onClick={() => void handleRefreshProfile()}
                  className="flex h-7 w-7 shrink-0 items-center justify-center rounded-control text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1 disabled:opacity-50"
                >
                  <RefreshCw
                    className={cn(
                      "h-3.5 w-3.5",
                      refreshProfileMutation.isPending && "animate-spin",
                    )}
                  />
                </button>
              )}
            </div>

            {session?.authenticated ? (
              <div className="space-y-2 border-t border-border pt-2">
                <div className="flex items-baseline justify-between">
                  <div>
                    <div className="text-[10.5px] text-fg-3">
                      {isApiKeyMode ? "密钥额度" : "可用余额"}
                    </div>
                    <div
                      className={cn(
                        "font-mono text-[15px] font-bold tabular-nums",
                        quickKeyUnusable ? "text-danger-text" : "text-fg-1",
                      )}
                      title={sidebarBalanceTitle}
                    >
                      {sidebarBalanceText}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => openLoginModal("password")}
                    className="text-[11px] font-medium text-action-text hover:underline"
                  >
                    切换账号
                  </button>
                </div>

                {/* Quick Sub2API web console links */}
                <div className="grid grid-cols-4 gap-1 border-t border-border/70 pt-1.5 text-[10.5px]">
                  {(
                    [
                      {
                        label: "充值",
                        path: ZHUDONG_SITE_PATHS.purchase,
                        title: "打开官网充值与套餐页 (/purchase)",
                      },
                      {
                        label: "密钥",
                        path: ZHUDONG_SITE_PATHS.keys,
                        title: "打开官网密钥管理 (/keys)",
                      },
                      {
                        label: "监控",
                        path: ZHUDONG_SITE_PATHS.monitor,
                        title: "打开渠道健康监控 (/monitor)",
                      },
                      {
                        label: "安全",
                        path: ZHUDONG_SITE_PATHS.profile,
                        title: "打开个人安全与 uak_ 设置 (/profile)",
                      },
                    ] as const
                  ).map((link) => (
                    <button
                      key={link.path}
                      type="button"
                      title={link.title}
                      onClick={() =>
                        void handleOpenExternalSitePath(
                          session.baseUrl,
                          link.path,
                          link.label,
                        )
                      }
                      className="rounded px-1 py-0.5 text-center text-fg-2 transition-colors hover:bg-subtle hover:text-action-text"
                    >
                      {link.label}
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => openLoginModal("password")}
                className="flex w-full items-center justify-center gap-1.5 rounded-control bg-action px-2.5 py-1.5 text-[12px] font-semibold text-action-fg transition-colors hover:bg-action-hover"
              >
                <LogIn className="h-3.5 w-3.5" />
                登录 / 切换账号
              </button>
            )}
          </div>
        </div>

        {/* Navigation List */}
        <nav
          aria-label="功能导航"
          className="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-2.5 pb-2"
        >
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = page === item.id;
            const showDot =
              (item.id === "tools" && appsUpdateAvailable) ||
              (item.id === "settings" && hasUpdate);
            return (
              <button
                key={item.id}
                type="button"
                aria-current={active ? "page" : undefined}
                onMouseEnter={() => prefetchZhudongPage(item.id)}
                onFocus={() => prefetchZhudongPage(item.id)}
                onClick={() => handleNavigate(item.id)}
                className={cn(
                  "flex h-[31px] shrink-0 items-center gap-2.5 rounded-control px-2.5 text-start text-[13px] transition-[background-color,color,transform] duration-150 active:scale-[0.985]",
                  active
                    ? "zd-nav-active"
                    : "font-medium text-fg-2 hover:bg-subtle hover:text-fg-1",
                )}
              >
                <Icon
                  className={cn(
                    "h-[17px] w-[17px] shrink-0",
                    active ? "text-action-text" : "text-fg-2",
                  )}
                  strokeWidth={1.75}
                />
                <span className="min-w-0 flex-1 truncate">{item.label}</span>
                {showDot && (
                  <span
                    aria-label={
                      item.id === "settings" ? "有应用更新" : "有工具更新"
                    }
                    className="h-2 w-2 shrink-0 rounded-full bg-action"
                  />
                )}
              </button>
            );
          })}
        </nav>

        {/* Sidebar Footer: Direct Update + Theme Toggle + Switch to Expert Mode */}
        <div className="shrink-0 space-y-1.5 border-t border-border p-2.5">
          {hasUpdate && updateInfo ? (
            <button
              type="button"
              disabled={isInstallingUpdate}
              onClick={() => void handleDirectUpdate()}
              className="flex w-full items-start gap-2 rounded-control border border-[var(--zd-brand-border)] bg-action-soft px-2.5 py-2 text-left transition-colors hover:border-[var(--zd-brand)] disabled:cursor-wait disabled:opacity-80"
            >
              <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-action text-action-fg">
                {isInstallingUpdate ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <Download className="h-3 w-3" />
                )}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-[12px] font-semibold leading-snug text-action-text">
                  {isInstallingUpdate
                    ? downloadPercent !== null
                      ? downloadPercent >= 100
                        ? "正在安装并重启..."
                        : `下载更新 ${downloadPercent}%...`
                      : isReadyForAvailableVersion
                        ? "正在安装并重启..."
                        : "正在准备更新..."
                    : !canSelfInstall
                      ? `新版本 v${updateInfo.availableVersion} · 下载`
                      : isReadyForAvailableVersion
                        ? `点击立即重启更新 v${updateInfo.availableVersion}`
                        : `点击直接更新 v${updateInfo.availableVersion}`}
                </span>
                {!isInstallingUpdate && canSelfInstall && (
                  <span className="mt-0.5 block text-[10.5px] leading-tight text-fg-2">
                    {isReadyForAvailableVersion
                      ? "更新包已就绪，点击立即重启安装"
                      : "无需手动重装，点击自动更新"}
                  </span>
                )}
                {isInstallingUpdate && downloadPercent !== null && (
                  <span className="mt-1.5 block h-1 w-full overflow-hidden rounded-full bg-subtle">
                    <span
                      className="block h-full rounded-full bg-action transition-[width] duration-150"
                      style={{ width: `${downloadPercent}%` }}
                    />
                  </span>
                )}
              </span>
            </button>
          ) : (
            <button
              type="button"
              disabled={isChecking}
              onClick={() => void handleCheckAppUpdate()}
              className="flex w-full items-center justify-between rounded-control border border-border bg-surface px-2.5 py-1.5 text-[12px] font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1 disabled:cursor-wait disabled:opacity-70"
            >
              <span className="inline-flex items-center gap-1.5 font-mono text-[11.5px] text-fg-3">
                {currentVersion ? `v${currentVersion}` : "客户端"}
              </span>
              <span className="inline-flex items-center gap-1 text-[11.5px] font-medium text-action-text">
                <RefreshCw
                  className={cn("h-3 w-3", isChecking && "animate-spin")}
                />
                <span>{isChecking ? "检查中..." : "检查更新"}</span>
              </span>
            </button>
          )}

          <button
            type="button"
            onClick={handleToggleTheme}
            className="flex w-full items-center justify-between rounded-control border border-border bg-surface px-2.5 py-1.5 text-[12px] font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
          >
            <span className="inline-flex items-center gap-2">
              {isDarkEffective ? (
                <Moon className="h-3.5 w-3.5 text-action-text" />
              ) : (
                <Sun className="h-3.5 w-3.5 text-action-text" />
              )}
              <span>{isDarkEffective ? "暗夜黑金" : "亮色象牙"}</span>
            </span>
            <span className="text-[11px] text-fg-3">切换</span>
          </button>

          <button
            type="button"
            onClick={() => handleSwitchToExpert()}
            className="flex w-full items-center justify-center gap-1.5 rounded-control border border-[var(--zd-brand-border)] bg-primary/15 px-2.5 py-2 text-[12px] font-semibold text-action-text transition-colors hover:bg-action-soft"
          >
            <Wrench className="h-3.5 w-3.5" />
            <span>切换专家模式 (CC Switch)</span>
          </button>
        </div>
      </aside>

      {/* Main Content Area */}
      <main
        id="content-area"
        className="relative isolate flex min-w-0 flex-1 flex-col overflow-hidden bg-app"
      >
        {envBanner}

        {/* Legacy PAT Deprecation Upgrade Banner (dismissible per session) */}
        {showLegacyPatBanner && (
          <div
            role="status"
            className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-warning/35 bg-warning-soft/75 px-4 py-2 text-[12px] text-fg-1"
          >
            <div className="flex min-w-0 items-center gap-2">
              <AlertTriangle className="h-4 w-4 shrink-0 text-warning-text" />
              <span className="leading-snug">
                当前正使用旧版只读访问令牌，写操作已受限。请升级为原生账密登录或{" "}
                <span className="font-mono font-semibold">uak_</span>{" "}
                个人接口密钥以解锁完整功能。
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={() => openLoginModal("password")}
                className="rounded-control bg-action px-2.5 py-1 text-[11.5px] font-semibold text-action-fg transition-colors hover:bg-action-hover"
              >
                立即升级登录
              </button>
              <button
                type="button"
                onClick={() =>
                  void handleOpenExternalSitePath(
                    session?.baseUrl,
                    ZHUDONG_SITE_PATHS.profile,
                    "个人安全设置",
                  )
                }
                className="inline-flex items-center gap-1 rounded-control border border-border bg-surface px-2.5 py-1 text-[11.5px] font-medium text-fg-1 transition-colors hover:bg-subtle"
              >
                去生成 uak_
                <ExternalLink className="h-3 w-3 opacity-75" />
              </button>
              <button
                type="button"
                aria-label="本次会话隐藏旧版令牌提醒"
                onClick={() => setLegacyPatBannerDismissed(true)}
                className="flex h-6 w-6 items-center justify-center rounded text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        )}

        <div
          key={page}
          className="zd-page-enter flex min-h-0 min-w-0 flex-1 flex-col"
        >
          {page === "my-apps" && (
            <MyAiAppsView
              focusRequest={focusRequest}
              onFocusHandled={handleFocusHandled}
              onOpenLogin={() => openLoginModal("password")}
              onOpenTutorial={() => setTutorialOpen(true)}
              onNavigateWallet={() => handleNavigate("wallet")}
              onNavigateTools={() => handleNavigate("tools")}
            />
          )}
          {page === "tools" && (
            <Suspense fallback={<PageFallback />}>
              <ZhudongAppsPageWithInstallers
                onCheckClientUpdate={checkUpdate}
              />
            </Suspense>
          )}
          {page === "wallet" && (
            <WalletAndBillingView
              onOpenLogin={() => openLoginModal("password")}
            />
          )}
          {page === "usage" && (
            <UsageCenterView
              onOpenLogin={() => openLoginModal("password")}
              onOpenRouting={() => handleNavigate("routing")}
            />
          )}
          {page === "models" && (
            <ModelsAndSpeedView onJumpToApp={handleJumpToApp} />
          )}
          {page === "routing" && (
            <LocalRoutingView onOpenApp={handleJumpToApp} />
          )}
          {page === "mcp" && (
            <Suspense fallback={<PageFallback />}>
              <UnifiedMcpPanel onInteractionBlockedChange={setNavBlocked} />
            </Suspense>
          )}
          {page === "skills" && (
            <Suspense fallback={<PageFallback />}>
              <UnifiedSkillsPanel
                initialView="installed"
                onNavigationBlockedChange={setNavBlocked}
              />
            </Suspense>
          )}
          {page === "settings" && (
            <ZhudongSettingsView
              onOpenApps={() => handleNavigate("tools")}
              onOpenLogin={() => openLoginModal("password")}
              onOpenTutorial={() => setTutorialOpen(true)}
              onSwitchToExpert={() => handleSwitchToExpert()}
            />
          )}
        </div>
        <AutoUpdatePrompt />
      </main>

      <ConfirmDialog
        isOpen={pendingLeave !== null}
        title="离开当前页面？"
        message="当前页面存在尚未保存的更改，离开将会丢失未保存的内容。"
        confirmText="放弃更改并离开"
        cancelText="继续编辑"
        zIndex="top"
        onConfirm={() => {
          const proceed = pendingLeave;
          setPendingLeave(null);
          discardUnsavedChanges();
          proceed?.();
        }}
        onCancel={() => setPendingLeave(null)}
      />

      <ZhudongLoginGate
        open={loginOpen}
        onOpenChange={setLoginOpen}
        initialTab={loginInitialTab}
        isAuthenticated={Boolean(session?.authenticated)}
        onOpenTutorial={() => setTutorialOpen(true)}
        onAuthenticated={() => {
          try {
            localStorage.setItem(LOGIN_GATE_DISMISSED_KEY, "1");
          } catch {
            // ignore
          }
        }}
        onSkip={() => {
          try {
            localStorage.setItem(LOGIN_GATE_DISMISSED_KEY, "1");
          } catch {
            // ignore
          }
        }}
      />

      <ZhudongTutorialModal
        open={tutorialOpen}
        onOpenChange={setTutorialOpen}
      />
    </div>
  );
}
