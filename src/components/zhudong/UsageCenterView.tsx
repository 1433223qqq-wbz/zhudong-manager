import { lazy, Suspense, useEffect, useState } from "react";
import {
  AlertTriangle,
  BarChart3,
  ChevronLeft,
  ChevronRight,
  Clock,
  Coins,
  Cpu,
  KeyRound,
  Loader2,
  ReceiptText,
  RefreshCw,
  Search,
} from "lucide-react";
import { formatCny } from "@/lib/api/zhudong";
import { useZhudongLogs, useZhudongSession } from "@/hooks/useZhudong";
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

interface UsageCenterViewProps {
  onOpenLogin: () => void;
  onOpenRouting: () => void;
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

export function UsageCenterView({
  onOpenLogin,
  onOpenRouting,
}: UsageCenterViewProps) {
  const [subTab, setSubTab] = useState<UsageSubTab>("site");
  const [page, setPage] = useState(1);
  const [modelInput, setModelInput] = useState("");
  const [tokenInput, setTokenInput] = useState("");
  const [appliedModel, setAppliedModel] = useState("");
  const [appliedToken, setAppliedToken] = useState("");

  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;

  // Reset pagination & search filters whenever user / auth mode changes
  useEffect(() => {
    setPage(1);
    setModelInput("");
    setTokenInput("");
    setAppliedModel("");
    setAppliedToken("");
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);
  const isAccountLoggedIn =
    Boolean(session?.authenticated) &&
    (session?.authMode === "web_session" ||
      session?.authMode === "access_token");
  const isApiKeyMode =
    Boolean(session?.authenticated) && session?.authMode === "api_key";

  const logsQuery = useZhudongLogs(
    {
      page,
      pageSize: 20,
      modelName: appliedModel || undefined,
      tokenName: appliedToken || undefined,
    },
    subTab === "site" && isAccountLoggedIn,
  );

  const items = logsQuery.data?.items ?? [];
  const total = logsQuery.data?.total ?? 0;
  const pageSize = logsQuery.data?.pageSize ?? 20;
  const totalPages = Math.max(1, Math.ceil(total / pageSize));
  const summary = logsQuery.data?.summary ?? {
    totalCny: 0,
    totalPromptTokens: 0,
    totalCompletionTokens: 0,
    totalRequests: 0,
  };

  useEffect(() => {
    if (!logsQuery.isPlaceholderData && logsQuery.data && page > totalPages) {
      setPage(totalPages);
    }
  }, [logsQuery.isPlaceholderData, logsQuery.data, page, totalPages]);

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
      void logsQuery.refetch();
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <AppPageHeader
        icon={
          <BarChart3 className="h-5 w-5 text-action-text" strokeWidth={1.7} />
        }
        title="用量中心"
        actions={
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
            {!isAccountLoggedIn ? (
              <div className="zd-card flex flex-col items-center justify-center gap-3 rounded-panel p-10 text-center">
                <span className="flex h-12 w-12 items-center justify-center rounded-full bg-action-soft text-action-text">
                  <KeyRound className="h-5 w-5" />
                </span>
                <div className="space-y-1">
                  <h3 className="m-0 text-section text-fg-1">
                    {isApiKeyMode
                      ? "单 Key 极速模式暂不支持查看站内消费账单"
                      : "登录后即可查看站内真实计费账单"}
                  </h3>
                  <p className="m-0 max-w-md text-caption text-fg-2">
                    {isApiKeyMode ? (
                      <>
                        当前处于单 Key 极速模式，站内消费账单{" "}
                        <span className="font-mono">/api/log/self</span>{" "}
                        需使用完整诛冬账户（网页登录或 Access
                        Token）认证后才可拉取；您也可以切换到右上角「本地代理统计」查看本机会话日志。
                      </>
                    ) : (
                      <>
                        站内消费账单直接同步{" "}
                        <span className="font-mono">/api/log/self</span>{" "}
                        精确扣费明细；未登录时您也可以切换到右上角「本地代理统计」查看本机会话日志。
                      </>
                    )}
                  </p>
                </div>
                <div className="flex items-center gap-2 pt-1">
                  <Button type="button" variant="solid" onClick={onOpenLogin}>
                    {isApiKeyMode ? "切换为完整账户登录" : "立即登录账户"}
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
                {/* Summary KPI row */}
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Coins className="h-3.5 w-3.5 text-action-text" />
                      本页消耗金额
                    </div>
                    <div className="mt-1.5 text-[22px] font-bold tabular-nums text-fg-1">
                      {formatCny(summary.totalCny, 4)}
                    </div>
                  </div>
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Cpu className="h-3.5 w-3.5 text-action-text" />
                      本页总 Token（输入 / 输出）
                    </div>
                    <div className="mt-1.5 text-[18px] font-bold tabular-nums text-fg-1">
                      {summary.totalPromptTokens.toLocaleString()}{" "}
                      <span className="text-caption font-normal text-fg-3">
                        /
                      </span>{" "}
                      {summary.totalCompletionTokens.toLocaleString()}
                    </div>
                  </div>
                  <div className="zd-card rounded-panel p-4">
                    <div className="flex items-center gap-1.5 text-caption text-fg-2">
                      <Clock className="h-3.5 w-3.5 text-action-text" />
                      账单总记录数
                    </div>
                    <div className="mt-1.5 text-[22px] font-bold tabular-nums text-fg-1">
                      {total.toLocaleString()}
                    </div>
                  </div>
                </div>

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
                  <Input
                    value={tokenInput}
                    onChange={(e) => setTokenInput(e.target.value)}
                    placeholder="按密钥名称筛选"
                    className="w-[180px] text-[12.5px]"
                  />
                  <Button type="submit" variant="solid" size="compact">
                    筛选
                  </Button>
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    disabled={logsQuery.isFetching}
                    onClick={() => void logsQuery.refetch()}
                  >
                    <RefreshCw
                      className={cn(
                        "h-3.5 w-3.5",
                        logsQuery.isFetching && "animate-spin",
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
                              colSpan={6}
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
                            <td colSpan={6} className="px-4 py-10 text-center">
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
                                    disabled={logsQuery.isFetching}
                                    onClick={() => void logsQuery.refetch()}
                                  >
                                    <RefreshCw
                                      className={cn(
                                        "h-3.5 w-3.5",
                                        logsQuery.isFetching && "animate-spin",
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
                              colSpan={6}
                              className="px-4 py-10 text-center text-fg-3"
                            >
                              暂无符合条件的调用记录
                            </td>
                          </tr>
                        ) : (
                          items.map((log) => (
                            <tr
                              key={log.id}
                              className="transition-colors hover:bg-muted/40"
                            >
                              <td className="whitespace-nowrap px-4 py-2.5 font-mono text-[12px] tabular-nums text-fg-2">
                                {formatTimestamp(log.createdAt)}
                              </td>
                              <td className="px-4 py-2.5 font-mono font-medium text-fg-1">
                                {log.modelName}
                              </td>
                              <td className="px-4 py-2.5">
                                <div className="text-fg-1">
                                  {log.tokenName || "—"}
                                </div>
                                {log.group && (
                                  <div className="text-[11px] text-fg-3">
                                    {log.group}
                                  </div>
                                )}
                              </td>
                              <td className="whitespace-nowrap px-4 py-2.5 text-right font-mono tabular-nums text-fg-2">
                                {log.promptTokens.toLocaleString()} /{" "}
                                {log.completionTokens.toLocaleString()}
                              </td>
                              <td className="whitespace-nowrap px-4 py-2.5 text-right font-mono tabular-nums text-fg-2">
                                {log.useTime > 0 ? `${log.useTime}s` : "—"}
                              </td>
                              <td className="whitespace-nowrap px-4 py-2.5 text-right font-mono font-semibold tabular-nums text-action-text">
                                {formatCny(log.costCny, 4)}
                              </td>
                            </tr>
                          ))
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
