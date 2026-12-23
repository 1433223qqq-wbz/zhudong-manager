import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  BarChart3,
  CalendarDays,
  ChevronLeft,
  ChevronRight,
  Clock,
  Coins,
  Cpu,
  ExternalLink,
  KeyRound,
  Layers,
  Loader2,
  ReceiptText,
  RefreshCw,
  Search,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { settingsApi } from "@/lib/api/settings";
import {
  formatCny,
  isAccountAuthMode,
  type ZhudongLogItem,
} from "@/lib/api/zhudong";
import {
  buildZhudongSiteUrl,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_SITE_PATHS,
} from "@/config/zhudongCatalog";
import {
  useZhudongLogs,
  useZhudongPricing,
  useZhudongQuickKeyBilling,
  useZhudongSession,
  useZhudongUsageSnapshot,
} from "@/hooks/useZhudong";
import { subscribeWindowFocus } from "@/lib/windowActivity";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

const UsagePage = lazy(() =>
  import("@/components/usage/UsagePage").then((m) => ({
    default: m.UsagePage,
  })),
);

type UsageSubTab = "site" | "local";
type BillingRangeMode = "day" | "3d" | "7d";
type BillingTypeFilter = "all" | "balance" | "subscription";

const MAX_DAY_OFFSET = 6;
const DEFAULT_TIMEZONE = "Asia/Shanghai";

function resolveLocalTimezone(): string {
  try {
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone?.trim();
    if (tz && /^[A-Za-z0-9_+-]+(?:\/[A-Za-z0-9_+-]+)*$/.test(tz)) {
      return tz;
    }
  } catch {
    // Fall back to default timezone when Intl metadata is unavailable
  }
  return DEFAULT_TIMEZONE;
}
const WEEKDAY_LABELS = [
  "周日",
  "周一",
  "周二",
  "周三",
  "周四",
  "周五",
  "周六",
] as const;

interface LocalDayOption {
  offset: number;
  dateStr: string;
  monthDay: string;
  fullDate: string;
  chipLabel: string;
  startTs: number;
  endTs: number;
}

interface UsageCenterViewProps {
  onOpenLogin: () => void;
  onOpenRouting: () => void;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatMonthDay(date: Date): string {
  return `${pad2(date.getMonth() + 1)}/${pad2(date.getDate())}`;
}

function formatLocalDateKey(date: Date): string {
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

function getLocalDayOption(
  anchorYear: number,
  anchorMonth: number,
  anchorDay: number,
  offset: number,
): LocalDayOption {
  const start = new Date(
    anchorYear,
    anchorMonth,
    anchorDay - offset,
    0,
    0,
    0,
    0,
  );
  const end = new Date(
    anchorYear,
    anchorMonth,
    anchorDay - offset,
    23,
    59,
    59,
    0,
  );
  const dateStr = formatLocalDateKey(start);
  const monthDay = formatMonthDay(start);
  const weekday = WEEKDAY_LABELS[start.getDay()];
  const fullDate = `${dateStr} ${weekday}`;
  return {
    offset,
    dateStr,
    monthDay,
    fullDate,
    chipLabel:
      offset === 0
        ? `${monthDay} 今天`
        : offset === 1
          ? `${monthDay} 昨天`
          : monthDay,
    startTs: Math.floor(start.getTime() / 1000),
    endTs: Math.floor(end.getTime() / 1000),
  };
}

function formatTimestamp(ts: number): string {
  if (!ts) return "—";
  const ms = ts > 1e12 ? ts : ts * 1000;
  return new Date(ms).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function formatDurationCell(log: ZhudongLogItem): string {
  if (typeof log.durationMs === "number" && log.durationMs > 0) {
    if (log.durationMs < 1000) return `${Math.round(log.durationMs)}ms`;
    return `${(log.durationMs / 1000).toFixed(1)}s`;
  }
  if (log.useTime > 0) return `${log.useTime}s`;
  return "—";
}

/** 格式化单次调用缓存命中率（0–1）；只有 100% 满命中才显示 100%，99.96% 不进成 100% */
export function formatLogCacheHitRate(rate: number | null | undefined): string {
  if (rate == null || !Number.isFinite(rate)) return "—";
  const percent = Math.max(0, Math.min(100, rate * 100));
  if (percent >= 100) return "100%";
  return `${(Math.floor(percent * 10) / 10).toFixed(1)}%`;
}

function getCacheHitRateClass(rate: number | null | undefined): string {
  if (rate == null || !Number.isFinite(rate)) return "text-fg-3";
  if (rate >= 0.7) {
    return "inline-flex items-center rounded-[5px] bg-success-soft px-1.5 py-0.5 font-semibold text-success-text";
  }
  if (rate >= 0.3) {
    return "inline-flex items-center rounded-[5px] bg-warning-soft px-1.5 py-0.5 font-medium text-warning-text";
  }
  if (rate > 0) {
    return "inline-flex items-center rounded-[5px] bg-subtle px-1.5 py-0.5 font-medium text-fg-2";
  }
  return "text-fg-3";
}

export function buildLogCacheTooltip(
  log: Pick<
    ZhudongLogItem,
    | "cacheReadTokens"
    | "cacheCreationTokens"
    | "totalInputTokens"
    | "cacheHitRate"
  >,
): string | undefined {
  if (log.cacheHitRate == null || !Number.isFinite(log.cacheHitRate)) {
    return undefined;
  }
  const read = Math.max(0, log.cacheReadTokens ?? 0);
  const totalIn = Math.max(0, log.totalInputTokens ?? 0);
  const write = Math.max(0, log.cacheCreationTokens ?? 0);
  const parts = [
    `缓存读取 ${read.toLocaleString()} / 总输入 ${totalIn.toLocaleString()}`,
  ];
  if (write > 0) {
    parts.push(`缓存写入 ${write.toLocaleString()}`);
  }
  return parts.join(" · ");
}

/**
 * 判断单条用量日志是否属于订阅套餐抵扣（不扣钱包余额）：
 * - 显式 `billingType === "subscription"` / `"1"` 返回 `true`
 * - 显式 `billingType === "balance"` / `"0"` 返回 `false`（绝不覆盖套餐超额转钱包余额实扣）
 * - 仅当 `billingType` 缺省时，才回退判断 `billingMode`、`subscriptionId` 或已知订阅分组名
 */
export function isSubscriptionUsageLog(
  log: Pick<
    ZhudongLogItem,
    "billingType" | "billingMode" | "subscriptionId" | "group"
  >,
  subscriptionGroupNames?: ReadonlySet<string>,
): boolean {
  const rawType = log.billingType?.trim().toLowerCase() ?? "";
  if (
    rawType === "subscription" ||
    rawType === "1" ||
    rawType === "sub" ||
    rawType === "plan"
  ) {
    return true;
  }
  if (
    rawType === "balance" ||
    rawType === "0" ||
    rawType === "wallet" ||
    rawType === "payg"
  ) {
    return false;
  }
  if ((log.billingMode?.trim().toLowerCase() ?? "") === "subscription") {
    return true;
  }
  if (typeof log.subscriptionId === "number" && log.subscriptionId > 0) {
    return true;
  }
  const groupName = log.group?.trim();
  if (groupName && subscriptionGroupNames?.has(groupName)) {
    return true;
  }
  return false;
}

interface LogTypeMeta {
  label: string;
  badgeClass: string;
  isTopup: boolean;
}

function getLogTypeMeta(logType: number): LogTypeMeta | null {
  switch (logType) {
    case 1:
      return {
        label: "充值",
        badgeClass: "bg-success-soft text-success-text",
        isTopup: true,
      };
    case 3:
      return {
        label: "管理",
        badgeClass: "bg-subtle text-fg-2",
        isTopup: false,
      };
    case 4:
      return {
        label: "系统",
        badgeClass: "bg-subtle text-fg-2",
        isTopup: false,
      };
    case 5:
      return {
        label: "错误",
        badgeClass: "bg-danger-soft text-danger-text",
        isTopup: false,
      };
    default:
      return null;
  }
}

export function UsageCenterView({
  onOpenLogin,
  onOpenRouting,
}: UsageCenterViewProps) {
  const [subTab, setSubTab] = useState<UsageSubTab>("site");
  const [rangeMode, setRangeMode] = useState<BillingRangeMode>("day");
  const [selectedDayOffset, setSelectedDayOffset] = useState(0);
  const [anchorNowMs, setAnchorNowMs] = useState(() => Date.now());
  const [page, setPage] = useState(1);
  const [modelInput, setModelInput] = useState("");
  const [tokenInput, setTokenInput] = useState("");
  const [appliedModel, setAppliedModel] = useState("");
  const [appliedToken, setAppliedToken] = useState("");
  const [billingTypeFilter, setBillingTypeFilter] =
    useState<BillingTypeFilter>("all");

  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;

  // Reset pagination, date range & search filters whenever user / auth mode changes
  useEffect(() => {
    setPage(1);
    setRangeMode("day");
    setSelectedDayOffset(0);
    setAnchorNowMs(Date.now());
    setModelInput("");
    setTokenInput("");
    setAppliedModel("");
    setAppliedToken("");
    setBillingTypeFilter("all");
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);

  const anchorDateKeyRef = useRef(formatLocalDateKey(new Date(anchorNowMs)));
  anchorDateKeyRef.current = formatLocalDateKey(new Date(anchorNowMs));

  // Automatically advance the local calendar day anchor across midnight or window focus
  useEffect(() => {
    const syncCalendarDayIfChanged = () => {
      const now = Date.now();
      const nextKey = formatLocalDateKey(new Date(now));
      if (nextKey !== anchorDateKeyRef.current) {
        anchorDateKeyRef.current = nextKey;
        setAnchorNowMs(now);
        setPage(1);
      }
    };
    const unsubscribeFocus = subscribeWindowFocus(syncCalendarDayIfChanged);
    const intervalId = window.setInterval(syncCalendarDayIfChanged, 60_000);
    return () => {
      unsubscribeFocus();
      window.clearInterval(intervalId);
    };
  }, []);

  const anchorDate = new Date(anchorNowMs);
  const anchorYear = anchorDate.getFullYear();
  const anchorMonth = anchorDate.getMonth();
  const anchorDay = anchorDate.getDate();

  const dayChoices = useMemo(
    () =>
      Array.from({ length: MAX_DAY_OFFSET + 1 }, (_, offset) =>
        getLocalDayOption(anchorYear, anchorMonth, anchorDay, offset),
      ),
    [anchorYear, anchorMonth, anchorDay],
  );

  const activeWindow = useMemo(() => {
    const today = dayChoices[0];
    if (rangeMode === "3d") {
      const startDay = dayChoices[2];
      return {
        startDate: startDay.dateStr,
        endDate: today.dateStr,
        startTimestamp: startDay.startTs,
        endTimestamp: today.endTs,
        rangePrefix: "近 3 天",
        windowCaption: `${startDay.monthDay} ~ ${today.monthDay}`,
      };
    }
    if (rangeMode === "7d") {
      const startDay = dayChoices[MAX_DAY_OFFSET];
      return {
        startDate: startDay.dateStr,
        endDate: today.dateStr,
        startTimestamp: startDay.startTs,
        endTimestamp: today.endTs,
        rangePrefix: "近 7 天",
        windowCaption: `${startDay.monthDay} ~ ${today.monthDay}`,
      };
    }
    const clampedOffset = Math.min(
      Math.max(selectedDayOffset, 0),
      MAX_DAY_OFFSET,
    );
    const targetDay = dayChoices[clampedOffset];
    const rangeLabel =
      clampedOffset === 0
        ? "今日"
        : clampedOffset === 1
          ? "昨日"
          : targetDay.monthDay;
    return {
      startDate: targetDay.dateStr,
      endDate: targetDay.dateStr,
      startTimestamp: targetDay.startTs,
      endTimestamp: targetDay.endTs,
      rangePrefix: clampedOffset >= 2 ? `${rangeLabel} ` : rangeLabel,
      windowCaption: `${targetDay.monthDay} 00:00 ~ 23:59`,
    };
  }, [dayChoices, rangeMode, selectedDayOffset]);

  const isAuthenticated = Boolean(session?.authenticated);
  const isAccountLoggedIn =
    isAuthenticated && isAccountAuthMode(session?.authMode);
  const isApiKeyMode = isAuthenticated && session?.authMode === "api_key";
  const canQuerySiteUsage = isAccountLoggedIn || isApiKeyMode;

  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const usageConsoleUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    isApiKeyMode ? ZHUDONG_SITE_PATHS.keyUsage : ZHUDONG_SITE_PATHS.usage,
  );

  const effectiveTimezone = useMemo(() => resolveLocalTimezone(), []);

  // Primary dashboard aggregate via single cached /api/v1/usage/dashboard/snapshot-v2 (45s cache)
  const snapshotQuery = useZhudongUsageSnapshot(
    {
      startDate: activeWindow.startDate,
      endDate: activeWindow.endDate,
      timezone: effectiveTimezone,
    },
    subTab === "site" && isAccountLoggedIn,
  );

  // Paginated usage logs via /api/v1/usage (or /v1/account/usage in sk- mode)
  const logsQuery = useZhudongLogs(
    {
      page,
      pageSize: 20,
      modelName: appliedModel || undefined,
      tokenName: appliedToken || undefined,
      billingType: billingTypeFilter === "all" ? undefined : billingTypeFilter,
      startDate: activeWindow.startDate,
      endDate: activeWindow.endDate,
      timezone: effectiveTimezone,
      startTimestamp: activeWindow.startTimestamp,
      endTimestamp: activeWindow.endTimestamp,
    },
    subTab === "site" && canQuerySiteUsage,
  );

  const quickKeyBillingQuery = useZhudongQuickKeyBilling(
    subTab === "site" && isApiKeyMode,
  );

  const pricingQuery = useZhudongPricing(
    subTab === "site" && canQuerySiteUsage,
  );

  const subscriptionGroupNames = useMemo(() => {
    const names = new Set<string>();
    for (const g of pricingQuery.data?.groups ?? []) {
      const bt = g.billingType?.trim().toLowerCase() ?? "";
      const st = g.subscriptionType?.trim().toLowerCase() ?? "";
      if (g.isSubscription || bt === "subscription" || st === "subscription") {
        const trimmed = g.name?.trim();
        if (trimmed) names.add(trimmed);
      }
    }
    for (const g of quickKeyBillingQuery.data?.accountKey?.groups ?? []) {
      if (g.subscriptionType?.trim().toLowerCase() === "subscription") {
        const trimmed = g.name?.trim();
        if (trimmed) names.add(trimmed);
      }
    }
    return names;
  }, [
    pricingQuery.data?.groups,
    quickKeyBillingQuery.data?.accountKey?.groups,
  ]);

  const items = logsQuery.data?.items ?? [];
  const total = logsQuery.data?.total ?? 0;
  const pageSize = logsQuery.data?.pageSize ?? 20;
  const responsePage = logsQuery.data?.page ?? page;
  const totalPages = Math.max(1, Math.ceil(total / pageSize));
  const summary = logsQuery.data?.summary ?? {
    totalCny: 0,
    totalPromptTokens: 0,
    totalCompletionTokens: 0,
    totalRequests: 0,
    periodCny: null,
    periodTokens: null,
    isPeriodAggregate: false,
  };

  const hasActiveFilter = Boolean(
    appliedModel || appliedToken || billingTypeFilter !== "all",
  );
  const snapshot =
    isAccountLoggedIn && !hasActiveFilter ? snapshotQuery.data : undefined;
  const snapshotStats = snapshot?.stats;

  const isInitialLoading =
    logsQuery.isLoading && !logsQuery.data && !snapshotStats;
  const isTransitioningRange =
    (logsQuery.isPlaceholderData && logsQuery.isFetching) ||
    (snapshotQuery.isPlaceholderData && snapshotQuery.isFetching);

  const displayCny =
    snapshotStats != null
      ? snapshotStats.actualCostCny
      : (summary.periodCny ?? summary.totalCny);
  const hasSnapshotAggregate = snapshotStats != null;
  const hasPeriodCny = hasSnapshotAggregate || summary.periodCny != null;

  const displayTotalRequests =
    snapshotStats != null ? snapshotStats.totalRequests : total;

  const isSinglePagePeriod =
    (responsePage <= 1 && total <= items.length) || total === 0;
  const hasMultiPagePeriodTokens =
    !hasSnapshotAggregate &&
    !isSinglePagePeriod &&
    summary.periodTokens != null;

  const {
    hasSubscriptionItems,
    allUsageItemsAreSubscription,
    pageSubscriptionEquivalentCny,
  } = useMemo(() => {
    let usageCount = 0;
    let subCount = 0;
    let subEquivCny = 0;
    for (const log of items) {
      if (log.logType !== 2) continue;
      usageCount += 1;
      if (isSubscriptionUsageLog(log, subscriptionGroupNames)) {
        subCount += 1;
        const refCny =
          typeof log.actualCostCny === "number" &&
          Number.isFinite(log.actualCostCny)
            ? log.actualCostCny
            : log.costCny;
        if (Number.isFinite(refCny) && refCny > 0) {
          subEquivCny += refCny;
        }
      }
    }
    return {
      hasSubscriptionItems: subCount > 0,
      allUsageItemsAreSubscription: usageCount > 0 && usageCount === subCount,
      pageSubscriptionEquivalentCny: subEquivCny,
    };
  }, [items, subscriptionGroupNames]);

  const isPureSubscriptionView =
    billingTypeFilter === "subscription" ||
    (billingTypeFilter === "all" &&
      allUsageItemsAreSubscription &&
      isSinglePagePeriod);
  const subscriptionEquivalentTotalCny = hasSnapshotAggregate
    ? snapshotStats.actualCostCny
    : summary.periodCny != null && summary.periodCny > 0
      ? summary.periodCny
      : pageSubscriptionEquivalentCny;

  const topModels = useMemo(() => {
    if (!snapshot?.models || snapshot.models.length === 0) return [];
    return [...snapshot.models]
      .sort(
        (a, b) => b.actualCostCny - a.actualCostCny || b.requests - a.requests,
      )
      .slice(0, 5);
  }, [snapshot?.models]);

  useEffect(() => {
    if (!logsQuery.isPlaceholderData && logsQuery.data && page > totalPages) {
      setPage(totalPages);
    }
  }, [logsQuery.isPlaceholderData, logsQuery.data, page, totalPages]);

  const selectDay = (offset: number) => {
    setAnchorNowMs(Date.now());
    setRangeMode("day");
    setSelectedDayOffset(offset);
    setPage(1);
  };

  const selectMultiDayRange = (mode: "3d" | "7d") => {
    setAnchorNowMs(Date.now());
    setRangeMode(mode);
    setPage(1);
  };

  const handleRefresh = () => {
    const nextNow = Date.now();
    const prevKey = formatLocalDateKey(new Date(anchorNowMs));
    const nextKey = formatLocalDateKey(new Date(nextNow));
    setAnchorNowMs(nextNow);
    if (prevKey !== nextKey) {
      setPage(1);
      return;
    }
    void logsQuery.refetch();
    if (isAccountLoggedIn) {
      void snapshotQuery.refetch();
    } else if (isApiKeyMode) {
      void quickKeyBillingQuery.refetch();
    }
  };

  const handleApplyFilter = (event: React.FormEvent) => {
    event.preventDefault();
    const nextModel = modelInput.trim();
    const nextToken = tokenInput.trim();
    const unchanged =
      page === 1 && nextModel === appliedModel && nextToken === appliedToken;
    setPage(1);
    setAppliedModel(nextModel);
    setAppliedToken(nextToken);
    if (unchanged) {
      handleRefresh();
    }
  };

  const isRefreshing =
    logsQuery.isFetching ||
    (isAccountLoggedIn && snapshotQuery.isFetching) ||
    (isApiKeyMode && quickKeyBillingQuery.isFetching);

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <AppPageHeader
        icon={
          <BarChart3 className="h-5 w-5 text-action-text" strokeWidth={1.7} />
        }
        title="用量中心"
        actions={
          <div className="flex items-center gap-2">
            {canQuerySiteUsage && subTab === "site" && (
              <Button
                type="button"
                variant="quiet"
                size="compact"
                onClick={() => {
                  void settingsApi
                    .openExternal(usageConsoleUrl)
                    .catch((error) => {
                      toast.error("打开官网明细失败", {
                        description: extractErrorMessage(error) || undefined,
                      });
                    });
                }}
              >
                官网明细
                <ExternalLink className="h-3 w-3" />
              </Button>
            )}
            <SegmentedControl<UsageSubTab>
              size="sm"
              aria-label="用量数据源切换"
              value={subTab}
              onValueChange={setSubTab}
              items={[
                { value: "site", label: "站内消费账单", icon: ReceiptText },
                { value: "local", label: "本地代理统计", icon: BarChart3 },
              ]}
            />
          </div>
        }
      />

      {subTab === "local" ? (
        <div className="zd-embedded-usage flex min-h-0 flex-1 flex-col overflow-hidden">
          <Suspense
            fallback={
              <div className="flex flex-1 items-center justify-center gap-2 text-caption text-fg-2">
                <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                正在加载本地用量统计面板...
              </div>
            }
          >
            <UsagePage embedded onOpenRoutingSettings={onOpenRouting} />
          </Suspense>
        </div>
      ) : (
        <div
          id="main-content"
          className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-stable px-6 pb-10 pt-5"
        >
          <div className="mx-auto flex w-full max-w-[1060px] flex-col gap-5">
            {!canQuerySiteUsage ? (
              <div className="zd-card flex flex-col items-center justify-center gap-3 rounded-panel p-10 text-center">
                <span className="flex h-12 w-12 items-center justify-center rounded-full bg-action-soft text-action-text">
                  <KeyRound className="h-5 w-5" />
                </span>
                <div className="space-y-1">
                  <h3 className="m-0 text-section text-fg-1">
                    登录后即可查看站内真实人民币计费账单
                  </h3>
                  <p className="m-0 max-w-md text-caption text-fg-2">
                    站内消费账单直接同步 Sub2API{" "}
                    <span className="font-mono">/api/v1/usage</span> 1:1
                    人民币实扣明细（也支持单 Key{" "}
                    <span className="font-mono">sk-</span> 极速自查{" "}
                    <span className="font-mono">/v1/account/usage</span>
                    ）；未登录时您也可以切换到右上角「本地代理统计」查看本机会话日志。
                  </p>
                </div>
                <div className="flex items-center gap-2 pt-1">
                  <Button type="button" variant="solid" onClick={onOpenLogin}>
                    立即登录 / 绑定密钥
                  </Button>
                  <Button
                    type="button"
                    variant="neutral"
                    onClick={() => setSubTab("local")}
                  >
                    查看本地代理统计
                  </Button>
                </div>
              </div>
            ) : (
              <>
                {/* sk- Quick Mode Notice Banner */}
                {isApiKeyMode && (
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-panel border border-[var(--zd-brand-border)] bg-action-soft/60 px-4 py-2.5 text-[12.5px]">
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="font-semibold text-fg-1">
                        单 Key 极速模式用量自查（
                        <span className="font-mono">
                          {session?.quickApiKeyMasked || "sk-..."}
                        </span>
                        ）
                      </div>
                      <div className="text-caption text-fg-2">
                        当前通过{" "}
                        <span className="font-mono">/v1/account/usage</span>{" "}
                        拉取该密钥实时消耗明细
                        {quickKeyBillingQuery.data?.accountKey
                          ? `；累计已用 ${formatCny(quickKeyBillingQuery.data.accountKey.quotaUsedCny, 2)}`
                          : ""}
                        。登录完整账户可查看全账户聚合快照与多密钥汇总。
                      </div>
                    </div>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={onOpenLogin}
                    >
                      切换完整账户登录
                    </Button>
                  </div>
                )}

                {/* Date Range & 7-Day Switcher */}
                <div className="zd-card rounded-panel p-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2.5">
                    <div className="flex flex-wrap items-center gap-2.5">
                      <span className="inline-flex items-center gap-1.5 text-caption font-medium text-fg-2">
                        <CalendarDays className="h-3.5 w-3.5 text-action-text" />
                        账单时间范围
                      </span>
                      <div
                        role="group"
                        aria-label="快捷时间范围"
                        className="inline-flex flex-wrap items-center gap-1 rounded-[8px] bg-subtle p-[3px]"
                      >
                        {(
                          [
                            {
                              key: "today",
                              label: "今天",
                              active:
                                rangeMode === "day" && selectedDayOffset === 0,
                              onClick: () => selectDay(0),
                            },
                            {
                              key: "yesterday",
                              label: "昨天",
                              active:
                                rangeMode === "day" && selectedDayOffset === 1,
                              onClick: () => selectDay(1),
                            },
                            {
                              key: "3d",
                              label: "近 3 天",
                              active: rangeMode === "3d",
                              onClick: () => selectMultiDayRange("3d"),
                            },
                            {
                              key: "7d",
                              label: "近 7 天",
                              active: rangeMode === "7d",
                              onClick: () => selectMultiDayRange("7d"),
                            },
                          ] as const
                        ).map((preset) => (
                          <button
                            key={preset.key}
                            type="button"
                            aria-pressed={preset.active}
                            onClick={preset.onClick}
                            className={cn(
                              "h-control-sm rounded-[5px] px-2.5 text-caption font-medium transition-colors",
                              preset.active
                                ? "bg-surface font-semibold text-fg-1 shadow-sm"
                                : "text-fg-2 hover:text-fg-1",
                            )}
                          >
                            {preset.label}
                          </button>
                        ))}
                      </div>
                    </div>
                    <span className="font-mono text-[11.5px] tabular-nums text-fg-3">
                      {activeWindow.windowCaption} ({effectiveTimezone})
                    </span>
                  </div>

                  {/* 7-day individual day selector */}
                  <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t border-border pt-2.5">
                    <span className="mr-1 text-[11.5px] text-fg-3">
                      近 7 天按日查看
                    </span>
                    {dayChoices.map((day) => {
                      const isSelectedDay =
                        rangeMode === "day" && selectedDayOffset === day.offset;
                      const isIncludedInRange =
                        (rangeMode === "3d" && day.offset <= 2) ||
                        (rangeMode === "7d" && day.offset <= MAX_DAY_OFFSET);
                      return (
                        <button
                          key={day.offset}
                          type="button"
                          title={day.fullDate}
                          aria-pressed={isSelectedDay}
                          onClick={() => selectDay(day.offset)}
                          className={cn(
                            "rounded-control border px-2.5 py-1 font-mono text-[11.5px] tabular-nums transition-colors",
                            isSelectedDay
                              ? "border-action bg-action-soft font-semibold text-action-text"
                              : isIncludedInRange
                                ? "border-border-strong bg-selected text-fg-1 hover:border-action hover:bg-action-soft hover:text-action-text"
                                : "border-border bg-surface text-fg-2 hover:border-border-strong hover:bg-subtle hover:text-fg-1",
                          )}
                        >
                          {day.chipLabel}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Summary KPI row (backed by single cached snapshot-v2 when unfiltered) */}
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Coins className="h-3.5 w-3.5 text-action-text" />
                      {isPureSubscriptionView || billingTypeFilter === "balance"
                        ? `${activeWindow.rangePrefix}钱包实扣 (CNY)`
                        : hasSubscriptionItems
                          ? `${activeWindow.rangePrefix}消费 / 折算 (CNY)`
                          : `${activeWindow.rangePrefix}实扣金额 (CNY)`}
                    </div>
                    <div
                      className={cn(
                        "mt-1.5 flex items-center gap-2 text-[22px] font-bold leading-tight tabular-nums text-fg-1 transition-opacity",
                        !logsQuery.isError &&
                          isTransitioningRange &&
                          "opacity-60",
                      )}
                    >
                      {logsQuery.isError && !hasSnapshotAggregate ? (
                        "—"
                      ) : isPureSubscriptionView ? (
                        <>
                          <span>¥0.0000</span>
                          <span className="inline-flex items-center rounded-[5px] bg-success-soft px-1.5 py-0.5 font-sans text-[11px] font-semibold text-success-text">
                            套餐免扣
                          </span>
                        </>
                      ) : (
                        formatCny(displayCny, 4)
                      )}
                    </div>
                    <div
                      className={cn(
                        "mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px]",
                        logsQuery.isError && !hasSnapshotAggregate
                          ? "text-danger-text"
                          : "text-fg-3",
                      )}
                    >
                      {logsQuery.isError && !hasSnapshotAggregate ? (
                        "拉取失败"
                      ) : isInitialLoading ? (
                        "统计加载中..."
                      ) : isPureSubscriptionView ? (
                        <span>
                          套餐抵扣折算{" "}
                          {formatCny(subscriptionEquivalentTotalCny, 4)}
                          （不扣钱包余额）
                        </span>
                      ) : billingTypeFilter === "balance" ? (
                        <span>
                          {hasPeriodCny
                            ? "仅统计钱包余额实扣（全区间汇总）"
                            : "仅统计钱包余额实扣（当前页合计）"}
                        </span>
                      ) : hasSubscriptionItems ? (
                        <>
                          <span>含套餐抵扣折算（套餐调用不扣余额）</span>
                          <button
                            type="button"
                            onClick={() => {
                              setBillingTypeFilter("balance");
                              setPage(1);
                            }}
                            className="font-medium text-action-text underline-offset-2 hover:underline"
                          >
                            仅看钱包实扣
                          </button>
                        </>
                      ) : hasSnapshotAggregate ? (
                        snapshotStats.totalCostCny >
                        snapshotStats.actualCostCny + 0.0001 ? (
                          `快照聚合 · 原价 ${formatCny(snapshotStats.totalCostCny, 4)}`
                        ) : (
                          "全区间聚合快照（1:1 实扣）"
                        )
                      ) : hasPeriodCny ? (
                        "全区间汇总"
                      ) : (
                        "当前页合计"
                      )}
                    </div>
                  </div>
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Cpu className="h-3.5 w-3.5 text-action-text" />
                      {activeWindow.rangePrefix}总 Token
                    </div>
                    {logsQuery.isError && !hasSnapshotAggregate ? (
                      <>
                        <div className="mt-1.5 text-[22px] font-bold leading-tight tabular-nums text-fg-1">
                          —
                        </div>
                        <div className="mt-1 text-[11px] text-danger-text">
                          拉取失败
                        </div>
                      </>
                    ) : hasSnapshotAggregate ? (
                      <>
                        <div
                          className={cn(
                            "mt-1.5 text-[22px] font-bold leading-tight tabular-nums text-fg-1 transition-opacity",
                            isTransitioningRange && "opacity-60",
                          )}
                        >
                          {snapshotStats.totalTokens.toLocaleString()}
                        </div>
                        <div className="mt-1 text-[11px] tabular-nums text-fg-3">
                          入 {snapshotStats.inputTokens.toLocaleString()} / 出{" "}
                          {snapshotStats.outputTokens.toLocaleString()}
                          {snapshotStats.cacheReadTokens > 0
                            ? ` / 缓存读 ${snapshotStats.cacheReadTokens.toLocaleString()}`
                            : ""}
                        </div>
                      </>
                    ) : hasMultiPagePeriodTokens ? (
                      <>
                        <div
                          className={cn(
                            "mt-1.5 text-[22px] font-bold leading-tight tabular-nums text-fg-1 transition-opacity",
                            isTransitioningRange && "opacity-60",
                          )}
                        >
                          {(summary.periodTokens ?? 0).toLocaleString()}
                        </div>
                        <div className="mt-1 text-[11px] tabular-nums text-fg-3">
                          本页 入 {summary.totalPromptTokens.toLocaleString()} /
                          出 {summary.totalCompletionTokens.toLocaleString()}
                        </div>
                      </>
                    ) : (
                      <>
                        <div
                          className={cn(
                            "mt-1.5 text-[18px] font-bold leading-tight tabular-nums text-fg-1 transition-opacity",
                            isTransitioningRange && "opacity-60",
                          )}
                        >
                          {summary.totalPromptTokens.toLocaleString()}{" "}
                          <span className="text-caption font-normal text-fg-3">
                            /
                          </span>{" "}
                          {summary.totalCompletionTokens.toLocaleString()}
                        </div>
                        <div className="mt-1 text-[11px] text-fg-3">
                          {isInitialLoading
                            ? "统计加载中..."
                            : isSinglePagePeriod
                              ? "输入 / 输出 · 全区间精确统计"
                              : "本页输入 / 输出"}
                        </div>
                      </>
                    )}
                  </div>
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Clock className="h-3.5 w-3.5 text-action-text" />
                      {activeWindow.rangePrefix}调用次数
                    </div>
                    <div
                      className={cn(
                        "mt-1.5 text-[22px] font-bold leading-tight tabular-nums text-fg-1 transition-opacity",
                        !logsQuery.isError &&
                          isTransitioningRange &&
                          "opacity-60",
                      )}
                    >
                      {logsQuery.isError && !hasSnapshotAggregate
                        ? "—"
                        : displayTotalRequests.toLocaleString()}
                    </div>
                    <div
                      className={cn(
                        "mt-1 text-[11px] tabular-nums",
                        logsQuery.isError && !hasSnapshotAggregate
                          ? "text-danger-text"
                          : "font-mono text-fg-3",
                      )}
                    >
                      {logsQuery.isError && !hasSnapshotAggregate
                        ? "拉取失败"
                        : snapshotStats && snapshotStats.avgDurationMs > 0
                          ? `平均耗时 ${(snapshotStats.avgDurationMs / 1000).toFixed(2)}s`
                          : activeWindow.windowCaption}
                    </div>
                  </div>
                </div>

                {/* Top Models Snapshot Breakdown (from cached snapshot-v2) */}
                {topModels.length > 0 && (
                  <div className="zd-card space-y-2 rounded-panel p-3.5">
                    <div className="flex items-center justify-between text-caption">
                      <span className="inline-flex items-center gap-1.5 font-semibold text-fg-1">
                        <Layers className="h-3.5 w-3.5 text-action-text" />
                        {hasSubscriptionItems
                          ? `${activeWindow.rangePrefix}热门模型消费 / 折算分布`
                          : `${activeWindow.rangePrefix}热门模型实扣分布`}
                      </span>
                      <span className="text-[11px] text-fg-3">
                        {hasSubscriptionItems
                          ? "含套餐抵扣折算（不扣余额） · 点击模型快速筛选"
                          : "点击模型可快速筛选下方明细"}
                      </span>
                    </div>
                    <div className="flex flex-wrap gap-2">
                      {topModels.map((m) => (
                        <button
                          key={m.model}
                          type="button"
                          onClick={() => {
                            setModelInput(m.model);
                            setAppliedModel(m.model);
                            setPage(1);
                          }}
                          className="inline-flex items-center gap-2 rounded-control border border-border bg-surface px-2.5 py-1.5 text-[12px] transition-colors hover:border-[var(--zd-brand-border)] hover:bg-action-soft/40"
                        >
                          <span className="font-mono font-medium text-fg-1">
                            {m.model}
                          </span>
                          <span className="font-mono text-[11px] tabular-nums text-fg-3">
                            {m.requests.toLocaleString()} 次
                          </span>
                          <span className="font-mono text-[11.5px] font-semibold tabular-nums text-action-text">
                            {formatCny(m.actualCostCny, 4)}
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* Filter Bar */}
                <form
                  onSubmit={handleApplyFilter}
                  className="zd-card flex flex-wrap items-center gap-2.5 rounded-panel p-3"
                >
                  <div className="relative min-w-[180px] flex-1">
                    <Search className="pointer-events-none absolute start-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-3" />
                    <Input
                      value={modelInput}
                      onChange={(e) => setModelInput(e.target.value)}
                      placeholder="按模型名筛选（如 claude-sonnet-5-5）"
                      className="ps-8 font-mono text-[12.5px]"
                    />
                  </div>
                  {isAccountLoggedIn && (
                    <Input
                      value={tokenInput}
                      onChange={(e) => setTokenInput(e.target.value)}
                      placeholder="按密钥名称筛选"
                      className="w-[180px] text-[12.5px]"
                    />
                  )}
                  <div
                    role="group"
                    aria-label="计费类型筛选"
                    className="inline-flex items-center gap-0.5 rounded-[8px] bg-subtle p-[3px]"
                  >
                    {(
                      [
                        { value: "all", label: "全部" },
                        { value: "balance", label: "钱包余额" },
                        { value: "subscription", label: "套餐抵扣" },
                      ] as const
                    ).map((opt) => {
                      const active = billingTypeFilter === opt.value;
                      return (
                        <button
                          key={opt.value}
                          type="button"
                          aria-pressed={active}
                          onClick={() => {
                            setBillingTypeFilter(opt.value);
                            setPage(1);
                          }}
                          className={cn(
                            "h-control-sm rounded-[5px] px-2 text-caption font-medium transition-colors",
                            active
                              ? "bg-surface font-semibold text-fg-1 shadow-sm"
                              : "text-fg-2 hover:text-fg-1",
                          )}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                  <Button type="submit" variant="solid" size="compact">
                    筛选
                  </Button>
                  {hasActiveFilter && (
                    <Button
                      type="button"
                      variant="quiet"
                      size="compact"
                      onClick={() => {
                        setModelInput("");
                        setTokenInput("");
                        setAppliedModel("");
                        setAppliedToken("");
                        setBillingTypeFilter("all");
                        setPage(1);
                      }}
                    >
                      清空筛选
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    disabled={isRefreshing}
                    onClick={handleRefresh}
                  >
                    <RefreshCw
                      className={cn(
                        "h-3.5 w-3.5",
                        isRefreshing && "animate-spin",
                      )}
                    />
                    刷新
                  </Button>
                </form>

                {/* Table */}
                <div className="zd-card overflow-hidden rounded-panel">
                  <div className="overflow-x-auto">
                    <table className="w-full border-collapse text-left text-[12.5px]">
                      <thead>
                        <tr className="border-b border-border bg-muted/60 text-fg-2">
                          <th className="px-4 py-2.5 font-semibold">时间</th>
                          <th className="px-4 py-2.5 font-semibold">模型</th>
                          <th className="px-4 py-2.5 font-semibold">
                            密钥 / 分组
                          </th>
                          <th className="px-4 py-2.5 text-right font-semibold">
                            Token (入 / 出)
                          </th>
                          <th className="px-4 py-2.5 text-right font-semibold">
                            缓存率
                          </th>
                          <th className="px-4 py-2.5 text-right font-semibold">
                            耗时
                          </th>
                          <th className="px-4 py-2.5 text-right font-semibold">
                            消耗金额
                          </th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-border">
                        {logsQuery.isLoading ? (
                          <tr>
                            <td
                              colSpan={7}
                              className="px-4 py-10 text-center text-fg-2"
                            >
                              <span className="inline-flex items-center gap-2">
                                <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                                正在拉取站内调用明细...
                              </span>
                            </td>
                          </tr>
                        ) : logsQuery.isError ? (
                          <tr>
                            <td colSpan={7} className="px-4 py-10 text-center">
                              <div className="mx-auto flex max-w-md flex-col items-center gap-2.5">
                                <span className="flex h-10 w-10 items-center justify-center rounded-full bg-danger-soft text-danger-text">
                                  <AlertTriangle className="h-4 w-4" />
                                </span>
                                <div className="text-body font-semibold text-fg-1">
                                  拉取站内账单明细失败
                                </div>
                                <div className="text-caption text-danger-text">
                                  {extractErrorMessage(logsQuery.error) ||
                                    "请检查网络连接或确认登录会话是否有效"}
                                </div>
                                <div className="flex items-center gap-2 pt-1">
                                  <Button
                                    type="button"
                                    variant="neutral"
                                    size="compact"
                                    disabled={isRefreshing}
                                    onClick={handleRefresh}
                                  >
                                    <RefreshCw
                                      className={cn(
                                        "h-3.5 w-3.5",
                                        isRefreshing && "animate-spin",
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
                            </td>
                          </tr>
                        ) : items.length === 0 ? (
                          <tr>
                            <td
                              colSpan={7}
                              className="px-4 py-10 text-center text-fg-3"
                            >
                              {hasActiveFilter
                                ? "当前时间范围内暂无符合筛选条件的调用记录"
                                : `${activeWindow.rangePrefix}暂无站内调用记录`}
                            </td>
                          </tr>
                        ) : (
                          items.map((log) => {
                            const cacheRead = Math.max(
                              0,
                              log.cacheReadTokens ?? 0,
                            );
                            const cacheWrite = Math.max(
                              0,
                              log.cacheCreationTokens ?? 0,
                            );
                            const cacheTooltip = buildLogCacheTooltip(log);
                            const logTypeMeta = getLogTypeMeta(log.logType);
                            const trimmedContent = log.content?.trim() ?? "";
                            const primaryModelText = log.modelName?.trim()
                              ? log.modelName
                              : logTypeMeta
                                ? trimmedContent &&
                                  trimmedContent !== logTypeMeta.label
                                  ? trimmedContent
                                  : ""
                                : "—";
                            const isSubscription =
                              log.logType === 2 &&
                              isSubscriptionUsageLog(
                                log,
                                subscriptionGroupNames,
                              );
                            const actualCny =
                              typeof log.actualCostCny === "number" &&
                              Number.isFinite(log.actualCostCny)
                                ? log.actualCostCny
                                : log.costCny;
                            const standardCny =
                              typeof log.totalCostCny === "number" &&
                              Number.isFinite(log.totalCostCny)
                                ? log.totalCostCny
                                : actualCny;
                            const costTooltip = isSubscription
                              ? actualCny > 0
                                ? `套餐抵扣（不扣钱包余额） · 参考折算 ${formatCny(actualCny, 4)}`
                                : "套餐抵扣（不扣钱包余额）"
                              : log.logType === 2 &&
                                  standardCny > actualCny + 0.00005
                                ? `实扣 ${formatCny(actualCny, 4)} · 原价 ${formatCny(standardCny, 4)}`
                                : undefined;
                            const durationTooltip =
                              log.firstTokenMs != null && log.firstTokenMs > 0
                                ? `首字延迟 TTFT: ${Math.round(log.firstTokenMs)}ms`
                                : undefined;
                            return (
                              <tr
                                key={log.id}
                                className="transition-colors hover:bg-muted/40"
                              >
                                <td className="whitespace-nowrap px-4 py-2.5 font-mono text-[12px] tabular-nums text-fg-2">
                                  {formatTimestamp(log.createdAt)}
                                </td>
                                <td className="px-4 py-2.5 font-mono font-medium text-fg-1">
                                  <div className="flex flex-wrap items-center gap-1.5">
                                    {logTypeMeta && (
                                      <span
                                        className={cn(
                                          "inline-flex shrink-0 items-center rounded-[5px] px-1.5 py-0.5 font-sans text-[10.5px] font-semibold",
                                          logTypeMeta.badgeClass,
                                        )}
                                      >
                                        {logTypeMeta.label}
                                      </span>
                                    )}
                                    {primaryModelText && (
                                      <span
                                        className={cn(
                                          !log.modelName?.trim() &&
                                            "font-sans text-[12px] font-normal text-fg-2",
                                        )}
                                      >
                                        {primaryModelText}
                                      </span>
                                    )}
                                  </div>
                                </td>
                                <td className="px-4 py-2.5">
                                  <div className="text-fg-1">
                                    {log.tokenName || "—"}
                                  </div>
                                  {(log.group || isSubscription) && (
                                    <div className="mt-0.5 flex flex-wrap items-center gap-1 text-[11px] text-fg-3">
                                      {log.group && <span>{log.group}</span>}
                                      {isSubscription && (
                                        <span className="inline-flex items-center rounded-[4px] bg-success-soft px-1 py-px text-[10px] font-medium text-success-text">
                                          套餐抵扣
                                        </span>
                                      )}
                                    </div>
                                  )}
                                </td>
                                <td className="whitespace-nowrap px-4 py-2.5 text-right font-mono tabular-nums text-fg-2">
                                  <div>
                                    {log.promptTokens.toLocaleString()} /{" "}
                                    {log.completionTokens.toLocaleString()}
                                  </div>
                                  {(cacheRead > 0 || cacheWrite > 0) && (
                                    <div className="mt-0.5 text-[11px] text-fg-3">
                                      {cacheRead > 0 && (
                                        <span>
                                          缓存↓ {cacheRead.toLocaleString()}
                                        </span>
                                      )}
                                      {cacheRead > 0 && cacheWrite > 0 && (
                                        <span className="mx-1">·</span>
                                      )}
                                      {cacheWrite > 0 && (
                                        <span>
                                          ↑ {cacheWrite.toLocaleString()}
                                        </span>
                                      )}
                                    </div>
                                  )}
                                </td>
                                <td
                                  className="whitespace-nowrap px-4 py-2.5 text-right font-mono text-[12px] tabular-nums"
                                  title={cacheTooltip}
                                >
                                  <span
                                    className={getCacheHitRateClass(
                                      log.cacheHitRate,
                                    )}
                                  >
                                    {formatLogCacheHitRate(log.cacheHitRate)}
                                  </span>
                                </td>
                                <td
                                  className="whitespace-nowrap px-4 py-2.5 text-right font-mono tabular-nums text-fg-2"
                                  title={durationTooltip}
                                >
                                  {formatDurationCell(log)}
                                </td>
                                <td
                                  className={cn(
                                    "whitespace-nowrap px-4 py-2.5 text-right font-mono font-semibold tabular-nums",
                                    log.logType === 1
                                      ? "text-success-text"
                                      : isSubscription
                                        ? "text-fg-2"
                                        : log.logType === 2
                                          ? "text-action-text"
                                          : "text-fg-3",
                                  )}
                                  title={costTooltip}
                                >
                                  {log.logType === 1 ? (
                                    `+${formatCny(Math.abs(actualCny), 4)}`
                                  ) : isSubscription ? (
                                    <div className="inline-flex flex-col items-end">
                                      <span className="inline-flex items-center gap-1.5">
                                        <span className="inline-flex items-center rounded-[5px] bg-success-soft px-1.5 py-0.5 font-sans text-[10.5px] font-semibold text-success-text">
                                          套餐免扣
                                        </span>
                                        <span>¥0.00</span>
                                      </span>
                                      {actualCny > 0 && (
                                        <span className="mt-0.5 font-mono text-[11px] font-normal text-fg-3">
                                          折算 {formatCny(actualCny, 4)}
                                        </span>
                                      )}
                                    </div>
                                  ) : log.logType === 2 ? (
                                    formatCny(actualCny, 4)
                                  ) : actualCny > 0 ? (
                                    formatCny(actualCny, 4)
                                  ) : (
                                    "—"
                                  )}
                                </td>
                              </tr>
                            );
                          })
                        )}
                      </tbody>
                    </table>
                  </div>

                  {/* Pagination Footer */}
                  <div className="flex items-center justify-between border-t border-border bg-muted/40 px-4 py-2.5 text-caption text-fg-2">
                    <span>
                      第 {page} / {totalPages} 页 · 共 {total} 条
                    </span>
                    <div className="flex items-center gap-1.5">
                      <Button
                        type="button"
                        variant="neutral"
                        size="compact"
                        disabled={page <= 1 || logsQuery.isFetching}
                        onClick={() => setPage((p) => Math.max(1, p - 1))}
                      >
                        <ChevronLeft className="h-3.5 w-3.5" />
                        上一页
                      </Button>
                      <Button
                        type="button"
                        variant="neutral"
                        size="compact"
                        disabled={page >= totalPages || logsQuery.isFetching}
                        onClick={() =>
                          setPage((p) => Math.min(totalPages, p + 1))
                        }
                      >
                        下一页
                        <ChevronRight className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>
                </div>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
