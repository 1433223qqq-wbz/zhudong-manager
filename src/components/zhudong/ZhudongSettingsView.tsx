import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { getVersion } from "@tauri-apps/api/app";
import {
  Activity,
  CheckCircle2,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  Github,
  Globe,
  Info,
  KeyRound,
  Loader2,
  LogOut,
  MessageCircle,
  Monitor,
  Moon,
  Palette,
  PlayCircle,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  UserCheck,
  Wrench,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { providersApi } from "@/lib/api/providers";
import { settingsApi } from "@/lib/api/settings";
import { getAuthModeLabel } from "@/lib/api/zhudong";
import { useTheme } from "@/components/theme-provider";
import { useUpdate } from "@/contexts/UpdateContext";
import { useSettings, type SettingsFormState } from "@/hooks/useSettings";
import {
  useZhudongLogout,
  useZhudongSession,
  useZhudongSiteStatus,
} from "@/hooks/useZhudong";
import {
  buildZhudongSiteUrl,
  resolveZhudongExternalUrl,
  ZHUDONG_DOCS_URL,
  ZHUDONG_QQ_GROUP,
  ZHUDONG_SITE_HOST,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_SITE_PATHS,
} from "@/config/zhudongCatalog";
import { LANGUAGES, type Language } from "@/i18n/languages";
import { isLinux, isMac } from "@/lib/platform";
import {
  setDensity,
  setZoom,
  useInterfacePrefs,
  ZOOM_LEVELS,
  type Density,
  type ZoomLevel,
} from "@/lib/interfacePrefs";
import { copyText } from "@/lib/clipboard";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { TerminalSelect } from "@/components/settings/TerminalSettings";
import { GlobalProxySettings } from "@/components/settings/GlobalProxySettings";
import { BackupListSection } from "@/components/settings/BackupListSection";
import {
  SettingsBlock,
  SettingsBody,
  SettingsCard,
  SettingsRow,
  SettingsSwitchRow,
} from "@/components/settings/SettingsLayout";
import { SegmentedControl } from "@/components/ui/segmented-control";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { extractErrorMessage } from "@/utils/errorUtils";
import { ZhudongBrandLogo } from "./ZhudongBrandLogo";

interface ZhudongSettingsViewProps {
  onOpenApps: () => void;
  onOpenLogin: () => void;
  onOpenTutorial: () => void;
  onSwitchToExpert: () => void;
}

const DEFAULT_APP_VERSION = "0.2.2";
const UPSTREAM_GITHUB_URL = "https://github.com/farion1231/cc-switch";

let cachedZhudongVersion: string | null = null;

export function ZhudongSettingsView({
  onOpenApps,
  onOpenLogin,
  onOpenTutorial,
  onSwitchToExpert,
}: ZhudongSettingsViewProps) {
  const { t } = useTranslation();
  const { theme, setTheme } = useTheme();
  const { density, zoom } = useInterfacePrefs();
  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;
  const siteStatusQuery = useZhudongSiteStatus(
    session?.baseUrl || ZHUDONG_SITE_ORIGIN,
    true,
  );
  const logoutMutation = useZhudongLogout();

  const {
    settings,
    isLoading,
    isSaving,
    isPortable,
    updateSettings,
    autoSaveSettings,
  } = useSettings({
    loadDirectories: false,
    loadMetadata: true,
  });

  const {
    hasUpdate,
    updateInfo,
    checkUpdate,
    isChecking: isCheckingUpdate,
    autoUpdateSupported,
    autoUpdateDownloading,
    readyUpdate,
    refreshAutoUpdate,
    startAutoDownload,
    isInstallingUpdate,
    downloadPercent,
    installUpdateNow,
  } = useUpdate();

  const [appVersion, setAppVersion] = useState<string>(
    () => cachedZhudongVersion ?? DEFAULT_APP_VERSION,
  );

  const canSelfInstall = autoUpdateSupported && !isPortable;
  const isReadyForAvailableVersion = Boolean(
    updateInfo?.availableVersion &&
      readyUpdate?.version === updateInfo.availableVersion,
  );

  useEffect(() => {
    let active = true;
    void getVersion()
      .then((ver) => {
        if (ver && ver.trim()) {
          cachedZhudongVersion = ver.trim();
          if (active) setAppVersion(ver.trim());
        }
      })
      .catch(() => {
        // Fallback to DEFAULT_APP_VERSION in non-Tauri preview
      });
    return () => {
      active = false;
    };
  }, []);

  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const autoSaveSettingsRef = useRef(autoSaveSettings);
  autoSaveSettingsRef.current = autoSaveSettings;
  const saveQueueRef = useRef<Promise<unknown>>(Promise.resolve());
  const autoUpdateToggleSeqRef = useRef(0);

  const handleAutoSave = useCallback(
    (updates: Partial<SettingsFormState>): Promise<boolean> => {
      const run = async (): Promise<boolean> => {
        const current = settingsRef.current;
        if (!current) return false;
        const previous = Object.fromEntries(
          Object.keys(updates).map((k) => [
            k,
            current[k as keyof SettingsFormState],
          ]),
        ) as Partial<SettingsFormState>;
        updateSettings(updates);
        try {
          await autoSaveSettingsRef.current(updates);
          return true;
        } catch {
          updateSettings(previous);
          return false;
        }
      };
      const queued = saveQueueRef.current.then(run, run);
      saveQueueRef.current = queued;
      return queued;
    },
    [updateSettings],
  );

  const handleAutoUpdateToggle = useCallback(
    async (enabled: boolean) => {
      const seq = ++autoUpdateToggleSeqRef.current;
      const saved = await handleAutoSave({ autoUpdateEnabled: enabled });
      if (!saved || seq !== autoUpdateToggleSeqRef.current) return;
      await refreshAutoUpdate();
      if (seq !== autoUpdateToggleSeqRef.current) return;
      providersApi.updateTrayMenu().catch(() => undefined);
      if (enabled && seq === autoUpdateToggleSeqRef.current) {
        void startAutoDownload();
      }
    },
    [handleAutoSave, refreshAutoUpdate, startAutoDownload],
  );

  const handleOpenExternal = useCallback(async (url: string, label: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error(`打开${label}失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    }
  }, []);

  const handleCheckUpdate = useCallback(async () => {
    if (hasUpdate) {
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
        toast.error("安装更新失败", {
          description: extractErrorMessage(error) || undefined,
          closeButton: true,
        });
      }
      return;
    }

    if (isCheckingUpdate) return;
    try {
      const available = await checkUpdate();
      if (!available) {
        toast.success("当前已是最新版本", { closeButton: true });
      }
    } catch (error) {
      toast.error("检查更新失败", {
        description: extractErrorMessage(error) || undefined,
        closeButton: true,
      });
    }
  }, [
    canSelfInstall,
    checkUpdate,
    hasUpdate,
    installUpdateNow,
    isCheckingUpdate,
    isInstallingUpdate,
    isPortable,
    updateInfo?.availableVersion,
  ]);

  const handleLogout = async () => {
    try {
      await logoutMutation.mutateAsync();
      toast.success("已退出当前诛冬账户并清理凭据");
    } catch (error) {
      toast.error("退出登录失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const siteStatus = siteStatusQuery.data;
  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const activeHost = (() => {
    try {
      return new URL(activeBaseUrl).host || ZHUDONG_SITE_HOST;
    } catch {
      return ZHUDONG_SITE_HOST;
    }
  })();
  const docsUrl = resolveZhudongExternalUrl(
    siteStatus?.status?.publicSettings?.docUrl || siteStatus?.status?.docsLink,
    activeBaseUrl,
    ZHUDONG_DOCS_URL,
  );
  const qqGroup = siteStatus?.status?.qqGroup?.trim() || ZHUDONG_QQ_GROUP;
  const profileUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.profile,
  );
  const keysUrl = buildZhudongSiteUrl(activeBaseUrl, ZHUDONG_SITE_PATHS.keys);
  const monitorUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.monitor,
  );

  const authSummaryText = (() => {
    if (!session?.authenticated) {
      return `${activeBaseUrl} · 当前未登录`;
    }
    const modeLabel = getAuthModeLabel(session.authMode);
    if (session.authMode === "api_key") {
      return `${activeBaseUrl} · ${modeLabel} (${session.quickApiKeyMasked || "sk-..."})`;
    }
    const identity =
      session.user?.username || session.user?.email || "已登录账户";
    const extra =
      session.authMode === "personal_api_key"
        ? session.allowApiKeyWrite
          ? " · 已授权写密钥"
          : " · 只读"
        : "";
    return `${activeBaseUrl} · ${identity}（${modeLabel}${extra}）`;
  })();

  const gatewayStatusBadge = siteStatusQuery.isLoading ? (
    <span className="text-fg-3">检测网关中...</span>
  ) : siteStatus?.reachable === true ? (
    <span className="font-mono text-success-text">
      网关在线 · {siteStatus.latencyMs}ms
    </span>
  ) : siteStatus?.reachable === false ? (
    <span
      className="font-medium text-danger-text"
      title={siteStatus.error || undefined}
    >
      网关不可达
    </span>
  ) : null;

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <AppPageHeader
        icon={
          <SlidersHorizontal
            className="h-5 w-5 text-action-text"
            strokeWidth={1.7}
          />
        }
        title="外观与设置"
        subtitle="象牙美术馆主题 · 账户会话 · 系统偏好"
      />

      <div
        id="main-content"
        className="min-h-0 flex-1 overflow-y-auto scroll-stable"
      >
        <SettingsBody>
          {/* 1. Zhudong Appearance & Workspace */}
          <SettingsBlock title="诛冬AI管家 · 外观与账户">
            <SettingsCard>
              <SettingsRow
                label={
                  <span className="inline-flex items-center gap-1.5">
                    <Palette className="h-4 w-4 text-action-text" />
                    外观主题
                  </span>
                }
                description="象牙美术馆（亮色）与暗夜黑金（深色）自动适配全部内嵌工具面板"
                control={
                  <SegmentedControl
                    size="sm"
                    aria-label="外观主题切换"
                    value={theme}
                    onValueChange={setTheme}
                    items={[
                      { value: "light", label: "象牙亮色", icon: Sun },
                      { value: "dark", label: "暗夜黑金", icon: Moon },
                      { value: "system", label: "跟随系统", icon: Monitor },
                    ]}
                  />
                }
              />

              <SettingsRow
                label={t("settings.general.density")}
                description="调整按钮高度、列表间距与卡片留白"
                control={
                  <SegmentedControl<Density>
                    size="sm"
                    aria-label={t("settings.general.density")}
                    value={density}
                    onValueChange={setDensity}
                    items={[
                      {
                        value: "compact",
                        label: t("settings.general.densityCompact"),
                      },
                      {
                        value: "comfortable",
                        label: t("settings.general.densityComfortable"),
                      },
                    ]}
                  />
                }
              />

              <SettingsRow
                label={t("settings.general.zoom")}
                description={t("settings.general.zoomHelp", {
                  shortcut: isMac() ? "⌘" : "Ctrl",
                })}
                control={
                  <SegmentedControl<`${ZoomLevel}`>
                    size="sm"
                    aria-label={t("settings.general.zoom")}
                    value={`${zoom}`}
                    onValueChange={(value) =>
                      setZoom(Number(value) as ZoomLevel)
                    }
                    items={ZOOM_LEVELS.map((level) => ({
                      value: `${level}` as const,
                      label: `${Math.round(level * 100)}%`,
                    }))}
                  />
                }
              />

              {settings && (
                <SettingsRow
                  label={t("settings.language")}
                  control={
                    <Select
                      value={settings.language}
                      disabled={isSaving}
                      onValueChange={(value) =>
                        void handleAutoSave({ language: value as Language })
                      }
                    >
                      <SelectTrigger
                        className="w-[160px]"
                        aria-label={t("settings.language")}
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {LANGUAGES.map((language) => (
                          <SelectItem key={language.id} value={language.id}>
                            {t(language.labelKey)}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  }
                />
              )}

              <SettingsRow
                label={
                  <span className="inline-flex items-center gap-1.5">
                    <UserCheck className="h-4 w-4 text-action-text" />
                    诛冬API 账户与站点连接
                  </span>
                }
                description={
                  <span className="inline-flex flex-wrap items-center gap-1.5">
                    <span>{authSummaryText}</span>
                    {gatewayStatusBadge && (
                      <>
                        <span>·</span>
                        {gatewayStatusBadge}
                      </>
                    )}
                  </span>
                }
                control={
                  <div className="flex items-center gap-2">
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={onOpenLogin}
                    >
                      {session?.authenticated ? "切换账号 / 模式" : "登录账户"}
                    </Button>
                    {session?.authenticated && (
                      <Button
                        type="button"
                        variant="quiet"
                        size="compact"
                        disabled={logoutMutation.isPending}
                        onClick={() => void handleLogout()}
                        className="text-danger-text hover:bg-danger-soft"
                      >
                        {logoutMutation.isPending ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <LogOut className="h-3.5 w-3.5" />
                        )}
                        退出
                      </Button>
                    )}
                  </div>
                }
              />

              <SettingsRow
                label={
                  <span className="inline-flex items-center gap-1.5">
                    <Wrench className="h-4 w-4 text-action-text" />
                    专家模式（完整 CC Switch 工作台）
                  </span>
                }
                description="需要自定义非诛冬供应商、编辑底层 JSON/TOML、管理提示词与全部 19 款应用时可随时切入"
                control={
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    onClick={onSwitchToExpert}
                  >
                    切换专家模式
                  </Button>
                }
              />

              <SettingsRow
                label="AI 客户端安装与版本管理"
                description="一键下载官方桌面客户端安装包，并支持重启打开与版本管理"
                control={
                  <Button
                    type="button"
                    variant="quiet"
                    size="compact"
                    onClick={onOpenApps}
                  >
                    前往客户端安装中心
                    <ChevronRight className="h-3.5 w-3.5" />
                  </Button>
                }
              />
            </SettingsCard>
          </SettingsBlock>

          {/* 2. Desktop Preferences, Proxy & Backups */}
          {isLoading ? (
            <div className="flex items-center justify-center gap-2 py-8 text-caption text-fg-2">
              <Loader2 className="h-4 w-4 animate-spin text-action-text" />
              正在加载系统偏好...
            </div>
          ) : !settings ? (
            <SettingsBlock title="系统偏好与桌面引擎">
              <SettingsCard>
                <SettingsRow
                  label="桌面运行时未连接"
                  description="窗口托盘行为、全局出站代理与本地配置自动备份依赖 Tauri 桌面运行时；请通过桌面安装包或 `pnpm tauri dev` 启动以管理完整系统设置。"
                  control={null}
                />
              </SettingsCard>
            </SettingsBlock>
          ) : (
            <>
              <SettingsBlock title="窗口、托盘与终端">
                <SettingsCard>
                  <SettingsSwitchRow
                    label={t("settings.general.checkToolUpdates")}
                    help={{
                      title: t("settings.general.checkToolUpdates"),
                      body: t("settings.general.checkToolUpdatesHelp"),
                    }}
                    checked={settings.checkToolUpdatesOnStartup ?? false}
                    disabled={isSaving}
                    onCheckedChange={(value) =>
                      void handleAutoSave({ checkToolUpdatesOnStartup: value })
                    }
                  />
                  <SettingsSwitchRow
                    label={t("settings.launchOnStartup")}
                    checked={!!settings.launchOnStartup}
                    disabled={isSaving}
                    onCheckedChange={(value) =>
                      void handleAutoSave({ launchOnStartup: value })
                    }
                  />
                  {settings.launchOnStartup && (
                    <SettingsSwitchRow
                      label={t("settings.silentStartup")}
                      help={{
                        title: t("settings.silentStartup"),
                        body: t("settings.silentStartupDescription"),
                      }}
                      checked={!!settings.silentStartup}
                      disabled={isSaving}
                      onCheckedChange={(value) =>
                        void handleAutoSave({ silentStartup: value })
                      }
                    />
                  )}
                  <SettingsSwitchRow
                    label={t("settings.minimizeToTray")}
                    help={{
                      title: t("settings.minimizeToTray"),
                      body: t("settings.general.minimizeToTrayHelp"),
                    }}
                    checked={settings.minimizeToTrayOnClose}
                    disabled={isSaving}
                    onCheckedChange={(value) =>
                      void handleAutoSave({ minimizeToTrayOnClose: value })
                    }
                  />
                  {!isLinux() && (
                    <SettingsRow
                      label={t("settings.general.trayStyle")}
                      help={{
                        title: t("settings.general.trayStyle"),
                        body: t("settings.general.trayStyleHelp"),
                      }}
                      control={
                        <SegmentedControl
                          size="sm"
                          aria-label={t("settings.general.trayStyle")}
                          value={settings.nativeTrayMenu ? "menu" : "panel"}
                          onValueChange={(value) =>
                            void handleAutoSave({
                              nativeTrayMenu: value === "menu",
                            })
                          }
                          items={[
                            {
                              value: "panel",
                              label: t("settings.general.trayStylePanel"),
                              disabled: isSaving,
                            },
                            {
                              value: "menu",
                              label: t("settings.general.trayStyleMenu"),
                              disabled: isSaving,
                            },
                          ]}
                        />
                      }
                    />
                  )}
                  {isLinux() && (
                    <SettingsSwitchRow
                      label={t("settings.useAppWindowControls")}
                      help={{
                        title: t("settings.useAppWindowControls"),
                        body: t("settings.useAppWindowControlsDescription"),
                      }}
                      checked={!!settings.useAppWindowControls}
                      disabled={isSaving}
                      onCheckedChange={(value) =>
                        void handleAutoSave({ useAppWindowControls: value })
                      }
                    />
                  )}
                  <SettingsRow
                    label={t("settings.terminal.title")}
                    help={{
                      title: t("settings.terminal.title"),
                      body: t("settings.general.terminalHelp"),
                    }}
                    control={
                      <TerminalSelect
                        className="h-8 w-[160px]"
                        value={settings.preferredTerminal}
                        onChange={(terminal) =>
                          void handleAutoSave({ preferredTerminal: terminal })
                        }
                      />
                    }
                  />
                </SettingsCard>
              </SettingsBlock>

              <SettingsBlock title="全局出站代理">
                <div className="rounded-panel border border-border bg-surface p-5">
                  <GlobalProxySettings />
                </div>
              </SettingsBlock>

              <SettingsBlock title="本地配置自动备份">
                <div className="rounded-panel border border-border bg-surface p-5">
                  <BackupListSection
                    backupIntervalHours={settings.backupIntervalHours}
                    backupRetainCount={settings.backupRetainCount}
                    backupMaxTotalMb={settings.backupMaxTotalMb}
                    onSettingsChange={(updates) => void handleAutoSave(updates)}
                  />
                </div>
              </SettingsBlock>
            </>
          )}

          {/* 3. Dedicated Zhudong About Card */}
          <SettingsBlock title="关于诛冬AI管家">
            <div className="zd-card divide-y divide-border overflow-hidden rounded-panel">
              <div className="flex flex-wrap items-center gap-4 px-5 py-4">
                <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-[var(--zd-brand-border)] bg-action-soft">
                  <ZhudongBrandLogo size={26} showWordmark={false} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-title text-fg-1">诛冬AI管家</span>
                    <span className="rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold zd-amber-pill">
                      v{appVersion}
                    </span>
                    {isPortable && (
                      <Badge
                        variant="secondary"
                        className="gap-1 px-1.5 py-0 text-badge"
                      >
                        <Info className="h-3 w-3" />
                        便携模式
                      </Badge>
                    )}
                  </div>
                  <p className="m-0 mt-0.5 text-caption text-fg-2">
                    诛冬API（Sub2API）官方桌面客户端 · 一键接入 12+ AI
                    编程工具与跨协议本地反代引擎
                  </p>
                </div>
                <Button
                  type="button"
                  variant={hasUpdate ? "solid" : "neutral"}
                  size="regular"
                  disabled={isCheckingUpdate || isInstallingUpdate}
                  onClick={() => void handleCheckUpdate()}
                >
                  {isInstallingUpdate ? (
                    <>
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      {downloadPercent !== null
                        ? downloadPercent >= 100
                          ? "正在安装并重启..."
                          : `下载中 ${downloadPercent}%...`
                        : isReadyForAvailableVersion
                          ? "正在安装并重启..."
                          : "正在准备更新..."}
                    </>
                  ) : hasUpdate ? (
                    <>
                      <Download className="h-3.5 w-3.5" />
                      {!canSelfInstall
                        ? `下载新版 v${updateInfo?.availableVersion ?? ""}`
                        : isReadyForAvailableVersion
                          ? `立即重启更新至 v${updateInfo?.availableVersion ?? ""}`
                          : `立即直接更新至 v${updateInfo?.availableVersion ?? ""}`}
                    </>
                  ) : isCheckingUpdate ? (
                    <>
                      <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                      检查中...
                    </>
                  ) : (
                    <>
                      <RefreshCw className="h-3.5 w-3.5" />
                      检查更新
                    </>
                  )}
                </Button>
              </div>

              {hasUpdate && updateInfo && (
                <div className="space-y-1 px-5 py-3.5 text-body">
                  <p className="m-0 font-medium text-fg-1">
                    发现新版本 v{updateInfo.availableVersion}
                  </p>
                  {updateInfo.notes && (
                    <p className="m-0 line-clamp-3 text-caption text-fg-2">
                      {updateInfo.notes}
                    </p>
                  )}
                  {settings?.autoUpdateEnabled &&
                    autoUpdateSupported &&
                    !isPortable && (
                      <>
                        {readyUpdate?.version ===
                        updateInfo.availableVersion ? (
                          <p className="m-0 flex items-center gap-1.5 text-caption text-success-text">
                            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                            更新包已就绪，点击上方按钮即可安装并重启
                          </p>
                        ) : autoUpdateDownloading ? (
                          <p className="m-0 flex items-center gap-1.5 text-caption text-fg-2">
                            <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
                            正在后台下载更新包...
                          </p>
                        ) : null}
                      </>
                    )}
                </div>
              )}

              {settings && (
                <SettingsRow
                  className="px-5 py-3.5"
                  label="自动检查并后台下载更新"
                  description={
                    autoUpdateSupported
                      ? "发现新版本时自动静默下载，下次重启即可完成更新"
                      : "当前安装方式不支持应用内自动更新，可手动前往官网下载新版"
                  }
                  control={
                    <Switch
                      checked={
                        Boolean(settings.autoUpdateEnabled) &&
                        autoUpdateSupported
                      }
                      disabled={!autoUpdateSupported || isSaving}
                      onCheckedChange={(value) =>
                        void handleAutoUpdateToggle(value)
                      }
                      aria-label="自动检查并后台下载更新"
                    />
                  }
                />
              )}

              <div className="flex flex-wrap items-center gap-2 px-5 py-3.5">
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={onOpenTutorial}
                >
                  <PlayCircle className="h-3.5 w-3.5 text-action-text" />3
                  分钟客户上手视频教程
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() =>
                    void handleOpenExternal(activeBaseUrl, "诛冬官网")
                  }
                >
                  <Globe className="h-3.5 w-3.5 text-action-text" />
                  诛冬官网 ({activeHost})
                  <ExternalLink className="h-3 w-3 opacity-70" />
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() =>
                    void handleOpenExternal(profileUrl, "个人安全设置")
                  }
                >
                  <ShieldCheck className="h-3.5 w-3.5 text-action-text" />
                  个人安全与 uak_
                  <ExternalLink className="h-3 w-3 opacity-70" />
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() =>
                    void handleOpenExternal(keysUrl, "官网密钥管理")
                  }
                >
                  <KeyRound className="h-3.5 w-3.5 text-action-text" />
                  密钥管理
                  <ExternalLink className="h-3 w-3 opacity-70" />
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() =>
                    void handleOpenExternal(monitorUrl, "渠道监控大盘")
                  }
                >
                  <Activity className="h-3.5 w-3.5 text-action-text" />
                  渠道监控
                  <ExternalLink className="h-3 w-3 opacity-70" />
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() =>
                    void handleOpenExternal(docsUrl, "官方接入文档")
                  }
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                  官方接入文档
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  size="compact"
                  onClick={() => {
                    void copyText(qqGroup)
                      .then(() =>
                        toast.success(`已复制官方 QQ 群号：${qqGroup}`),
                      )
                      .catch(() => toast.info(`官方 QQ 交流群：${qqGroup}`));
                  }}
                >
                  <MessageCircle className="h-3.5 w-3.5 text-action-text" />
                  官方 QQ 群 {qqGroup}
                  <Copy className="h-3 w-3 opacity-70" />
                </Button>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 bg-muted/40 px-5 py-3 text-caption text-fg-2">
                <span>
                  开源鸣谢：底层本地路由、配置管理与专家引擎基于{" "}
                  <strong className="font-mono font-medium text-fg-1">
                    farion1231/cc-switch
                  </strong>
                  （MIT License）构建
                </span>
                <button
                  type="button"
                  onClick={() =>
                    void handleOpenExternal(UPSTREAM_GITHUB_URL, "开源项目页面")
                  }
                  className="inline-flex items-center gap-1 font-medium text-action-text hover:underline"
                >
                  <Github className="h-3.5 w-3.5" />
                  查看开源项目
                </button>
              </div>
            </div>
          </SettingsBlock>
        </SettingsBody>
      </div>
    </div>
  );
}
