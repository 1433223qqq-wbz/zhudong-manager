import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { toast } from "@/lib/toast";
import { invoke } from "@tauri-apps/api/core";
import { useQueryClient } from "@tanstack/react-query";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { EnvConflict } from "@/types/env";
import type { SubscriptionQuota } from "@/types/subscription";
import {
  invalidateAgyLoginCaches,
  invalidateClaudeOfficialLoginCaches,
  invalidateGrokCliLoginCaches,
} from "@/lib/query/subscription";
import { useSettingsQuery } from "@/lib/query/settings";
import { proxyKeys } from "@/lib/query/proxy";
import { providersApi } from "@/lib/api/providers";
import type { AppId, ProviderSwitchEvent } from "@/lib/api";
import {
  ENV_CHECK_APPS,
  checkAllEnvConflicts,
  checkEnvConflicts,
} from "@/lib/api/env";
import { useCopilotVscodeSyncNotifications } from "@/hooks/useCopilotVscodeSyncStatus";
import { useUsageCacheBridge } from "@/hooks/useUsageCacheBridge";
import {
  useTrayNavigation,
  type TrayNavigation,
} from "@/hooks/useTrayNavigation";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import {
  CODEX_UNIFY_MIGRATION_FINISHED_EVENT,
  showCodexUnifyMigrationFinished,
  type CodexUnifyMigrationFinished,
} from "@/utils/codexHistorySplitHint";
import { setZoom, stepZoom } from "@/lib/interfacePrefs";
import { isLinux, isWindows } from "@/lib/platform";
import { WindowControlsContext } from "@/components/shell/AppPageHeader";
import { WindowControls } from "@/components/shell/WindowControls";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import {
  checkToolUpdatesInBackground,
  useToolUpdatesAvailable,
} from "@/components/apps/useToolManagement";
import { EnvWarningBanner } from "@/components/env/EnvWarningBanner";
import { DeepLinkImportDialog } from "@/components/DeepLinkImportDialog";
import { refreshAdditiveLiveState } from "@/lib/query/additiveLiveState";
import { ExpertShell } from "@/components/expert/ExpertShell";
import {
  ZhudongShell,
  type ZhudongPage,
} from "@/components/zhudong/ZhudongShell";
import {
  ZHUDONG_SHELL_STORAGE_KEY,
  type ZhudongShellMode,
} from "@/config/zhudongCatalog";

interface SyncStatusUpdatedPayload {
  source?: string;
  status?: string;
  error?: string;
}

const FLAGSHIP_APP_SET = new Set<AppId>([
  "claude",
  "codex",
  "claude-desktop",
  "opencode",
  "openclaw",
  "dsh",
  "workbuddy",
  "gemini",
  "kimi",
  "hermes",
  "pi",
  "omp",
]);

function resolveInitialShellMode(): ZhudongShellMode {
  try {
    const saved = localStorage.getItem(ZHUDONG_SHELL_STORAGE_KEY);
    if (saved === "zhudong" || saved === "expert") {
      return saved;
    }
  } catch {
    // ignore storage access issues
  }
  const datasetShell =
    typeof document !== "undefined"
      ? document.documentElement.dataset.shell
      : undefined;
  if (datasetShell === "zhudong" || datasetShell === "expert") {
    return datasetShell;
  }
  // Upstream integration tests render <App /> directly without src/main.tsx
  if (import.meta.env.MODE === "test") {
    return "expert";
  }
  return "zhudong";
}

function App() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  const [shellMode, setShellMode] = useState<ZhudongShellMode>(
    resolveInitialShellMode,
  );
  const shellModeRef = useRef(shellMode);
  shellModeRef.current = shellMode;

  useLayoutEffect(() => {
    document.documentElement.dataset.shell = shellMode;
  }, [shellMode]);

  const [expertInitialApp, setExpertInitialApp] = useState<AppId | undefined>(
    undefined,
  );
  const [expertTrayNav, setExpertTrayNav] = useState<{
    payload: TrayNavigation;
    nonce: number;
  } | null>(null);
  const [expertOpenSettingsSignal, setExpertOpenSettingsSignal] = useState(0);
  const [zhudongNavRequest, setZhudongNavRequest] = useState<{
    page?: ZhudongPage;
    app?: AppId;
    nonce: number;
  } | null>(null);

  const navNonceRef = useRef(0);
  const nextNavNonce = useCallback(() => {
    navNonceRef.current += 1;
    return navNonceRef.current;
  }, []);

  const switchShellMode = useCallback(
    (next: ZhudongShellMode, options?: { app?: AppId }) => {
      try {
        localStorage.setItem(ZHUDONG_SHELL_STORAGE_KEY, next);
      } catch {
        // ignore storage access issues
      }
      document.documentElement.dataset.shell = next;
      setExpertTrayNav(null);
      setZhudongNavRequest(null);
      setExpertInitialApp(next === "expert" ? options?.app : undefined);
      setShellMode(next);
    },
    [],
  );

  const handleZhudongNavHandled = useCallback(() => {
    setZhudongNavRequest(null);
  }, []);

  const handleExpertTrayNavHandled = useCallback(() => {
    setExpertTrayNav(null);
  }, []);

  // ─── Shared Settings & Platform Window Controls ─────────────────────────

  const { data: settingsData } = useSettingsQuery();
  useCopilotVscodeSyncNotifications(settingsData?.copilotVscode);
  // Windows 一律去掉系统标题栏，用页头里的应用内窗口按钮；Linux 由设置决定
  const useAppWindowControls =
    isWindows() || (isLinux() && (settingsData?.useAppWindowControls ?? false));

  // 「启动时检查应用更新」（默认关）：打开了才在后台查一次
  const checkToolUpdatesOnStartup =
    settingsData?.checkToolUpdatesOnStartup ?? false;
  const toolUpdatesAvailable = useToolUpdatesAvailable();
  const startupToolCheckDoneRef = useRef(false);
  useEffect(() => {
    if (!checkToolUpdatesOnStartup || startupToolCheckDoneRef.current) return;
    startupToolCheckDoneRef.current = true;
    void checkToolUpdatesInBackground();
  }, [checkToolUpdatesOnStartup]);

  useUsageCacheBridge();

  // ─── Shared Global Tauri Event Listeners ────────────────────────────────

  useEffect(() => {
    let unsubscribe: (() => void) | undefined;
    let active = true;

    const setupListener = async () => {
      try {
        const off = await providersApi.onSwitched(
          async (event: ProviderSwitchEvent) => {
            await queryClient.invalidateQueries({
              queryKey: ["providers", event.appType],
            });
            await queryClient.invalidateQueries({
              queryKey: ["zhudong", "syncStatus"],
            });
            await refreshAdditiveLiveState(queryClient, event.appType);
            if (event.appType === "claude") {
              await invalidateClaudeOfficialLoginCaches(queryClient);
            }
            if (event.appType === "agy") {
              await invalidateAgyLoginCaches(queryClient, {
                awaitQuota: false,
              });
            }
            if (event.appType === "grokbuild") {
              await invalidateGrokCliLoginCaches(queryClient);
            }
            await queryClient.invalidateQueries({
              predicate: (query) =>
                query.queryKey[0] === "codex_oauth" &&
                query.queryKey[1] === "quota" &&
                (query.state.status === "error" ||
                  (query.state.data as SubscriptionQuota | undefined)
                    ?.success === false),
            });
          },
        );
        if (!active) {
          off();
          return;
        }
        unsubscribe = off;
      } catch (error) {
        console.error("[App] Failed to subscribe provider switch event", error);
      }
    };

    void setupListener();
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [queryClient]);

  useTauriEvent("universal-provider-synced", async () => {
    await queryClient.invalidateQueries({ queryKey: ["providers"] });
    await queryClient.invalidateQueries({
      queryKey: ["zhudong", "syncStatus"],
    });
    try {
      await providersApi.updateTrayMenu();
    } catch (error) {
      console.error("[App] Failed to update tray menu", error);
    }
  });

  useTauriEvent<CodexUnifyMigrationFinished>(
    CODEX_UNIFY_MIGRATION_FINISHED_EVENT,
    (payload) => showCodexUnifyMigrationFinished(payload, t),
  );

  useTauriEvent("profile-applied", async () => {
    await queryClient.invalidateQueries({ queryKey: ["profiles"] });
    await queryClient.invalidateQueries({ queryKey: ["mcp", "all"] });
    await queryClient.invalidateQueries({ queryKey: ["skills"] });
    await queryClient.invalidateQueries({
      queryKey: proxyKeys.takeoverStatus,
    });
    await queryClient.invalidateQueries({ queryKey: proxyKeys.status });
    await queryClient.invalidateQueries({
      queryKey: ["providers", "claude-desktop"],
    });
    await queryClient.invalidateQueries({
      queryKey: ["zhudong", "syncStatus"],
    });
  });

  useTauriEvent<SyncStatusUpdatedPayload | null | undefined>(
    "webdav-sync-status-updated",
    async (payload) => {
      const statusPayload = payload ?? {};
      await queryClient.invalidateQueries({ queryKey: ["settings"] });
      if (statusPayload.source !== "auto" || statusPayload.status !== "error") {
        return;
      }
      toast.error(
        t("settings.webdavSync.autoSyncFailedToast", {
          error: statusPayload.error || t("common.unknown"),
        }),
      );
    },
  );

  useTauriEvent<SyncStatusUpdatedPayload | null | undefined>(
    "s3-sync-status-updated",
    async (payload) => {
      const statusPayload = payload ?? {};
      await queryClient.invalidateQueries({ queryKey: ["settings"] });
      if (statusPayload.source !== "auto" || statusPayload.status !== "error") {
        return;
      }
      toast.error(
        t("settings.s3Sync.autoSyncFailedToast", {
          error: statusPayload.error || t("common.unknown"),
        }),
      );
    },
  );

  useTauriEvent<{ appType: string; providerName: string }>(
    "proxy-official-warning",
    (payload) => {
      toast.warning(
        t("notifications.proxyOfficialWarning", {
          name: payload.providerName,
          defaultValue: `当前供应商 ${payload.providerName} 是官方供应商，建议切换到第三方供应商后再使用代理接管`,
        }),
        { duration: 8000 },
      );
    },
  );

  useTauriEvent<{ appType: AppId; origin: string }>(
    "proxy-loopback-hijacked",
    (payload) => {
      const app = APP_DISPLAY_NAME[payload.appType] ?? payload.appType;
      toast.warning(
        t("notifications.proxyLoopbackHijacked", {
          app,
          origin: payload.origin,
        }),
        { duration: 15000 },
      );
    },
  );

  // ─── Window Decorations & Linux Edge Resize ─────────────────────────────

  useEffect(() => {
    if (!settingsData) return;

    const syncWindowDecorations = async () => {
      try {
        await getCurrentWindow().setDecorations(!useAppWindowControls);
      } catch (error) {
        console.error("[App] Failed to update window decorations", error);
      }
    };

    void syncWindowDecorations();
  }, [useAppWindowControls, settingsData]);

  useEffect(() => {
    if (!isLinux() || !useAppWindowControls) return;

    const win = getCurrentWindow();
    let active = true;
    let revision = 0;
    let canResize = false;
    let nativeScale = 1;
    const unlisteners: (() => void)[] = [];
    let cursor:
      | {
          target: HTMLElement | SVGElement;
          value: string;
          priority: string;
          applied: string;
        }
      | undefined;
    const restoreCursor = () => {
      if (
        cursor &&
        cursor.target.style.cursor === cursor.applied &&
        cursor.target.style.getPropertyPriority("cursor") === "important"
      ) {
        cursor.target.style.setProperty(
          "cursor",
          cursor.value,
          cursor.priority,
        );
      }
      cursor = undefined;
    };
    const refresh = async () => {
      const current = ++revision;
      canResize = false;
      restoreCursor();
      try {
        const [maximized, fullscreen, resizable, scale] = await Promise.all([
          win.isMaximized(),
          win.isFullscreen(),
          win.isResizable(),
          win.scaleFactor(),
        ]);
        if (active && current === revision) {
          canResize = resizable && !maximized && !fullscreen;
          nativeScale = scale;
        }
      } catch (error) {
        console.error("[App] Failed to read window resize state", error);
      }
    };
    const edgeCursor = ({ clientX: x, clientY: y }: MouseEvent) => {
      if (
        !canResize ||
        x < 0 ||
        y < 0 ||
        x >= window.innerWidth ||
        y >= window.innerHeight
      ) {
        return "";
      }
      const inset = (5 * nativeScale * nativeScale) / window.devicePixelRatio;
      const horizontal =
        x < inset ? -1 : x >= window.innerWidth - inset ? 1 : 0;
      const vertical = y < inset ? -1 : y >= window.innerHeight - inset ? 1 : 0;
      if (horizontal && vertical) {
        return horizontal === vertical ? "nwse-resize" : "nesw-resize";
      }
      return horizontal ? "ew-resize" : vertical ? "ns-resize" : "";
    };
    const onMouseMove = (event: MouseEvent) => {
      const value = edgeCursor(event);
      const target = event.target;
      if (
        !value ||
        !(target instanceof HTMLElement || target instanceof SVGElement)
      ) {
        restoreCursor();
        return;
      }
      if (cursor?.target !== target) {
        restoreCursor();
        cursor = {
          target,
          value: target.style.cursor,
          priority: target.style.getPropertyPriority("cursor"),
          applied: "",
        };
      }
      if (cursor.applied !== value) {
        cursor.applied = value;
        target.style.setProperty("cursor", value, "important");
      }
    };
    const onMouseDown = (event: MouseEvent) => {
      if (!(event.target instanceof Element)) return;
      const drag = event.target.getAttribute("data-tauri-drag-region");
      if (
        event.button === 0 &&
        drag !== null &&
        drag !== "false" &&
        edgeCursor(event)
      ) {
        event.stopPropagation();
      }
    };

    document.addEventListener("mousemove", onMouseMove, true);
    document.addEventListener("mousedown", onMouseDown, true);
    document.documentElement.addEventListener("mouseleave", restoreCursor);
    window.addEventListener("blur", restoreCursor);
    for (const listener of [
      win.onResized(refresh),
      win.onScaleChanged(refresh),
    ]) {
      void listener
        .then((unlisten) => {
          if (active) unlisteners.push(unlisten);
          else unlisten();
        })
        .catch((error) =>
          console.error("[App] Failed to listen for window resize", error),
        );
    }
    void refresh();
    return () => {
      active = false;
      unlisteners.forEach((unlisten) => unlisten());
      document.removeEventListener("mousemove", onMouseMove, true);
      document.removeEventListener("mousedown", onMouseDown, true);
      document.documentElement.removeEventListener("mouseleave", restoreCursor);
      window.removeEventListener("blur", restoreCursor);
      restoreCursor();
    };
  }, [useAppWindowControls]);

  // ─── Startup Checks (Env Conflicts & Migrations) ────────────────────────

  const [envConflicts, setEnvConflicts] = useState<EnvConflict[]>([]);
  const [showEnvBanner, setShowEnvBanner] = useState(false);

  useEffect(() => {
    const checkEnvOnStartup = async () => {
      try {
        const allConflicts = await checkAllEnvConflicts();
        const flatConflicts = Object.values(allConflicts).flat();

        if (flatConflicts.length > 0) {
          setEnvConflicts(flatConflicts);
          const dismissed = sessionStorage.getItem("env_banner_dismissed");
          if (!dismissed) {
            setShowEnvBanner(true);
          }
        }
      } catch (error) {
        console.error(
          "[App] Failed to check environment conflicts on startup:",
          error,
        );
      }
    };

    void checkEnvOnStartup();
  }, []);

  const prevExpertAppRef = useRef<AppId | null>(null);
  const handleExpertActiveAppChange = useCallback((app: AppId) => {
    if (prevExpertAppRef.current === null) {
      prevExpertAppRef.current = app;
      return;
    }
    if (prevExpertAppRef.current === app) return;
    prevExpertAppRef.current = app;

    const checkEnvOnSwitch = async () => {
      try {
        if (!(ENV_CHECK_APPS as readonly string[]).includes(app)) return;
        const conflicts = await checkEnvConflicts(app);
        if (conflicts.length > 0) {
          setEnvConflicts((prev) => {
            const existingKeys = new Set(
              prev.map((c) => `${c.varName}:${c.sourcePath}`),
            );
            const newConflicts = conflicts.filter(
              (c) => !existingKeys.has(`${c.varName}:${c.sourcePath}`),
            );
            return [...prev, ...newConflicts];
          });
          const dismissed = sessionStorage.getItem("env_banner_dismissed");
          if (!dismissed) {
            setShowEnvBanner(true);
          }
        }
      } catch (error) {
        console.error(
          "[App] Failed to check environment conflicts on app switch:",
          error,
        );
      }
    };

    void checkEnvOnSwitch();
  }, []);

  useEffect(() => {
    const checkMigration = async () => {
      try {
        const migrated = await invoke<boolean>("get_migration_result");
        if (migrated) {
          toast.success(
            t("migration.success", { defaultValue: "配置迁移成功" }),
            { closeButton: true },
          );
        }
      } catch (error) {
        console.error("[App] Failed to check migration result:", error);
      }
    };

    void checkMigration();
  }, [t]);

  useEffect(() => {
    const checkSkillsMigration = async () => {
      try {
        const result = await invoke<{ count: number; error?: string } | null>(
          "get_skills_migration_result",
        );
        if (result?.error) {
          toast.error(t("migration.skillsFailed"), {
            description: t("migration.skillsFailedDescription"),
            closeButton: true,
          });
          console.error("[App] Skills SSOT migration failed:", result.error);
          return;
        }
        if (result && result.count > 0) {
          toast.success(t("migration.skillsSuccess", { count: result.count }), {
            closeButton: true,
          });
          await queryClient.invalidateQueries({ queryKey: ["skills"] });
        }
      } catch (error) {
        console.error("[App] Failed to check skills migration result:", error);
      }
    };

    void checkSkillsMigration();
  }, [t, queryClient]);

  // ─── Tray Navigation & Global Zoom / Settings Hotkeys ───────────────────

  useTrayNavigation((navigation) => {
    if (shellModeRef.current === "expert") {
      setExpertTrayNav({ payload: navigation, nonce: nextNavNonce() });
      return;
    }

    if (navigation.section === "routing") {
      setZhudongNavRequest({ page: "routing", nonce: nextNavNonce() });
      return;
    }
    if (navigation.section) {
      setZhudongNavRequest({ page: "settings", nonce: nextNavNonce() });
      return;
    }
    if (
      navigation.app &&
      !navigation.intent &&
      FLAGSHIP_APP_SET.has(navigation.app)
    ) {
      setZhudongNavRequest({
        page: "my-apps",
        app: navigation.app,
        nonce: nextNavNonce(),
      });
      return;
    }
    // Complex tray intents (add / needsRoute / non-flagship app) open Expert Mode seamlessly
    switchShellMode("expert", { app: navigation.app });
    setExpertTrayNav({ payload: navigation, nonce: nextNavNonce() });
  });

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      const mod = event.metaKey || event.ctrlKey;
      if (mod && event.key === ",") {
        event.preventDefault();
        if (shellModeRef.current === "zhudong") {
          setZhudongNavRequest({ page: "settings", nonce: nextNavNonce() });
        } else {
          setExpertOpenSettingsSignal((n) => n + 1);
        }
        return;
      }
      if (mod && !event.altKey) {
        if (event.key === "=" || event.key === "+") {
          event.preventDefault();
          stepZoom(1);
          return;
        }
        if (event.key === "-") {
          event.preventDefault();
          stepZoom(-1);
          return;
        }
        if (event.key === "0") {
          event.preventDefault();
          setZoom(1);
          return;
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [nextNavNonce]);

  const envBanner =
    showEnvBanner && envConflicts.length > 0 ? (
      <EnvWarningBanner
        conflicts={envConflicts}
        onDismiss={() => {
          setShowEnvBanner(false);
          sessionStorage.setItem("env_banner_dismissed", "true");
        }}
        onDeleted={async () => {
          try {
            const allConflicts = await checkAllEnvConflicts();
            const flatConflicts = Object.values(allConflicts).flat();
            setEnvConflicts(flatConflicts);
            if (flatConflicts.length === 0) {
              setShowEnvBanner(false);
            }
          } catch (error) {
            console.error(
              "[App] Failed to re-check conflicts after deletion:",
              error,
            );
          }
        }}
      />
    ) : null;

  const appsUpdateAvailable = checkToolUpdatesOnStartup && toolUpdatesAvailable;

  return (
    <WindowControlsContext.Provider
      value={useAppWindowControls ? <WindowControls /> : null}
    >
      {shellMode === "zhudong" ? (
        <ZhudongShell
          onSwitchToExpert={(options) => switchShellMode("expert", options)}
          appsUpdateAvailable={appsUpdateAvailable}
          envBanner={envBanner}
          externalNavRequest={zhudongNavRequest}
          onExternalNavHandled={handleZhudongNavHandled}
        />
      ) : (
        <ExpertShell
          onReturnToZhudong={() => switchShellMode("zhudong")}
          appsUpdateAvailable={appsUpdateAvailable}
          envBanner={envBanner}
          onActiveAppChange={handleExpertActiveAppChange}
          trayNavigationRequest={expertTrayNav}
          onTrayNavHandled={handleExpertTrayNavHandled}
          openSettingsSignal={expertOpenSettingsSignal}
          initialAppOverride={expertInitialApp}
        />
      )}

      <DeepLinkImportDialog />
    </WindowControlsContext.Provider>
  );
}

export default App;
