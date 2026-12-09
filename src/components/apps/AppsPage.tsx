import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { useTranslation } from "react-i18next";
import { useQuery } from "@tanstack/react-query";
import {
  closestCenter,
  DndContext,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type DraggableAttributes,
  type DraggableSyntheticListeners,
  type DragEndEvent,
  type Modifier,
} from "@dnd-kit/core";
import {
  arrayMove,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  AlertTriangle,
  ArrowUpCircle,
  ChevronDown,
  Copy,
  Download,
  GripVertical,
  Info,
  LayoutGrid,
  Loader2,
  MoreHorizontal,
  RefreshCw,
  RotateCw,
  Trash2,
} from "lucide-react";
import { settingsApi, type AppId } from "@/lib/api";
import { providersApi } from "@/lib/api/providers";
import type {
  ZhudongDesktopClientsStatus,
  ZhudongDesktopInstallerAppId,
  ZhudongInstallerProgressPayload,
} from "@/lib/api/zhudong";
import { toast } from "@/lib/toast";
import { CLAUDE_DESKTOP_STATUS_QUERY_KEY } from "@/lib/query/queries";
import type { ToolInstallationOverview } from "@/lib/api/settings";
import type { VisibleApps } from "@/types";
import { DEFAULT_VISIBLE_APPS, orderAppIds } from "@/config/appConfig";
import { useSettings } from "@/hooks/useSettings";
import { qoderEdition, qoderToolId, type QoderEdition } from "@/config/qoder";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { isUpdateAvailable } from "@/lib/version";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { HelpTip } from "@/components/ui/help-tip";
import { HoverTip } from "@/components/ui/hover-tip";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import {
  APP_DISPLAY_NAME,
  AppGlyph,
  type AppGlyphBadge,
} from "@/components/shell/AppGlyph";
import { ToolUpgradeConfirmDialog } from "@/components/settings/ToolUpgradeConfirmDialog";
import { ToolInstallRow } from "@/components/settings/ToolInstallRow";
import { ToolErrorMessage } from "@/components/settings/ToolErrorMessage";
import { ToolUninstallConfirmDialog } from "./ToolUninstallConfirmDialog";
import { ManualUninstallDialog } from "./ManualUninstallDialog";
import {
  ENV_BADGE_CONFIG,
  installCommandsFor,
  isDesktopManagedTool,
  TOOL_APP_IDS,
  TOOL_NAMES,
  toolDisplayName,
  useToolManagement,
  WSL_SHELL_FLAG_OPTIONS,
  WSL_SHELL_OPTIONS,
  type ToolLifecycleAction,
  type ToolName,
} from "./useToolManagement";

/** 安装来源的显示名：只标认得出的，认不出（system）就不标，免得标错。 */
const SOURCE_LABEL: Record<string, string> = {
  homebrew: "Homebrew",
  nvm: "npm",
  volta: "npm",
  fnm: "npm",
  mise: "npm",
  bun: "bun",
  pnpm: "pnpm",
  scoop: "Scoop",
  pip: "pip",
  desktop: "OpenCode Desktop",
};

// WorkBuddy 是桌面应用、自己负责更新，这里和 Claude Desktop 一样只管侧栏显示
type Row =
  | { kind: "tool"; tool: ToolName }
  | { kind: "desktop" }
  | { kind: "workbuddy" }
  | { kind: "zcode" };

const ROW_BY_APP = Object.fromEntries([
  ["claude-desktop", { kind: "desktop" }],
  ["workbuddy", { kind: "workbuddy" }],
  ["zcode", { kind: "zcode" }],
  ...TOOL_NAMES.map((tool) => [TOOL_APP_IDS[tool], { kind: "tool", tool }]),
]) as Record<AppId, Row>;

type RowSection = {
  key: "all" | "installed" | "notInstalled";
  title: string;
  rows: Row[];
};

const rowKey = (row: Row): AppId =>
  row.kind === "desktop"
    ? "claude-desktop"
    : row.kind === "workbuddy"
      ? "workbuddy"
      : row.kind === "zcode"
        ? "zcode"
        : TOOL_APP_IDS[row.tool];

// 只上下拖，且停在本组的列表框里：列表框裁掉超出的部分，拖出去整行会看不见
const verticalDragModifiers: Modifier[] = [
  ({ transform, draggingNodeRect, containerNodeRect }) => {
    if (!draggingNodeRect || !containerNodeRect) return { ...transform, x: 0 };
    const minY = containerNodeRect.top - draggingNodeRect.top;
    const maxY = containerNodeRect.bottom - draggingNodeRect.bottom;
    return {
      ...transform,
      x: 0,
      y: Math.min(Math.max(transform.y, minY), maxY),
    };
  },
];

type DragHandle = {
  attributes: DraggableAttributes;
  listeners: DraggableSyntheticListeners;
  isDragging: boolean;
};

/** 可拖动的行把拖动把手交给里面的 `AppRow`（ToolRow 自己渲染 AppRow，不必逐层传参）。 */
const DragHandleContext = createContext<DragHandle | null>(null);

/** 本机有这个命令行应用：探到了版本、装了但跑不起来，或安装清单里有安装位置（和「卸载」出现的条件一致）。 */
function isToolPresent(
  info: { version?: string | null; installed_but_broken?: boolean } | undefined,
  report: ToolInstallationOverview | undefined,
): boolean {
  return Boolean(
    info?.version ||
      info?.installed_but_broken ||
      (report?.installs?.length ?? 0) > 0,
  );
}

// 表头和应用行共用列宽；操作列宽取各行按钮和表头量宽按钮的最大值，最后一列是行尾的「⋯」菜单。
const APP_ROW_GRID =
  "grid grid-cols-[minmax(0,1fr)_168px_var(--apps-actions-width,0px)_56px_28px] items-center gap-x-4";

function formatCheckedAt(timestamp: number, locale: string): string {
  const date = new Date(timestamp);
  const now = new Date();
  const time = date.toLocaleTimeString(locale, {
    hour: "2-digit",
    minute: "2-digit",
  });
  return date.toDateString() === now.toDateString()
    ? time
    : `${date.toLocaleDateString(locale, { month: "numeric", day: "numeric" })} ${time}`;
}

interface DesktopInstallerLabels {
  pageTitle?: string;
  pageSubtitle?: string;
  desktopSectionTitle: string;
  desktopSectionHint: string;
  featuredBadge: string;
  installedBadge: string;
  notInstalledBadge: string;
  detectingBadge: string;
  restartAndOpen: string;
  restartingAndOpening: string;
  preparing: string;
  downloading: string;
  downloadInstaller: string;
  redownloadInstaller: string;
  desktopInstaller: string;
  downloadingOfficialPrefix: string;
  toggleMoreToolsShow: string;
  toggleMoreToolsHide: string;
  moreToolsHint: string;
  desktopClientsRefreshed: string;
  workbuddyDesc: string;
  dshCardName: string;
  dshDesc: string;
  dshDesktopDesc: string;
  codexDesc: string;
  kimiDesc: string;
  opencodeDesc: string;
  claudeDesktopDesc: string;
  dshHint: string;
  dshTooltip: string;
  dshDesktopTooltip: string;
  codexHint: string;
  codexTooltip: string;
  kimiHint: string;
  kimiTooltip: string;
  opencodeHint: string;
  opencodeTooltip: string;
  workbuddyTooltip: string;
  claudeDesktopTooltip: string;
}

const DEFAULT_DESKTOP_INSTALLER_LABELS: DesktopInstallerLabels = {
  desktopSectionTitle: "Official Desktop Clients",
  desktopSectionHint:
    "Download official desktop installers and launch clients directly.",
  featuredBadge: "Recommended",
  installedBadge: "Installed",
  notInstalledBadge: "Not Installed",
  detectingBadge: "Detecting...",
  restartAndOpen: "Restart & Open",
  restartingAndOpening: "Launching...",
  preparing: "Preparing...",
  downloading: "Downloading...",
  downloadInstaller: "Download Installer",
  redownloadInstaller: "Re-download",
  desktopInstaller: "Desktop Installer",
  downloadingOfficialPrefix: "Downloading official installer...",
  toggleMoreToolsShow: "Show developer command-line tools",
  toggleMoreToolsHide: "Hide developer command-line tools",
  moreToolsHint: "Most users only need the desktop clients above.",
  desktopClientsRefreshed:
    "Refreshed desktop client status (no CLI tools installed)",
  workbuddyDesc: "WorkBuddy official desktop assistant",
  dshCardName: "DeepSeek",
  dshDesc: "DeepSeek official desktop client",
  dshDesktopDesc:
    "Open-source plugin-based DSH Desktop (DSH NEXT) with plugin market and profiles",
  codexDesc: "OpenAI official desktop app with built-in Codex workspace",
  kimiDesc: "Moonshot AI official Kimi Code desktop client",
  opencodeDesc: "OpenCode open-source desktop client",
  claudeDesktopDesc: "Claude official desktop workspace",
  dshHint: "Download the DeepSeek official desktop installer",
  dshTooltip: "Download and launch DeepSeek desktop installer",
  dshDesktopTooltip: "Download and launch DSH Desktop (DSH NEXT) installer",
  codexHint: "Download the OpenAI Codex official desktop installer",
  codexTooltip: "Download and launch OpenAI Codex desktop installer",
  kimiHint: "Download the Kimi Code official desktop installer",
  kimiTooltip: "Download and launch Kimi Code desktop installer",
  opencodeHint: "Download the OpenCode Desktop graphical installer",
  opencodeTooltip: "Download and launch OpenCode Desktop installer",
  workbuddyTooltip: "Download and launch WorkBuddy installer",
  claudeDesktopTooltip: "Download and launch Claude Desktop installer",
};

function renderDesktopInstallerProgress(
  progress: ZhudongInstallerProgressPayload | undefined,
  isBusy: boolean,
  displayName: string,
  labels: DesktopInstallerLabels,
) {
  const show =
    isBusy ||
    (progress && progress.stage !== "done" && progress.stage !== "error");
  if (!show) return null;
  const percent =
    typeof progress?.percent === "number" ? progress.percent : undefined;
  return (
    <div className="space-y-1.5 rounded-control border border-border bg-subtle px-3 py-2">
      <div className="flex items-center justify-between gap-2 text-caption">
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-action-text" />
          <span
            className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg-2"
            title={progress?.line}
          >
            {progress?.line ||
              `${displayName} ${labels.downloadingOfficialPrefix}`}
          </span>
        </div>
        {percent !== undefined ? (
          <span className="shrink-0 font-semibold tabular-nums text-action-text">
            {percent}%
          </span>
        ) : (
          <span className="shrink-0 text-fg-3">{labels.preparing}</span>
        )}
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/60">
        {percent !== undefined ? (
          <div
            className="h-full rounded-full bg-action transition-[width] duration-200"
            style={{ width: `${percent}%` }}
          />
        ) : (
          <div className="tool-progress-indeterminate h-full rounded-full bg-action opacity-85" />
        )}
      </div>
    </div>
  );
}

interface DesktopInstallerController {
  busyApps: ReadonlySet<string>;
  progressByApp: ReadonlyMap<string, ZhudongInstallerProgressPayload>;
  downloadAndLaunch: (
    app: ZhudongDesktopInstallerAppId,
    displayName?: string,
  ) => Promise<boolean>;
  desktopClients?: ZhudongDesktopClientsStatus;
  isDetectingDesktopClients?: boolean;
  openingApp?: string | null;
  onRestartAndOpen?: (app: ZhudongDesktopInstallerAppId) => Promise<void>;
  onRefreshDesktopClients?: () => Promise<ZhudongDesktopClientsStatus | void>;
  labels?: Partial<DesktopInstallerLabels>;
}

/**
 * 「应用」页（v7）：每个应用一行 = 安装状态 / 版本 + 安装 / 升级 + 在侧栏显示的开关 + 「⋯」菜单（卸载）。
 * 隐藏一个应用只影响界面（侧栏、MCP / Skills 的列、提示词和会话的下拉），配置照常同步。
 */
export function AppsPage({
  onCheckClientUpdate,
  enableDesktopInstallers = false,
  desktopInstaller,
}: {
  onCheckClientUpdate?: () => Promise<boolean>;
  enableDesktopInstallers?: boolean;
  desktopInstaller?: DesktopInstallerController;
} = {}) {
  const { t, i18n } = useTranslation();
  const { settings, updateSettings, autoSaveSettings } = useSettings({
    loadDirectories: false,
    loadMetadata: false,
  });
  // Qoder CLI 的国际版 / 国内版是同一个应用，这里只显示设置里选的那个版本
  const edition = qoderEdition(settings, i18n.language);
  const qoderTool = qoderToolId(edition);
  const tools = useToolManagement(qoderTool);
  const showDesktopInstallers = Boolean(
    enableDesktopInstallers && desktopInstaller,
  );
  const [savingEdition, setSavingEdition] = useState(false);
  const changeQoderEdition = async (next: QoderEdition) => {
    if (!settings || savingEdition || next === edition) return;
    const previous = settings.qoderEdition;
    setSavingEdition(true);
    updateSettings({ qoderEdition: next });
    try {
      await autoSaveSettings({ qoderEdition: next });
    } catch {
      updateSettings({ qoderEdition: previous });
    } finally {
      setSavingEdition(false);
    }
  };
  const qoderEditionSubRow = (
    <div className="ms-9 mt-2">
      <SegmentedControl
        size="sm"
        aria-label={t("qoder.edition")}
        className="w-[260px] max-w-full [&>button]:flex-1"
        value={edition}
        onValueChange={(next) => void changeQoderEdition(next)}
        items={(["global", "cn"] as const).map((value) => ({
          value,
          label: t(
            value === "cn" ? "qoder.chinaEdition" : "qoder.globalEdition",
          ),
          disabled:
            !settings ||
            savingEdition ||
            tools.busyTools.has("qoder") ||
            tools.busyTools.has("qodercn"),
        }))}
      />
    </div>
  );
  const tableRef = useRef<HTMLDivElement>(null);
  const [isCheckingUpdates, setIsCheckingUpdates] = useState(false);
  const checkingUpdatesRef = useRef(false);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);
  const {
    data: desktopStatus,
    isPending: isDesktopStatusPending,
    refetch: refetchDesktopStatus,
  } = useQuery({
    queryKey: CLAUDE_DESKTOP_STATUS_QUERY_KEY,
    queryFn: () => providersApi.getClaudeDesktopStatus(),
    staleTime: 30_000,
  });
  const {
    data: workbuddyStatus,
    isPending: isWorkbuddyStatusPending,
    refetch: refetchWorkbuddyStatus,
  } = useQuery({
    queryKey: ["config-status", "workbuddy"],
    queryFn: () => settingsApi.getConfigStatus("workbuddy"),
    staleTime: 30_000,
  });
  // ZCode 是桌面应用，自己负责更新；用配置目录在不在判断「装没装」
  const {
    data: zcodeStatus,
    isPending: isZcodeStatusPending,
    refetch: refetchZcodeStatus,
  } = useQuery({
    queryKey: ["config-status", "zcode"],
    queryFn: () => settingsApi.getConfigStatus("zcode"),
    staleTime: 30_000,
  });
  const {
    data: agyDesktopStatus,
    isPending: isAgyDesktopStatusPending,
    refetch: refetchAgyDesktopStatus,
  } = useQuery({
    queryKey: ["agy-desktop-status"],
    queryFn: () => settingsApi.getAgyDesktopStatus(),
    staleTime: 30_000,
  });

  // 按「已安装 / 未安装」分两组。Claude Desktop 没有命令可探，用后端按数据目录 / 应用包推断的结果。
  // 首次探测还没出结果时不分组，免得各行探完一个跳一个；之后重新检查时沿用上次结果，位置不动。
  const rowInstalled = (row: Row): boolean | null => {
    if (row.kind === "desktop") {
      if (showDesktopInstallers) {
        if (
          desktopInstaller?.desktopClients?.claudeDesktop ||
          desktopStatus?.installed
        ) {
          return true;
        }
        if (
          desktopInstaller?.isDetectingDesktopClients ||
          isDesktopStatusPending
        ) {
          return null;
        }
        return false;
      }
      return isDesktopStatusPending ? null : Boolean(desktopStatus?.installed);
    }
    // WorkBuddy 同样没有命令可探，按配置目录（~/.workbuddy）在不在判断；
    // 展示桌面安装卡片时与 desktopClients 检测结果保持一致。
    if (row.kind === "workbuddy") {
      if (showDesktopInstallers) {
        if (desktopInstaller?.isDetectingDesktopClients) {
          return null;
        }
        if (desktopInstaller?.desktopClients) {
          return Boolean(desktopInstaller.desktopClients.workbuddy);
        }
      }
      return isWorkbuddyStatusPending ? null : Boolean(workbuddyStatus?.exists);
    }
    if (row.kind === "zcode") {
      return isZcodeStatusPending ? null : Boolean(zcodeStatus?.exists);
    }
    const info = tools.toolVersionByName.get(row.tool);
    const report = tools.installReports?.[row.tool];
    // 安装清单（本机定位、不跑命令，比版本探测快得多）先定分组：有安装 → 已安装；
    // 清单为空 → 未安装（清单含登录 shell 解析到的默认入口，和版本探测看到的是同一处），
    // 版本探到「装了但跑不起来」时再归回已安装。跑在 WSL 里的工具本机清单说明不了什么，
    // 照旧等版本探测。
    let cliInstalled: boolean | null;
    if (report && !report.is_wsl) {
      cliInstalled = report.installs.length > 0 || isToolPresent(info, report);
    } else if (!info && tools.isLoadingTools) {
      // 清单未回（或 WSL）：首次探测还没出结果时先不分组
      cliInstalled = null;
    } else {
      cliInstalled = isToolPresent(info, report);
    }
    // Antigravity Desktop 挂在 Antigravity CLI 下方共用一行：只要任一端已安装就归入「已安装」
    if (row.tool === "agy") {
      if (cliInstalled === true) return true;
      if (isAgyDesktopStatusPending || cliInstalled === null) return null;
      return Boolean(agyDesktopStatus?.installed);
    }
    return cliInstalled;
  };
  // 两组共用一份顺序（拖动后写进设置，侧栏也按它排），每组只是按装没装过滤
  const appOrder = orderAppIds(settings?.appOrder);
  const orderedRows = appOrder.map(
    (app): Row =>
      app === "qoder" ? { kind: "tool", tool: qoderTool } : ROW_BY_APP[app],
  );
  const rowStates = orderedRows.map((row) => ({
    row,
    installed: rowInstalled(row),
  }));
  const sections: RowSection[] = rowStates.some((s) => s.installed === null)
    ? [{ key: "all", title: t("appsPage.columnApp"), rows: orderedRows }]
    : (
        [
          { key: "installed", installed: true },
          { key: "notInstalled", installed: false },
        ] as const
      )
        .map(({ key, installed }) => {
          const rows = rowStates
            .filter((s) => s.installed === installed)
            .map((s) => s.row);
          return {
            key,
            title: t(
              installed
                ? "appsPage.sectionInstalled"
                : "appsPage.sectionNotInstalled",
              { count: rows.length },
            ),
            rows,
          };
        })
        .filter((section) => section.rows.length > 0);
  // 行换组会重新挂载，操作列的量宽要跟着重新观察新节点
  const sectionLayoutKey = sections
    .map((section) => `${section.key}:${section.rows.map(rowKey).join(",")}`)
    .join("|");

  const [showMoreTools, setShowMoreTools] = useState(false);

  useLayoutEffect(() => {
    const table = tableRef.current;
    if (!table) return;
    const actions = Array.from(
      table.querySelectorAll<HTMLElement>("[data-tool-actions]"),
    );
    const updateActionWidth = () => {
      const width = Math.max(
        0,
        ...actions.map((action) => action.getBoundingClientRect().width),
      );
      table.style.setProperty("--apps-actions-width", `${width}px`);
    };
    updateActionWidth();
    // 按钮增减、文案或字体变化时同步整列，避免各行自行收缩后版本列错位。
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateActionWidth);
    actions.forEach((action) => observer.observe(action));
    return () => observer.disconnect();
  }, [sectionLayoutKey, showDesktopInstallers, showMoreTools]);

  const [showCommands, setShowCommands] = useState(false);
  const [showUninstallCommands, setShowUninstallCommands] = useState(false);
  const [pendingUninstall, setPendingUninstall] = useState<ToolName | null>(
    null,
  );
  const [expanded, setExpanded] = useState<Partial<Record<ToolName, boolean>>>(
    {},
  );
  // 「诊断安装冲突」（和升级后的自动补诊）有结果的行自动展开，否则点了诊断看起来没反应
  const diagnosedTools = Object.keys(tools.toolDiagnostics) as ToolName[];
  useEffect(() => {
    if (diagnosedTools.length === 0) return;
    setExpanded((prev) => {
      const next = { ...prev };
      for (const tool of diagnosedTools) next[tool] = true;
      return next;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tools.toolDiagnostics]);

  const visibleApps: VisibleApps = {
    ...DEFAULT_VISIBLE_APPS,
    ...settings?.visibleApps,
  };
  const visibleCount = Object.values(visibleApps).filter(Boolean).length;

  const setVisible = (app: AppId, visible: boolean) => {
    if (!settings) return;
    // 至少留一个应用在侧栏
    if (!visible && visibleCount <= 1) return;
    const next = { ...visibleApps, [app]: visible };
    const previous = settings.visibleApps;
    updateSettings({ visibleApps: next });
    void autoSaveSettings({ visibleApps: next }).catch(() =>
      updateSettings({ visibleApps: previous }),
    );
  };

  const visibilitySwitch = (app: AppId) => (
    <Switch
      size="sm"
      checked={visibleApps[app]}
      disabled={!settings || (visibleApps[app] && visibleCount <= 1)}
      onCheckedChange={(checked) => setVisible(app, checked)}
      aria-label={t("appsPage.showInSidebar", { name: APP_DISPLAY_NAME[app] })}
    />
  );

  const isChecking = tools.isLoadingTools || isCheckingUpdates;

  // 检查更新时各工具逐个进入加载，可升级列表会先清零再逐个回来；页头沿用检查前的数，
  // 检查完再一次性更新，免得「全部升级」闪没又出现、数字逐个跳。
  const settledUpdatableCount = useRef(0);
  if (!isChecking) {
    settledUpdatableCount.current = tools.updatableToolNames.length;
  }
  const updatableCount = isChecking
    ? settledUpdatableCount.current
    : tools.updatableToolNames.length;

  const lastChecked = tools.lastCheckedAt
    ? t("appsPage.lastChecked", {
        time: formatCheckedAt(tools.lastCheckedAt, i18n.language),
      })
    : t("appsPage.neverChecked");

  const dragSensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 8 } }),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );

  // 在整份顺序里移动：组内两行之间夹着的别组应用相对次序不变
  const handleDragEnd = ({ active, over }: DragEndEvent) => {
    if (!settings || !over || active.id === over.id) return;
    const oldIndex = appOrder.indexOf(active.id as AppId);
    const newIndex = appOrder.indexOf(over.id as AppId);
    if (oldIndex === -1 || newIndex === -1) return;
    const next = arrayMove(appOrder, oldIndex, newIndex);
    const previous = settings.appOrder;
    updateSettings({ appOrder: next });
    void autoSaveSettings({ appOrder: next }).catch(() =>
      updateSettings({ appOrder: previous }),
    );
  };

  const agyDesktopSubRow = (
    <div
      data-agy-desktop-subrow
      className={cn(
        APP_ROW_GRID,
        "mt-2.5 min-h-10 border-t border-border/60 pt-2.5",
      )}
    >
      <div className="flex min-w-0 items-center gap-4">
        <AppGlyph
          app="agy"
          size={20}
          badge="desktop"
          badgeClassName="bg-surface"
        />
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-1.5 text-strong text-fg-1">
            <span className="truncate">Antigravity Desktop</span>
          </div>
          {agyDesktopStatus?.installPath && (
            <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-caption text-fg-2">
              <span
                className="min-w-0 truncate font-mono"
                title={agyDesktopStatus.installPath}
              >
                {agyDesktopStatus.installPath}
              </span>
            </div>
          )}
        </div>
      </div>
      <div className="text-end">
        <span className="inline-flex items-center gap-1 text-caption text-fg-2">
          {isAgyDesktopStatusPending ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-fg-3" />
          ) : agyDesktopStatus?.supported === false ? (
            t("appsPage.desktopUnsupported")
          ) : agyDesktopStatus?.installed ? (
            agyDesktopStatus.version ? (
              <span className="font-mono text-body font-medium tabular-nums text-fg-1">
                {agyDesktopStatus.version}
              </span>
            ) : (
              t("appsPage.desktopConnected")
            )
          ) : (
            t("common.notInstalled")
          )}
          <HelpTip title="Antigravity Desktop" align="end">
            {t("appsPage.agyDesktopHelp")}
          </HelpTip>
        </span>
      </div>
      <div />
      <div />
      <div />
    </div>
  );

  const workbuddyInstallerBusy =
    showDesktopInstallers &&
    Boolean(desktopInstaller?.busyApps.has("workbuddy"));
  const workbuddyInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("workbuddy")
    : undefined;
  const dshInstallerBusy =
    showDesktopInstallers && Boolean(desktopInstaller?.busyApps.has("dsh"));
  const dshInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("dsh")
    : undefined;
  const dshDesktopInstallerBusy =
    showDesktopInstallers &&
    Boolean(desktopInstaller?.busyApps.has("dsh-desktop"));
  const dshDesktopInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("dsh-desktop")
    : undefined;
  const codexInstallerBusy =
    showDesktopInstallers && Boolean(desktopInstaller?.busyApps.has("codex"));
  const codexInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("codex")
    : undefined;
  const kimiInstallerBusy =
    showDesktopInstallers && Boolean(desktopInstaller?.busyApps.has("kimi"));
  const kimiInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("kimi")
    : undefined;
  const claudeDesktopInstallerBusy =
    showDesktopInstallers &&
    Boolean(desktopInstaller?.busyApps.has("claude-desktop"));
  const claudeDesktopInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("claude-desktop")
    : undefined;
  const opencodeInstallerBusy =
    showDesktopInstallers &&
    Boolean(desktopInstaller?.busyApps.has("opencode"));
  const opencodeInstallerProgress = showDesktopInstallers
    ? desktopInstaller?.progressByApp.get("opencode")
    : undefined;

  const installerLabels: DesktopInstallerLabels = {
    ...DEFAULT_DESKTOP_INSTALLER_LABELS,
    ...desktopInstaller?.labels,
  };

  const dshDesktopFooter = showDesktopInstallers ? (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/70 bg-subtle/60 px-3 py-1.5 text-caption">
        <span className="text-fg-2">{installerLabels.dshHint}</span>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          disabled={dshInstallerBusy}
          aria-busy={dshInstallerBusy}
          title={installerLabels.dshTooltip}
          onClick={() =>
            void desktopInstaller?.downloadAndLaunch("dsh", "DeepSeek")
          }
        >
          {dshInstallerBusy ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Download className="h-3.5 w-3.5" />
          )}
          {dshInstallerBusy
            ? installerLabels.downloading
            : installerLabels.desktopInstaller}
        </Button>
      </div>
      {renderDesktopInstallerProgress(
        dshInstallerProgress,
        dshInstallerBusy,
        "DeepSeek",
        installerLabels,
      )}
    </div>
  ) : undefined;

  const codexDesktopFooter = showDesktopInstallers ? (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/70 bg-subtle/60 px-3 py-1.5 text-caption">
        <span className="text-fg-2">{installerLabels.codexHint}</span>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          disabled={codexInstallerBusy}
          aria-busy={codexInstallerBusy}
          title={installerLabels.codexTooltip}
          onClick={() =>
            void desktopInstaller?.downloadAndLaunch("codex", "Codex")
          }
        >
          {codexInstallerBusy ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Download className="h-3.5 w-3.5" />
          )}
          {codexInstallerBusy
            ? installerLabels.downloading
            : installerLabels.desktopInstaller}
        </Button>
      </div>
      {renderDesktopInstallerProgress(
        codexInstallerProgress,
        codexInstallerBusy,
        "Codex",
        installerLabels,
      )}
    </div>
  ) : undefined;

  const kimiDesktopFooter = showDesktopInstallers ? (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/70 bg-subtle/60 px-3 py-1.5 text-caption">
        <span className="text-fg-2">{installerLabels.kimiHint}</span>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          disabled={kimiInstallerBusy}
          aria-busy={kimiInstallerBusy}
          title={installerLabels.kimiTooltip}
          onClick={() =>
            void desktopInstaller?.downloadAndLaunch("kimi", "Kimi Code")
          }
        >
          {kimiInstallerBusy ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Download className="h-3.5 w-3.5" />
          )}
          {kimiInstallerBusy
            ? installerLabels.downloading
            : installerLabels.desktopInstaller}
        </Button>
      </div>
      {renderDesktopInstallerProgress(
        kimiInstallerProgress,
        kimiInstallerBusy,
        "Kimi Code",
        installerLabels,
      )}
    </div>
  ) : undefined;

  const desktopClientCards: readonly {
    id: ZhudongDesktopInstallerAppId;
    app: AppId;
    badge?: AppGlyphBadge;
    name: string;
    desc: string;
    tooltip: string;
    featured?: boolean;
    installed: boolean | null;
    busy: boolean;
    progress: ZhudongInstallerProgressPayload | undefined;
  }[] = showDesktopInstallers
    ? [
        {
          id: "workbuddy",
          app: "workbuddy",
          name: "WorkBuddy",
          desc: installerLabels.workbuddyDesc,
          tooltip: installerLabels.workbuddyTooltip,
          featured: true,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.workbuddy),
          busy: workbuddyInstallerBusy,
          progress: workbuddyInstallerProgress,
        },
        {
          id: "dsh",
          app: "dsh",
          name: installerLabels.dshCardName,
          desc: installerLabels.dshDesc,
          tooltip: installerLabels.dshTooltip,
          featured: true,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.dsh),
          busy: dshInstallerBusy,
          progress: dshInstallerProgress,
        },
        {
          id: "dsh-desktop",
          app: "dsh",
          badge: "desktop",
          name: "DSH Desktop",
          desc: installerLabels.dshDesktopDesc,
          tooltip: installerLabels.dshDesktopTooltip,
          featured: true,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.dshDesktop),
          busy: dshDesktopInstallerBusy,
          progress: dshDesktopInstallerProgress,
        },
        {
          id: "codex",
          app: "codex",
          name: "Codex",
          desc: installerLabels.codexDesc,
          tooltip: installerLabels.codexTooltip,
          featured: true,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.codex),
          busy: codexInstallerBusy,
          progress: codexInstallerProgress,
        },
        {
          id: "kimi",
          app: "kimi",
          name: "Kimi Code",
          desc: installerLabels.kimiDesc,
          tooltip: installerLabels.kimiTooltip,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.kimi),
          busy: kimiInstallerBusy,
          progress: kimiInstallerProgress,
        },
        {
          id: "opencode",
          app: "opencode",
          name: "OpenCode",
          desc: installerLabels.opencodeDesc,
          tooltip: installerLabels.opencodeTooltip,
          installed: desktopInstaller?.isDetectingDesktopClients
            ? null
            : Boolean(desktopInstaller?.desktopClients?.opencode),
          busy: opencodeInstallerBusy,
          progress: opencodeInstallerProgress,
        },
        {
          id: "claude-desktop",
          app: "claude-desktop",
          name: APP_DISPLAY_NAME["claude-desktop"],
          desc: installerLabels.claudeDesktopDesc,
          tooltip: installerLabels.claudeDesktopTooltip,
          installed:
            desktopInstaller?.desktopClients?.claudeDesktop ||
            desktopStatus?.installed
              ? true
              : desktopInstaller?.isDetectingDesktopClients ||
                  isDesktopStatusPending
                ? null
                : false,
          busy: claudeDesktopInstallerBusy,
          progress: claudeDesktopInstallerProgress,
        },
      ]
    : [];

  const opencodeDesktopFooter = showDesktopInstallers ? (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/70 bg-subtle/60 px-3 py-1.5 text-caption">
        <span className="text-fg-2">{installerLabels.opencodeHint}</span>
        <Button
          type="button"
          variant="neutral"
          size="compact"
          disabled={opencodeInstallerBusy}
          aria-busy={opencodeInstallerBusy}
          title={installerLabels.opencodeTooltip}
          onClick={() =>
            void desktopInstaller?.downloadAndLaunch(
              "opencode",
              "OpenCode Desktop",
            )
          }
        >
          {opencodeInstallerBusy ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : (
            <Download className="h-3.5 w-3.5" />
          )}
          {opencodeInstallerBusy
            ? installerLabels.downloading
            : installerLabels.desktopInstaller}
        </Button>
      </div>
      {renderDesktopInstallerProgress(
        opencodeInstallerProgress,
        opencodeInstallerBusy,
        "OpenCode Desktop",
        installerLabels,
      )}
    </div>
  ) : undefined;

  const renderRow = (row: Row, section: RowSection["key"]) =>
    row.kind === "zcode" ? (
      <AppRow
        key="zcode"
        app="zcode"
        name={<span className="truncate">{APP_DISPLAY_NAME.zcode}</span>}
        version={
          <span className="inline-flex items-center gap-1 text-caption text-fg-2">
            {zcodeStatus?.exists
              ? t("appsPage.desktopConnected")
              : t("appsPage.desktopNotConnected")}
            <HelpTip title={APP_DISPLAY_NAME.zcode} align="end">
              {t("appsPage.zcodeHelp")}
            </HelpTip>
          </span>
        }
        visibility={visibilitySwitch("zcode")}
      />
    ) : row.kind === "workbuddy" ? (
      <AppRow
        key="workbuddy"
        app="workbuddy"
        name={<span className="truncate">{APP_DISPLAY_NAME.workbuddy}</span>}
        version={
          <span className="inline-flex items-center gap-1 text-caption text-fg-2">
            {workbuddyStatus?.exists
              ? t("appsPage.desktopConnected")
              : t("appsPage.desktopNotConnected")}
            <HelpTip title={APP_DISPLAY_NAME.workbuddy} align="end">
              {t("appsPage.workbuddyHelp")}
            </HelpTip>
          </span>
        }
        action={
          showDesktopInstallers ? (
            <Button
              type="button"
              variant="neutral"
              size="compact"
              disabled={workbuddyInstallerBusy}
              aria-busy={workbuddyInstallerBusy}
              title={installerLabels.workbuddyTooltip}
              onClick={() =>
                void desktopInstaller?.downloadAndLaunch(
                  "workbuddy",
                  APP_DISPLAY_NAME.workbuddy,
                )
              }
            >
              {workbuddyInstallerBusy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {workbuddyInstallerBusy
                ? installerLabels.downloading
                : desktopInstaller?.desktopClients?.workbuddy
                  ? installerLabels.redownloadInstaller
                  : installerLabels.downloadInstaller}
            </Button>
          ) : undefined
        }
        footer={
          showDesktopInstallers
            ? renderDesktopInstallerProgress(
                workbuddyInstallerProgress,
                workbuddyInstallerBusy,
                APP_DISPLAY_NAME.workbuddy,
                installerLabels,
              )
            : undefined
        }
        visibility={visibilitySwitch("workbuddy")}
      />
    ) : row.kind === "desktop" ? (
      <AppRow
        key="claude-desktop"
        app="claude-desktop"
        name={
          <span className="truncate">{APP_DISPLAY_NAME["claude-desktop"]}</span>
        }
        version={
          <span className="inline-flex items-center gap-1 text-caption text-fg-2">
            {desktopStatus?.supported === false
              ? t("appsPage.desktopUnsupported")
              : desktopStatus?.configured
                ? t("appsPage.desktopConnected")
                : t("appsPage.desktopNotConnected")}
            <HelpTip title={APP_DISPLAY_NAME["claude-desktop"]} align="end">
              {t("appsPage.desktopHelp")}
            </HelpTip>
          </span>
        }
        action={
          showDesktopInstallers ? (
            <Button
              type="button"
              variant="neutral"
              size="compact"
              disabled={claudeDesktopInstallerBusy}
              aria-busy={claudeDesktopInstallerBusy}
              title={installerLabels.claudeDesktopTooltip}
              onClick={() =>
                void desktopInstaller?.downloadAndLaunch(
                  "claude-desktop",
                  APP_DISPLAY_NAME["claude-desktop"],
                )
              }
            >
              {claudeDesktopInstallerBusy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {claudeDesktopInstallerBusy
                ? installerLabels.downloading
                : desktopInstaller?.desktopClients?.claudeDesktop ||
                    desktopStatus?.installed
                  ? installerLabels.redownloadInstaller
                  : installerLabels.downloadInstaller}
            </Button>
          ) : undefined
        }
        footer={
          showDesktopInstallers
            ? renderDesktopInstallerProgress(
                claudeDesktopInstallerProgress,
                claudeDesktopInstallerBusy,
                APP_DISPLAY_NAME["claude-desktop"],
                installerLabels,
              )
            : undefined
        }
        visibility={visibilitySwitch("claude-desktop")}
      />
    ) : (
      <ToolRow
        key={rowKey(row)}
        tool={row.tool}
        tools={tools}
        onUninstall={() => setPendingUninstall(row.tool)}
        expanded={expanded[row.tool] ?? false}
        onToggleExpanded={() =>
          setExpanded((prev) => ({
            ...prev,
            [row.tool]: !prev[row.tool],
          }))
        }
        visibility={visibilitySwitch(TOOL_APP_IDS[row.tool])}
        extraFooter={
          row.tool === "opencode"
            ? opencodeDesktopFooter
            : row.tool === "dsh"
              ? dshDesktopFooter
              : row.tool === "codex"
                ? codexDesktopFooter
                : row.tool === "kimi"
                  ? kimiDesktopFooter
                  : undefined
        }
        subRow={
          row.tool === qoderTool
            ? qoderEditionSubRow
            : row.tool === "agy" &&
                (section !== "installed" || agyDesktopStatus?.installed)
              ? agyDesktopSubRow
              : undefined
        }
      />
    );

  return (
    <>
      <AppPageHeader
        icon={<LayoutGrid className="h-5 w-5" strokeWidth={1.5} />}
        title={
          showDesktopInstallers && installerLabels.pageTitle
            ? installerLabels.pageTitle
            : t("nav.apps")
        }
        subtitle={
          showDesktopInstallers ? installerLabels.pageSubtitle : undefined
        }
        titleExtra={
          showDesktopInstallers ? undefined : (
            <HelpTip title={t("appsPage.helpTitle")}>
              {t("appsPage.helpBody")}
            </HelpTip>
          )
        }
        actions={
          <div data-tour="apps-actions" className="flex items-center gap-2">
            <span className="whitespace-nowrap text-caption text-fg-3">
              {lastChecked}
            </span>
            {(updatableCount > 0 || tools.batchAction) && (
              <Button
                variant="neutral"
                size="regular"
                disabled={isChecking || Boolean(tools.batchAction)}
                aria-busy={Boolean(tools.batchAction)}
                onClick={() =>
                  void tools.handleRunToolAction(
                    tools.updatableToolNames,
                    "update",
                    { fromBatchEntry: true },
                  )
                }
              >
                {tools.batchAction === "update" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <ArrowUpCircle className="h-3.5 w-3.5" />
                )}
                {t("settings.updateAllTools", { count: updatableCount })}
              </Button>
            )}
            <Button
              variant="neutral"
              size="regular"
              disabled={isChecking || tools.isAnyBusy}
              aria-busy={isChecking}
              onClick={async () => {
                if (checkingUpdatesRef.current) return;
                checkingUpdatesRef.current = true;
                setIsCheckingUpdates(true);
                try {
                  const [
                    summary,
                    clientHasUpdate,
                    ,
                    desktopStatusRes,
                    ,
                    ,
                    refreshedDesktopClients,
                  ] = await Promise.all([
                    tools.checkForUpdates(),
                    onCheckClientUpdate
                      ? onCheckClientUpdate().catch(() => false)
                      : Promise.resolve(false),
                    refetchAgyDesktopStatus(),
                    refetchDesktopStatus(),
                    refetchWorkbuddyStatus(),
                    refetchZcodeStatus(),
                    desktopInstaller?.onRefreshDesktopClients
                      ? desktopInstaller
                          .onRefreshDesktopClients()
                          .catch(() => undefined)
                      : Promise.resolve(undefined),
                  ]);
                  if (!mountedRef.current) return;
                  if (clientHasUpdate) {
                    toast.info(t("appsPage.clientUpdateAvailable"), {
                      closeButton: true,
                    });
                  }
                  const latestDesktopClients =
                    refreshedDesktopClients ?? desktopInstaller?.desktopClients;
                  const latestClaudeDesktopInstalled = Boolean(
                    latestDesktopClients?.claudeDesktop ||
                      (desktopStatusRes?.data?.installed ??
                        desktopStatus?.installed),
                  );
                  const installedDesktopCount = showDesktopInstallers
                    ? [
                        Boolean(latestDesktopClients?.workbuddy),
                        Boolean(latestDesktopClients?.dsh),
                        Boolean(latestDesktopClients?.dshDesktop),
                        Boolean(latestDesktopClients?.codex),
                        Boolean(latestDesktopClients?.kimi),
                        Boolean(latestDesktopClients?.opencode),
                        latestClaudeDesktopInstalled,
                      ].filter(Boolean).length
                    : 0;
                  if (summary.probeFailed) {
                    toast.error(t("appsPage.checkUpdateFailed"), {
                      closeButton: true,
                    });
                  } else if (summary.updatableCount > 0) {
                    toast.info(
                      t("appsPage.checkUpdatesFound", {
                        count: summary.updatableCount,
                      }),
                      { closeButton: true },
                    );
                  } else if (summary.installedCount > 0) {
                    toast.success(
                      t("appsPage.checkUpdatesUpToDate", {
                        count: summary.installedCount,
                      }),
                      { closeButton: true },
                    );
                  } else if (installedDesktopCount > 0) {
                    toast.info(installerLabels.desktopClientsRefreshed, {
                      closeButton: true,
                    });
                  } else {
                    toast.info(t("appsPage.checkUpdatesNoneInstalled"), {
                      closeButton: true,
                    });
                  }
                } catch (error) {
                  console.error("[AppsPage] Failed to check updates", error);
                  if (mountedRef.current) {
                    toast.error(t("appsPage.checkUpdateFailed"), {
                      closeButton: true,
                    });
                  }
                } finally {
                  checkingUpdatesRef.current = false;
                  if (mountedRef.current) {
                    setIsCheckingUpdates(false);
                  }
                }
              }}
            >
              <RefreshCw
                className={cn(
                  "h-3.5 w-3.5",
                  (isChecking || tools.isAnyBusy) && "animate-spin",
                )}
              />
              {/* 两种文案叠在同一格，按钮按较宽的那个定宽，切换时不改变宽度 */}
              <span className="grid justify-items-center [&>*]:col-start-1 [&>*]:row-start-1">
                <span
                  aria-hidden={isChecking}
                  className={cn(isChecking && "invisible")}
                >
                  {t("appsPage.checkUpdates")}
                </span>
                <span
                  aria-hidden={!isChecking}
                  className={cn(!isChecking && "invisible")}
                >
                  {t("appsPage.checking")}
                </span>
              </span>
            </Button>
            <DropdownMenu>
              <HoverTip content={t("common.more")}>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="quiet"
                    size="icon-compact"
                    className="h-8 w-8"
                    aria-label={t("appsPage.moreActions")}
                    aria-busy={tools.isDiagnosingAll}
                  >
                    {tools.isDiagnosingAll ? (
                      <Loader2 className="h-4 w-4 animate-spin" />
                    ) : (
                      <MoreHorizontal className="h-4 w-4" />
                    )}
                  </Button>
                </DropdownMenuTrigger>
              </HoverTip>
              <DropdownMenuContent align="end">
                <DropdownMenuItem
                  disabled={
                    isChecking || tools.isAnyBusy || tools.isDiagnosingAll
                  }
                  onSelect={() => void tools.handleDiagnoseAll()}
                >
                  {t("settings.toolDiagnose")}
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => setShowCommands(true)}>
                  {t("appsPage.manualCommands")}
                </DropdownMenuItem>
                <DropdownMenuItem
                  className="text-red-500 focus:text-red-500 dark:text-red-400 dark:focus:text-red-400"
                  onSelect={() => setShowUninstallCommands(true)}
                >
                  {t("settings.manualUninstallCommands")}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        }
      />

      <div
        id="main-content"
        className="min-h-0 flex-1 overflow-y-auto scroll-stable"
      >
        <div ref={tableRef} className="px-6 pb-10 pt-4 space-y-5">
          {showDesktopInstallers && (
            <section
              aria-label={installerLabels.desktopSectionTitle}
              className="space-y-3"
            >
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h2 className="m-0 text-section font-semibold text-fg-1">
                  {installerLabels.desktopSectionTitle}
                </h2>
                <span className="text-caption text-fg-2">
                  {installerLabels.desktopSectionHint}
                </span>
              </div>
              <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
                {desktopClientCards.map((card) => {
                  const isOpening = desktopInstaller?.openingApp === card.id;
                  return (
                    <div
                      key={card.id}
                      data-desktop-client-card={card.id}
                      className={cn(
                        "flex flex-col justify-between gap-3 rounded-panel border bg-surface p-4 transition-colors",
                        card.featured
                          ? "border-[var(--zd-brand-border)]"
                          : "border-border",
                      )}
                    >
                      <div className="flex items-start justify-between gap-3">
                        <div className="flex min-w-0 items-start gap-3">
                          <span className="mt-0.5 flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-border bg-subtle/70">
                            <AppGlyph
                              app={card.app}
                              badge={card.badge}
                              size={22}
                            />
                          </span>
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[15px] font-semibold text-fg-1">
                                {card.name}
                              </span>
                              {card.featured && (
                                <span className="rounded-full bg-action-soft px-2 py-0.5 text-[10.5px] font-semibold text-action-text">
                                  {installerLabels.featuredBadge}
                                </span>
                              )}
                            </div>
                            <p className="m-0 mt-1 text-caption leading-relaxed text-fg-2">
                              {card.desc}
                            </p>
                          </div>
                        </div>
                        <span
                          className={cn(
                            "shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium",
                            card.installed === true
                              ? "bg-success-soft text-success-text"
                              : "bg-subtle text-fg-2",
                          )}
                        >
                          {card.installed === null
                            ? installerLabels.detectingBadge
                            : card.installed
                              ? installerLabels.installedBadge
                              : installerLabels.notInstalledBadge}
                        </span>
                      </div>

                      <div className="flex flex-wrap items-center gap-2">
                        <Button
                          type="button"
                          variant={card.installed ? "neutral" : "solid"}
                          size="compact"
                          disabled={card.busy}
                          aria-busy={card.busy}
                          title={card.tooltip}
                          onClick={() =>
                            void desktopInstaller?.downloadAndLaunch(
                              card.id,
                              card.name,
                            )
                          }
                        >
                          {card.busy ? (
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                          ) : (
                            <Download className="h-3.5 w-3.5" />
                          )}
                          {card.busy
                            ? installerLabels.downloading
                            : card.installed
                              ? installerLabels.redownloadInstaller
                              : installerLabels.downloadInstaller}
                        </Button>
                        {desktopInstaller?.onRestartAndOpen && (
                          <Button
                            type="button"
                            variant={card.installed ? "solid" : "neutral"}
                            size="compact"
                            disabled={
                              card.busy || Boolean(desktopInstaller.openingApp)
                            }
                            aria-busy={isOpening}
                            onClick={() =>
                              void desktopInstaller.onRestartAndOpen?.(card.id)
                            }
                          >
                            {isOpening ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : (
                              <RotateCw className="h-3.5 w-3.5" />
                            )}
                            {isOpening
                              ? installerLabels.restartingAndOpening
                              : installerLabels.restartAndOpen}
                          </Button>
                        )}
                      </div>

                      {renderDesktopInstallerProgress(
                        card.progress,
                        card.busy,
                        card.name,
                        installerLabels,
                      )}
                    </div>
                  );
                })}
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 rounded-panel border border-border/80 bg-subtle/40 px-4 py-2.5">
                <span className="text-caption text-fg-2">
                  {installerLabels.moreToolsHint}
                </span>
                <Button
                  type="button"
                  variant="quiet"
                  size="compact"
                  aria-expanded={showMoreTools}
                  onClick={() => setShowMoreTools((prev) => !prev)}
                >
                  <ChevronDown
                    className={cn(
                      "h-3.5 w-3.5 transition-transform",
                      showMoreTools && "rotate-180",
                    )}
                  />
                  {showMoreTools
                    ? installerLabels.toggleMoreToolsHide
                    : installerLabels.toggleMoreToolsShow}
                </Button>
              </div>
            </section>
          )}

          {(!showDesktopInstallers || showMoreTools) && (
            <div>
              <div
                className={cn(
                  APP_ROW_GRID,
                  "mx-px h-8 px-4 text-caption font-medium text-fg-2",
                )}
              >
                <SectionTitle title={sections[0]?.title} />
                <span className="text-end">{t("appsPage.columnVersion")}</span>
                {/* 看不见的「安装 / 升级」按钮只用来量宽：操作列始终留出按钮的位置，
                    版本号加载完或检查到新版本、按钮冒出来时，版本列不会被推开。 */}
                <div
                  data-tool-actions
                  aria-hidden
                  className="invisible grid w-max justify-self-end [&>*]:col-start-1 [&>*]:row-start-1"
                >
                  <Button variant="neutral" size="compact" tabIndex={-1}>
                    <Download className="h-3.5 w-3.5" />
                    {t("settings.toolInstall")}
                  </Button>
                  <Button variant="neutral" size="compact" tabIndex={-1}>
                    <ArrowUpCircle className="h-3.5 w-3.5" />
                    {t("settings.toolUpdate")}
                  </Button>
                </div>
                <span className="flex items-center justify-end gap-0.5">
                  {t("appsPage.columnVisible")}
                  <HelpTip title={t("appsPage.columnVisible")} align="end">
                    {t("appsPage.visibleHelp")}
                  </HelpTip>
                </span>
                <span />
              </div>

              {sections.map((section, index) => (
                <section key={section.key} aria-label={section.title}>
                  {index > 0 && (
                    <div className="mx-px mt-4 flex h-8 items-center px-4">
                      <SectionTitle title={section.title} />
                    </div>
                  )}
                  {section.key === "installed" ? (
                    // 只有已安装的能拖：未安装的排在哪无所谓；首次探测时还不知道装没装，也先不给拖
                    <DndContext
                      sensors={dragSensors}
                      modifiers={verticalDragModifiers}
                      collisionDetection={closestCenter}
                      onDragEnd={handleDragEnd}
                    >
                      <SortableContext
                        items={section.rows.map(rowKey)}
                        strategy={verticalListSortingStrategy}
                      >
                        <div className="divide-y divide-border overflow-hidden rounded-panel border border-border bg-surface">
                          {section.rows.map((row) => (
                            <SortableAppRow key={rowKey(row)} id={rowKey(row)}>
                              {renderRow(row, section.key)}
                            </SortableAppRow>
                          ))}
                        </div>
                      </SortableContext>
                    </DndContext>
                  ) : (
                    <div className="divide-y divide-border overflow-hidden rounded-panel border border-border bg-surface">
                      {section.rows.map((row) => renderRow(row, section.key))}
                    </div>
                  )}
                </section>
              ))}
            </div>
          )}
        </div>
      </div>

      <Dialog open={showCommands} onOpenChange={setShowCommands}>
        <DialogContent className="max-w-2xl">
          <DialogHeader>
            <DialogTitle>{t("settings.manualInstallCommands")}</DialogTitle>
          </DialogHeader>
          <div className="space-y-3 px-6">
            <p className="text-body text-fg-2">
              {t("settings.oneClickInstallHint")}
            </p>
            <pre className="max-h-[50vh] overflow-auto rounded-control border border-border bg-subtle px-3 py-2.5 font-mono text-caption">
              {installCommandsFor(qoderTool)}
            </pre>
          </div>
          <DialogFooter>
            <Button
              variant="neutral"
              size="regular"
              onClick={() => setShowCommands(false)}
            >
              {t("common.close")}
            </Button>
            <Button
              variant="solid"
              size="regular"
              onClick={() => void tools.handleCopyInstallCommands()}
            >
              <Copy className="h-3.5 w-3.5" />
              {t("common.copy")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ManualUninstallDialog
        open={showUninstallCommands}
        onOpenChange={setShowUninstallCommands}
        toolVersionByName={tools.toolVersionByName}
        qoderTool={qoderTool}
      />

      {pendingUninstall && (
        <ToolUninstallConfirmDialog
          tool={pendingUninstall}
          wslShellByTool={tools.wslShellByTool}
          onConfirm={(uninstallPlan) => {
            void tools.handleRunToolAction([pendingUninstall], "uninstall", {
              uninstallPlan,
            });
            setPendingUninstall(null);
          }}
          onCancel={() => setPendingUninstall(null)}
          onManualUninstall={() => {
            setPendingUninstall(null);
            setShowUninstallCommands(true);
          }}
        />
      )}

      <ToolUpgradeConfirmDialog
        isOpen={tools.pendingUpgrade !== null}
        plans={tools.pendingUpgrade?.plans ?? []}
        displayName={toolDisplayName}
        onConfirm={tools.handleConfirmUpgrade}
        onCancel={tools.handleCancelUpgrade}
      />
    </>
  );
}

function AppRow({
  app,
  badge,
  name,
  meta,
  version,
  action,
  visibility,
  menu,
  footer,
  subRow,
}: {
  app: AppId;
  badge?: AppGlyphBadge;
  name: React.ReactNode;
  meta?: React.ReactNode;
  version?: React.ReactNode;
  action?: React.ReactNode;
  visibility: React.ReactNode;
  menu?: React.ReactNode;
  footer?: React.ReactNode;
  subRow?: React.ReactNode;
}) {
  const { t } = useTranslation();
  const dragHandle = useContext(DragHandleContext);
  return (
    <div
      data-tool-row={app}
      data-tour="apps-row"
      className="group relative px-4 py-3"
    >
      {dragHandle && (
        // 放在行首的内边距里，不占列宽，表头和各列照旧对齐
        <button
          type="button"
          className={cn(
            "absolute start-0 top-3 flex h-10 w-4 cursor-grab items-center justify-center text-fg-3 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 active:cursor-grabbing",
            dragHandle.isDragging && "cursor-grabbing opacity-100",
          )}
          aria-label={t("appsPage.dragHandle", { name: APP_DISPLAY_NAME[app] })}
          {...dragHandle.attributes}
          {...dragHandle.listeners}
        >
          <GripVertical className="h-4 w-4" />
        </button>
      )}
      <div className={cn(APP_ROW_GRID, "min-h-10")}>
        <div className="flex min-w-0 items-center gap-4">
          <AppGlyph
            app={app}
            size={20}
            badge={badge}
            badgeClassName="bg-surface"
          />
          <div className="min-w-0 flex-1">
            <div className="flex min-w-0 items-center gap-1.5 text-strong text-fg-1">
              {name}
            </div>
            {meta && (
              <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-caption text-fg-2">
                {meta}
              </div>
            )}
          </div>
        </div>
        <div className="text-end">{version}</div>
        <div
          data-tool-actions
          className="flex w-max items-center justify-self-end gap-2 [&>button]:shrink-0"
        >
          {action}
        </div>
        <div className="flex justify-end">{visibility}</div>
        <div className="flex justify-end">{menu}</div>
      </div>
      {footer && <div className="ms-9 mt-2">{footer}</div>}
      {subRow}
    </div>
  );
}

function Pill({ children }: { children: React.ReactNode }) {
  return (
    <span className="inline-flex h-[18px] shrink-0 items-center rounded-full border border-border-strong px-1.5 text-badge text-fg-2">
      {children}
    </span>
  );
}

function ToolRow({
  tool,
  tools,
  onUninstall,
  expanded,
  onToggleExpanded,
  visibility,
  extraFooter,
  subRow,
}: {
  tool: ToolName;
  tools: ReturnType<typeof useToolManagement>;
  onUninstall: () => void;
  expanded: boolean;
  onToggleExpanded: () => void;
  visibility: React.ReactNode;
  extraFooter?: React.ReactNode;
  subRow?: React.ReactNode;
}) {
  const { t } = useTranslation();
  const info = tools.toolVersionByName.get(tool);
  const report: ToolInstallationOverview | undefined =
    tools.installReports?.[tool];
  const defaultInstall =
    report?.installs.find((install) => install.is_path_default) ??
    report?.installs[0];
  const otherInstalls = (report?.installs.length ?? 0) - 1;
  // 「诊断安装冲突」的结果优先（升级后会重新诊断），否则用打开页面时探测到的安装分布
  const installs = tools.toolDiagnostics[tool] ?? report?.installs;

  const isVersionLoading =
    Boolean(tools.loadingTools[tool]) ||
    (tools.isLoadingTools && !tools.toolVersionByName.has(tool));
  const isOutdated = isUpdateAvailable(info?.version, info?.latest_version);
  const nodeGap = isOutdated ? info?.update_blocked_by_node : null;
  // OpenCode Desktop 自带的命令行随 Desktop 更新，这里不给升级，只说明一句
  const desktopManaged = isDesktopManagedTool(tool, tools.installReports);
  const broken = Boolean(info?.installed_but_broken);
  const isBusy = tools.busyTools.has(tool);
  const busyAction = tools.busyTools.get(tool);
  const canUninstall = isToolPresent(info, report);
  const action: Exclude<ToolLifecycleAction, "uninstall"> | null =
    (busyAction !== "uninstall" ? busyAction : undefined) ??
    (isVersionLoading || broken
      ? null
      : !info?.version
        ? "install"
        : isOutdated && !nodeGap && !desktopManaged
          ? "update"
          : null);
  const sourceLabel = defaultInstall
    ? SOURCE_LABEL[defaultInstall.source]
    : undefined;
  const envBadge =
    info?.env_type === "wsl" && ENV_BADGE_CONFIG.wsl
      ? `${t(ENV_BADGE_CONFIG.wsl.labelKey)}${info.wsl_distro ? ` · ${info.wsl_distro}` : ""}`
      : null;

  const version = isVersionLoading ? (
    <span
      role="status"
      aria-label={t("common.loading")}
      className="inline-flex justify-end"
    >
      <Loader2 className="h-4 w-4 animate-spin text-fg-3" />
    </span>
  ) : info?.version ? (
    <div>
      <div className="font-mono text-body font-medium tabular-nums text-fg-1">
        {info.version}
      </div>
      {isOutdated && info.latest_version && (
        <div className="text-caption text-fg-2">
          {t("appsPage.newVersion", { version: info.latest_version })}
        </div>
      )}
    </div>
  ) : broken ? (
    <span className="inline-flex items-center gap-1 text-caption font-medium text-warning-text">
      <AlertTriangle className="h-3.5 w-3.5" />
      {t("appsPage.notRunnable")}
    </span>
  ) : (
    <span className="text-caption text-fg-2">{t("common.notInstalled")}</span>
  );

  const actionButton = action ? (
    <Button
      variant="neutral"
      size="compact"
      onClick={() => void tools.handleRunToolAction([tool], action)}
      disabled={isVersionLoading || isBusy}
      aria-busy={isBusy}
    >
      {isBusy && busyAction !== "uninstall" ? (
        <Loader2 className="h-3.5 w-3.5 animate-spin" />
      ) : action === "install" ? (
        <Download className="h-3.5 w-3.5" />
      ) : (
        <ArrowUpCircle className="h-3.5 w-3.5" />
      )}
      {action === "install"
        ? t("settings.toolInstall")
        : t("settings.toolUpdate")}
    </Button>
  ) : null;

  const installHint = t(`appsPage.installHint.${tool}`, { defaultValue: "" });
  // 执行期间副行换成进度：排队中，或已用时间 + 命令最新一行输出
  const progress = isBusy ? tools.toolProgress.get(tool) : undefined;
  const progressMeta =
    progress?.stage === "queued" ? (
      <span className="truncate">{t("appsPage.toolQueued")}</span>
    ) : progress?.stage === "running" ? (
      <>
        <ElapsedTime since={progress.startedAt} />
        {progress.line && (
          <span className="min-w-0 truncate font-mono" title={progress.line}>
            {progress.line}
          </span>
        )}
      </>
    ) : null;
  const meta = progressMeta ? (
    progressMeta
  ) : defaultInstall ? (
    <>
      <span className="min-w-0 truncate font-mono" title={defaultInstall.path}>
        {defaultInstall.path}
      </span>
      {otherInstalls > 0 && (
        <button
          type="button"
          onClick={onToggleExpanded}
          aria-expanded={expanded}
          className="inline-flex shrink-0 items-center gap-0.5 font-medium text-warning-text hover:underline"
        >
          {t("appsPage.otherInstalls", { count: otherInstalls })}
          <ChevronDown
            className={cn(
              "h-3 w-3 transition-transform",
              expanded && "rotate-180",
            )}
          />
        </button>
      )}
    </>
  ) : !info?.version && !isVersionLoading ? (
    <span className="truncate" title={installHint}>
      {installHint}
    </span>
  ) : null;

  const wslControls =
    info?.env_type === "wsl" || report?.is_wsl === true ? (
      <div className="flex items-center gap-2 text-caption text-fg-2">
        <span>Shell</span>
        <Select
          value={tools.wslShellByTool[tool]?.wslShell || "auto"}
          onValueChange={(value) =>
            void tools.handleToolShellChange(tool, value)
          }
          disabled={isVersionLoading || isBusy}
        >
          <SelectTrigger className="h-7 w-[82px] text-caption">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="auto">{t("common.auto")}</SelectItem>
            {WSL_SHELL_OPTIONS.map((shell) => (
              <SelectItem key={shell} value={shell}>
                {shell}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <span>{t("appsPage.wslFlag")}</span>
        <Select
          value={tools.wslShellByTool[tool]?.wslShellFlag || "auto"}
          onValueChange={(value) =>
            void tools.handleToolShellFlagChange(tool, value)
          }
          disabled={isVersionLoading || isBusy}
        >
          <SelectTrigger className="h-7 w-[82px] text-caption">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="auto">{t("common.auto")}</SelectItem>
            {WSL_SHELL_FLAG_OPTIONS.map((flag) => (
              <SelectItem key={flag} value={flag}>
                {flag}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    ) : null;

  const errorLine =
    !isVersionLoading && !info?.version && info?.error ? (
      <ToolErrorMessage message={info.error} />
    ) : null;

  const nodeLine =
    !isVersionLoading && nodeGap ? (
      <p className="flex items-start gap-1 text-caption text-warning-text">
        <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
        {t("appsPage.updateNeedsNode", {
          version: info?.latest_version,
          required: nodeGap.required,
          current: nodeGap.current,
        })}
      </p>
    ) : null;

  const desktopLine =
    !isVersionLoading && isOutdated && desktopManaged ? (
      <p className="flex items-start gap-1 text-caption text-fg-2">
        <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
        {t("settings.toolUpgradeDesktopManagedDetail")}
      </p>
    ) : null;

  const conflictList =
    expanded && installs && installs.length > 1 ? (
      <div className="space-y-1.5 rounded-control bg-warning-soft p-2.5">
        <div className="text-caption font-medium text-warning-text">
          {t("appsPage.installsFound", { count: installs.length })}
        </div>
        <ul className="space-y-1">
          {installs.map((install) => (
            <li key={install.path}>
              <ToolInstallRow inst={install} />
            </li>
          ))}
        </ul>
      </div>
    ) : null;

  const progressPercent =
    progress?.stage === "running" && typeof progress.percent === "number"
      ? progress.percent
      : undefined;
  const progressActionLabel =
    busyAction === "uninstall"
      ? t("appsPage.progress.uninstalling")
      : busyAction === "update"
        ? t("appsPage.progress.upgrading")
        : t("appsPage.progress.installing");
  const progressBar = isBusy ? (
    <div className="space-y-1.5 rounded-control border border-border bg-subtle px-3 py-2">
      <div className="flex items-center justify-between gap-2 text-caption">
        <span className="font-medium text-fg-2">{progressActionLabel}</span>
        {progressPercent !== undefined ? (
          <span className="font-semibold tabular-nums text-action-text">
            {progressPercent}%
          </span>
        ) : (
          <span className="text-fg-3">
            {progress?.stage === "queued"
              ? t("appsPage.progress.queued")
              : progress?.stage === "running"
                ? t("appsPage.progress.processing")
                : t("appsPage.progress.preparing")}
          </span>
        )}
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-border/60">
        {progress?.stage === "queued" ? (
          <div className="h-full w-1/6 rounded-full bg-fg-3 opacity-30" />
        ) : progressPercent !== undefined ? (
          <div
            className="h-full rounded-full bg-action transition-[width] duration-200"
            style={{ width: `${progressPercent}%` }}
          />
        ) : (
          <div className="tool-progress-indeterminate h-full rounded-full bg-action opacity-85" />
        )}
      </div>
    </div>
  ) : null;

  const footer =
    progressBar ||
    wslControls ||
    errorLine ||
    nodeLine ||
    desktopLine ||
    conflictList ||
    extraFooter ? (
      <div className="space-y-2">
        {progressBar}
        {errorLine}
        {nodeLine}
        {desktopLine}
        {wslControls}
        {conflictList}
        {extraFooter}
      </div>
    ) : undefined;

  return (
    <AppRow
      app={TOOL_APP_IDS[tool]}
      badge={tool === "agy" ? "terminal" : undefined}
      name={
        <>
          <span className="truncate">{toolDisplayName(tool)}</span>
          {sourceLabel && <Pill>{sourceLabel}</Pill>}
          {envBadge && <Pill>{envBadge}</Pill>}
        </>
      }
      meta={meta}
      version={version}
      action={actionButton}
      visibility={visibility}
      menu={
        (canUninstall || busyAction === "uninstall") && (
          <DropdownMenu>
            <HoverTip content={t("common.more")}>
              <DropdownMenuTrigger asChild>
                <Button
                  variant="quiet"
                  size="icon-compact"
                  aria-label={t("appPage.moreActions", {
                    name: toolDisplayName(tool),
                  })}
                  disabled={isVersionLoading || isBusy}
                  aria-busy={busyAction === "uninstall"}
                >
                  {busyAction === "uninstall" ? (
                    <Loader2 className="h-4 w-4 animate-spin" />
                  ) : (
                    <MoreHorizontal className="h-4 w-4" strokeWidth={1.5} />
                  )}
                </Button>
              </DropdownMenuTrigger>
            </HoverTip>
            <DropdownMenuContent align="end" className="min-w-[160px]">
              <DropdownMenuItem
                onSelect={onUninstall}
                className="text-danger-text focus:text-danger-text"
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t("settings.toolUninstall")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )
      }
      footer={footer}
      subRow={subRow}
    />
  );
}

function formatElapsed(ms: number) {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, "0");
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
    : `${minutes}:${seconds}`;
}

function ElapsedTime({ since }: { since: number }) {
  const { t } = useTranslation();
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return (
    <span className="shrink-0 tabular-nums">
      {t("appsPage.toolElapsed", { time: formatElapsed(now - since) })}
    </span>
  );
}

function SortableAppRow({
  id,
  children,
}: {
  id: AppId;
  children: React.ReactNode;
}) {
  const {
    setNodeRef,
    attributes,
    listeners,
    transform,
    transition,
    isDragging,
  } = useSortable({ id });
  const style: CSSProperties = {
    transform: CSS.Translate.toString(transform),
    transition,
    position: "relative",
    zIndex: isDragging ? 10 : undefined,
  };
  return (
    <div
      ref={setNodeRef}
      style={style}
      className={cn(isDragging && "bg-surface shadow-v7-md")}
    >
      <DragHandleContext.Provider value={{ attributes, listeners, isDragging }}>
        {children}
      </DragHandleContext.Provider>
    </div>
  );
}

function SectionTitle({ title }: { title?: string }) {
  return (
    <h2 className="m-0 truncate text-caption font-semibold text-fg-2">
      {title}
    </h2>
  );
}
