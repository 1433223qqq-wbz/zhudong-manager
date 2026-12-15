import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  ArrowRight,
  Copy,
  Gauge,
  Loader2,
  RefreshCw,
  Search,
  Sparkles,
  Wifi,
} from "lucide-react";
import { toast } from "@/lib/toast";
import type { AppId } from "@/lib/api/types";
import { zhudongApi } from "@/lib/api/zhudong";
import {
  computeEffectiveModelPrice,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
  ZHUDONG_SITE_ORIGIN,
} from "@/config/zhudongCatalog";
import {
  useZhudongPricing,
  useZhudongProbeApiKey,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongTokens,
} from "@/hooks/useZhudong";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { copyText } from "@/lib/clipboard";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

interface ModelsAndSpeedViewProps {
  onJumpToApp: (appId: AppId) => void;
}

const BASE_VENDORS = [
  "全部",
  "Anthropic",
  "OpenAI",
  "DeepSeek",
  "智谱 GLM",
  "Moonshot Kimi",
] as const;

const EXTRA_VENDOR_ORDER = [
  "MiniMax",
  "诛冬",
  "Google",
  "xAI",
  "通义千问",
] as const;

const fallbackGroupMeta = new Map(
  ZHUDONG_FALLBACK_GROUPS.map((g) => [g.name, g]),
);
const fallbackModelMeta = new Map(
  ZHUDONG_FALLBACK_MODELS.map((m) => [m.id, m]),
);

function inferVendorFromModelId(id: string, liveVendor?: string): string {
  if (liveVendor && liveVendor.trim()) return liveVendor.trim();
  if (id.includes("诛冬")) return "诛冬";
  const lower = id.toLowerCase();
  if (lower.startsWith("claude")) return "Anthropic";
  if (
    lower.startsWith("gpt") ||
    lower.startsWith("o1") ||
    lower.startsWith("o3") ||
    lower.startsWith("o4")
  ) {
    return "OpenAI";
  }
  if (lower.includes("deepseek")) return "DeepSeek";
  if (lower.includes("glm")) return "智谱 GLM";
  if (lower.includes("kimi") || lower.includes("moonshot")) {
    return "Moonshot Kimi";
  }
  if (lower.startsWith("gemini")) return "Google";
  if (lower.startsWith("grok")) return "xAI";
  if (lower.startsWith("qwen")) return "通义千问";
  if (lower.includes("minimax") || lower.startsWith("abab")) {
    return "MiniMax";
  }
  return "其他";
}

function formatModelPrice(price: number): string {
  if (!Number.isFinite(price) || price <= 0) return "¥0.00";
  const rounded = Math.round((price + Number.EPSILON) * 1_000_000) / 1_000_000;
  const trimmed = rounded.toFixed(5).replace(/0+$/, "");
  const dotIdx = trimmed.indexOf(".");
  const decimals = dotIdx === -1 ? 0 : trimmed.length - dotIdx - 1;
  if (decimals <= 2) {
    return `¥${rounded.toFixed(2)}`;
  }
  return `¥${trimmed}`;
}

function formatRatioShort(ratio: number): string {
  const rounded = Math.round((ratio + Number.EPSILON) * 10_000) / 10_000;
  const trimmed = rounded.toFixed(4).replace(/0+$/, "");
  const dotIdx = trimmed.indexOf(".");
  const decimals = dotIdx === -1 ? 0 : trimmed.length - dotIdx - 1;
  return decimals <= 2 ? `${rounded.toFixed(2)}x` : `${trimmed}x`;
}

function guessTargetAppForVendor(vendor: string): AppId {
  if (vendor === "Anthropic") return "claude";
  if (vendor === "OpenAI") return "codex";
  if (vendor === "DeepSeek") return "dsh";
  if (vendor === "Moonshot Kimi") return "kimi";
  if (vendor === "MiniMax" || vendor === "诛冬") return "workbuddy";
  if (vendor === "Google") return "gemini";
  if (vendor === "xAI") return "opencode";
  return "opencode";
}

export function ModelsAndSpeedView({ onJumpToApp }: ModelsAndSpeedViewProps) {
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [vendorFilter, setVendorFilter] = useState<string>("全部");
  const [groupFilter, setGroupFilter] = useState<string>("全部");
  const [speedResult, setSpeedResult] = useState<{
    reachable: boolean;
    siteLatencyMs?: number | null;
    error?: string;
    keyWarning?: string;
    keyLatencyMs?: number | null;
    modelCount?: number;
    checkedAt: string;
  } | null>(null);
  const [isTestingSpeed, setIsTestingSpeed] = useState(false);
  const mountedRef = useRef(true);
  const speedTestingRef = useRef(false);
  const speedTestRunIdRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;

  // Clear per-account speed test results whenever user / auth mode changes
  useEffect(() => {
    speedTestRunIdRef.current += 1;
    speedTestingRef.current = false;
    setIsTestingSpeed(false);
    setSpeedResult(null);
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);
  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: Boolean(session?.authenticated),
  });
  const pricingQuery = useZhudongPricing(true);
  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const probeMutation = useZhudongProbeApiKey();

  const hasLivePricing = pricingQuery.data?.source === "live";
  const hasLiveGroupFilter =
    hasLivePricing ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  // Strictly use live usable groups when synced; fall back to reference catalog offline
  const groups = useMemo(() => {
    const map = new Map<
      string,
      {
        name: string;
        ratio: number;
        ratioText: string;
        note: string;
        highlight: boolean;
      }
    >();

    if (hasLiveGroupFilter && pricingQuery.data) {
      for (const live of pricingQuery.data.groups) {
        if (!live.name || live.usable === false) continue;
        const fallback = fallbackGroupMeta.get(live.name);
        const liveDesc = live.description?.trim() ?? "";
        const numericRatio =
          typeof live.ratio === "number" && Number.isFinite(live.ratio)
            ? live.ratio
            : (fallback?.numericRatio ?? 1);
        const ratioText =
          live.ratioLabel?.trim() ||
          (numericRatio === 0
            ? fallback?.ratioText || "套餐计费"
            : numericRatio > 0
              ? `${numericRatio.toFixed(2)}x`
              : fallback?.ratioText || "标准倍率");
        map.set(live.name, {
          name: live.name,
          ratio: numericRatio,
          ratioText,
          note: liveDesc || fallback?.note || "商业可用线路分组",
          highlight: Boolean(
            live.highlight || (!liveDesc && fallback?.highlight),
          ),
        });
      }
      return Array.from(map.values());
    }

    for (const g of ZHUDONG_FALLBACK_GROUPS) {
      map.set(g.name, {
        name: g.name,
        ratio: g.numericRatio,
        ratioText: g.ratioText,
        note: g.note,
        highlight: g.highlight,
      });
    }
    for (const live of pricingQuery.data?.groups ?? []) {
      if (!live.name) continue;
      const existing = map.get(live.name);
      const liveDesc = live.description?.trim() ?? "";
      const numericRatio =
        typeof live.ratio === "number" && Number.isFinite(live.ratio)
          ? live.ratio
          : (existing?.ratio ?? 1);
      map.set(live.name, {
        name: live.name,
        ratio: numericRatio,
        ratioText:
          live.ratioLabel?.trim() ||
          (numericRatio === 0
            ? existing?.ratioText || "套餐计费"
            : numericRatio > 0
              ? `${numericRatio.toFixed(2)}x`
              : existing?.ratioText || "标准倍率"),
        note: liveDesc || existing?.note || "商业可用线路分组",
        highlight: Boolean(live.highlight || existing?.highlight),
      });
    }
    return Array.from(map.values());
  }, [hasLiveGroupFilter, pricingQuery.data]);

  const groupRatioMap = useMemo(
    () => new Map(groups.map((g) => [g.name, g.ratio])),
    [groups],
  );

  // Strictly use live models when synced; fall back to reference catalog offline
  const models = useMemo(() => {
    const map = new Map<
      string,
      {
        id: string;
        vendor: string;
        protocol: string;
        groups: string[];
        billing: string;
        inPrice: number;
        outPrice: number;
        cacheReadPrice: number | null;
        description: string;
        tag: string;
      }
    >();

    if (hasLivePricing && pricingQuery.data) {
      for (const live of pricingQuery.data.models) {
        if (!live.id) continue;
        const fallback = fallbackModelMeta.get(live.id);
        map.set(live.id, {
          id: live.id,
          vendor: inferVendorFromModelId(
            live.id,
            live.vendor?.trim() || fallback?.vendor,
          ),
          protocol:
            live.protocol?.trim() || fallback?.protocol || "OpenAI Compatible",
          groups: [...live.groups],
          billing: live.billingType || "token",
          inPrice: live.inputPriceCny ?? 0,
          outPrice: live.outputPriceCny ?? 0,
          cacheReadPrice:
            typeof live.cacheReadPriceCny === "number" &&
            Number.isFinite(live.cacheReadPriceCny)
              ? live.cacheReadPriceCny
              : (fallback?.cacheReadPrice ?? null),
          description: live.description?.trim() || fallback?.description || "",
          tag: live.tag?.trim() || fallback?.tag || "",
        });
      }
      return Array.from(map.values());
    }

    for (const m of ZHUDONG_FALLBACK_MODELS) {
      map.set(m.id, {
        id: m.id,
        vendor: m.vendor,
        protocol: m.protocol,
        groups: [...m.groups],
        billing: m.billing,
        inPrice: m.inPrice,
        outPrice: m.outPrice,
        cacheReadPrice: m.cacheReadPrice ?? null,
        description: m.description ?? "",
        tag: m.tag,
      });
    }
    for (const live of pricingQuery.data?.models ?? []) {
      if (!live.id) continue;
      const existing = map.get(live.id);
      if (existing) {
        map.set(live.id, {
          ...existing,
          groups: live.groups.length > 0 ? [...live.groups] : existing.groups,
          billing: live.billingType || existing.billing,
          inPrice:
            live.inputPriceCny > 0 ? live.inputPriceCny : existing.inPrice,
          outPrice:
            live.outputPriceCny > 0 ? live.outputPriceCny : existing.outPrice,
          cacheReadPrice:
            typeof live.cacheReadPriceCny === "number" &&
            Number.isFinite(live.cacheReadPriceCny)
              ? live.cacheReadPriceCny
              : existing.cacheReadPrice,
          description: live.description?.trim() || existing.description,
          tag: live.tag || existing.tag,
        });
      } else {
        map.set(live.id, {
          id: live.id,
          vendor: inferVendorFromModelId(live.id, live.vendor),
          protocol: live.protocol || "OpenAI Compatible",
          groups: live.groups.length > 0 ? [...live.groups] : ["default"],
          billing: live.billingType || "token",
          inPrice: live.inputPriceCny ?? 0,
          outPrice: live.outputPriceCny ?? 0,
          cacheReadPrice:
            typeof live.cacheReadPriceCny === "number" &&
            Number.isFinite(live.cacheReadPriceCny)
              ? live.cacheReadPriceCny
              : null,
          description: live.description?.trim() || "",
          tag: live.tag || "",
        });
      }
    }
    return Array.from(map.values());
  }, [hasLivePricing, pricingQuery.data]);

  // Dynamically include any live vendors from Rust (Google, xAI, 通义千问, MiniMax, 其他...)
  const vendorOptions = useMemo(() => {
    const baseSet = new Set<string>(BASE_VENDORS);
    const dynamicVendors = new Set<string>();
    for (const m of models) {
      if (m.vendor && !baseSet.has(m.vendor)) {
        dynamicVendors.add(m.vendor);
      }
    }
    const orderedExtras: string[] = [];
    for (const known of EXTRA_VENDOR_ORDER) {
      if (dynamicVendors.has(known)) {
        orderedExtras.push(known);
        dynamicVendors.delete(known);
      }
    }
    const hasOther = dynamicVendors.delete("其他");
    for (const rest of Array.from(dynamicVendors).sort()) {
      orderedExtras.push(rest);
    }
    if (hasOther) {
      orderedExtras.push("其他");
    }
    return [...BASE_VENDORS, ...orderedExtras];
  }, [models]);

  useEffect(() => {
    if (groupFilter !== "全部" && !groups.some((g) => g.name === groupFilter)) {
      setGroupFilter("全部");
    }
  }, [groupFilter, groups]);

  useEffect(() => {
    if (vendorFilter !== "全部" && !vendorOptions.includes(vendorFilter)) {
      setVendorFilter("全部");
    }
  }, [vendorFilter, vendorOptions]);

  const filteredModels = useMemo(() => {
    const q = deferredSearch.trim().toLowerCase();
    return models.filter((m) => {
      if (vendorFilter !== "全部" && m.vendor !== vendorFilter) return false;
      if (groupFilter !== "全部" && !m.groups.includes(groupFilter)) {
        return false;
      }
      if (!q) return true;
      return (
        m.id.toLowerCase().includes(q) ||
        m.vendor.toLowerCase().includes(q) ||
        m.description.toLowerCase().includes(q) ||
        m.groups.some((g) => g.toLowerCase().includes(q))
      );
    });
  }, [models, deferredSearch, vendorFilter, groupFilter]);

  const handleRefreshPricing = async () => {
    try {
      const res = await pricingQuery.refetch();
      if (!mountedRef.current) return;
      if (res.error) {
        toast.error("刷新模型价格失败", {
          description: extractErrorMessage(res.error) || undefined,
        });
        return;
      }
      if (res.data?.source === "live") {
        const modelCount = res.data.models.length;
        const groupCount = res.data.groups.filter(
          (g) => g.usable !== false,
        ).length;
        toast.success("已同步站点实时定价目录", {
          description:
            modelCount > 0 || groupCount > 0
              ? `已获取 ${groupCount} 个可用分组与 ${modelCount} 个模型最新倍率`
              : undefined,
        });
      } else {
        toast.warning("实时价格拉取未成功，当前使用内置静态参考价", {
          description: "请检查网络连接或稍后重试",
        });
      }
    } catch (error) {
      if (!mountedRef.current) return;
      toast.error("刷新模型价格失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRunSpeedTest = async () => {
    if (speedTestingRef.current) return;
    const runId = ++speedTestRunIdRef.current;
    speedTestingRef.current = true;
    setIsTestingSpeed(true);
    try {
      const enabledTokens = (tokensQuery.data?.items ?? []).filter(
        (t) => t.status === 1 && Boolean(t.key),
      );
      const usableGroupNames = new Set(groups.map((g) => g.name));
      const firstEnabledToken =
        (hasLiveGroupFilter && usableGroupNames.size > 0
          ? enabledTokens.find(
              (t) => Boolean(t.group) && usableGroupNames.has(t.group),
            )
          : undefined) ?? enabledTokens[0];
      const shouldProbeKey =
        session?.authMode === "api_key" ||
        (Boolean(session?.authenticated) && Boolean(firstEnabledToken?.key));
      let probeKeyArg =
        session?.authMode === "api_key" ? undefined : firstEnabledToken?.key;
      let revealError: string | undefined;
      if (
        probeKeyArg &&
        (probeKeyArg.includes("*") || probeKeyArg.includes("•")) &&
        firstEnabledToken &&
        firstEnabledToken.id > 0
      ) {
        try {
          probeKeyArg = await zhudongApi.revealTokenKey(firstEnabledToken.id);
          if (
            !probeKeyArg ||
            probeKeyArg.includes("*") ||
            probeKeyArg.includes("•")
          ) {
            revealError = "未能获取完整明文密钥，无法执行密钥探测";
            probeKeyArg = undefined;
          }
        } catch (error) {
          revealError =
            extractErrorMessage(error) || "获取明文密钥失败，无法执行密钥探测";
          probeKeyArg = undefined;
        }
      }

      const [statusRes, probeRes] = await Promise.allSettled([
        siteStatusQuery.refetch(),
        shouldProbeKey && !revealError
          ? probeMutation.mutateAsync(probeKeyArg)
          : Promise.resolve(null),
      ]);

      if (!mountedRef.current || speedTestRunIdRef.current !== runId) {
        return;
      }

      const statusData =
        statusRes.status === "fulfilled" ? statusRes.value.data : undefined;
      const statusError =
        statusRes.status === "fulfilled" && statusRes.value.error
          ? extractErrorMessage(statusRes.value.error)
          : statusRes.status === "rejected"
            ? extractErrorMessage(statusRes.reason)
            : undefined;
      const reachable = statusData?.reachable === true;
      const siteLatency = reachable ? (statusData?.latencyMs ?? null) : null;
      const errorMsg = statusData?.error || statusError;
      const keyRes = probeRes.status === "fulfilled" ? probeRes.value : null;
      const keyProbeError = revealError
        ? revealError
        : shouldProbeKey && !keyRes?.valid
          ? probeRes.status === "rejected"
            ? extractErrorMessage(probeRes.reason) || "API Key 探测请求失败"
            : keyRes?.message || "当前 API Key 鉴权未通过或不可用"
          : undefined;

      setSpeedResult({
        reachable,
        siteLatencyMs: siteLatency,
        error: reachable ? undefined : errorMsg,
        keyWarning: reachable ? keyProbeError : undefined,
        keyLatencyMs: keyRes?.valid ? keyRes.latencyMs : null,
        modelCount: keyRes?.valid ? keyRes.models?.length : undefined,
        checkedAt: new Date().toLocaleTimeString("zh-CN"),
      });

      if (reachable) {
        if (shouldProbeKey && !keyRes?.valid) {
          toast.warning(
            siteLatency != null
              ? `诛冬网关连通正常（${siteLatency}ms），但密钥探测未通过`
              : "诛冬网关连通正常，但密钥探测未通过",
            {
              description: keyProbeError,
            },
          );
        } else {
          toast.success(
            siteLatency != null
              ? `诛冬网关连通正常：延迟 ${siteLatency}ms`
              : "诛冬网关连通正常",
            {
              description:
                keyRes?.valid && keyRes.models.length > 0
                  ? `已探测到 ${keyRes.models.length} 个可用模型（密钥响应 ${keyRes.latencyMs}ms）`
                  : undefined,
            },
          );
        }
      } else {
        toast.error("诛冬网关不可达", {
          description: errorMsg || "请检查网络连接或本地代理配置",
        });
      }
    } catch (error) {
      if (!mountedRef.current || speedTestRunIdRef.current !== runId) {
        return;
      }
      toast.error("测速失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      if (speedTestRunIdRef.current === runId) {
        speedTestingRef.current = false;
        if (mountedRef.current) {
          setIsTestingSpeed(false);
        }
      }
    }
  };

  const testingSpeed =
    isTestingSpeed || siteStatusQuery.isFetching || probeMutation.isPending;
  const effectiveReachable = speedResult
    ? speedResult.reachable
    : siteStatusQuery.data?.reachable;
  const effectiveLatency = speedResult
    ? speedResult.siteLatencyMs
    : siteStatusQuery.data?.reachable
      ? siteStatusQuery.data.latencyMs
      : null;
  const effectiveError = speedResult
    ? speedResult.error
    : siteStatusQuery.data?.error;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <AppPageHeader
        icon={<Gauge className="h-5 w-5 text-action-text" strokeWidth={1.7} />}
        title="模型与线路"
        subtitle={`${groups.length} 可用分组 · ${models.length} 模型 · ${hasLivePricing ? "已与站点实时同步" : "内置参考目录"}`}
        actions={
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="neutral"
              size="compact"
              disabled={pricingQuery.isFetching}
              onClick={() => void handleRefreshPricing()}
            >
              <RefreshCw
                className={cn(
                  "h-3.5 w-3.5",
                  pricingQuery.isFetching && "animate-spin",
                )}
              />
              刷新价格
            </Button>
            <Button
              type="button"
              variant="solid"
              size="compact"
              disabled={testingSpeed}
              onClick={() => void handleRunSpeedTest()}
            >
              {testingSpeed ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Activity className="h-3.5 w-3.5" />
              )}
              一键网关测速
            </Button>
          </div>
        }
      />

      <div
        id="main-content"
        className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-stable px-6 pb-10 pt-5"
      >
        <div className="mx-auto flex w-full max-w-[1060px] flex-col gap-6">
          {/* Live Gateway Status Strip */}
          <section className="zd-hero flex flex-wrap items-center justify-between gap-4 rounded-panel px-5 py-4">
            <div className="flex items-center gap-3">
              <span className="flex h-9 w-9 items-center justify-center rounded-lg bg-action-soft text-action-text">
                <Wifi className="h-4 w-4" />
              </span>
              <div>
                <div className="flex items-center gap-2 text-[14px] font-semibold text-fg-1">
                  <span>诛冬API 统一网关</span>
                  <span className="font-mono text-[12px] font-normal text-fg-2">
                    {activeBaseUrl}
                  </span>
                </div>
                <div className="text-caption text-fg-2">
                  64MB 超大请求体 · 600s 读写超时 · 流式直出无缓冲 · 自动规范化
                  /v1 路径
                </div>
              </div>
            </div>

            <div className="flex items-center gap-4 text-caption tabular-nums">
              <div className="text-end" title={effectiveError || undefined}>
                <div className="text-fg-3">网关延迟</div>
                {effectiveReachable === true ? (
                  <div className="font-mono text-[14px] font-semibold text-success-text">
                    {effectiveLatency != null
                      ? `${effectiveLatency} ms`
                      : "在线"}
                  </div>
                ) : effectiveReachable === false ? (
                  <div className="font-mono text-[14px] font-semibold text-danger-text">
                    不可达
                  </div>
                ) : (
                  <div className="font-mono text-[14px] font-semibold text-fg-3">
                    {siteStatusQuery.isLoading ? "检测中..." : "—"}
                  </div>
                )}
              </div>
              {speedResult?.checkedAt && (
                <div
                  className="border-s border-border ps-4 text-end"
                  title={speedResult.keyWarning || undefined}
                >
                  <div className="text-fg-3">上次实测</div>
                  <div className="font-mono text-[12px] text-fg-1">
                    {speedResult.checkedAt}
                    {speedResult.modelCount
                      ? ` · ${speedResult.modelCount} 模型`
                      : speedResult.keyWarning
                        ? " · 密钥未通过"
                        : ""}
                  </div>
                </div>
              )}
            </div>
          </section>

          {/* Commercial Groups Grid */}
          <section className="space-y-3">
            <div className="flex items-center justify-between">
              <h3 className="m-0 text-section text-fg-1">
                商业分组与倍率总览（点击卡片筛选该分组模型）
              </h3>
              {groupFilter !== "全部" && (
                <button
                  type="button"
                  onClick={() => setGroupFilter("全部")}
                  className="text-caption font-medium text-action-text hover:underline"
                >
                  清除分组筛选 ({groupFilter})
                </button>
              )}
            </div>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {groups.map((g) => {
                const selected = groupFilter === g.name;
                return (
                  <button
                    key={g.name}
                    type="button"
                    onClick={() =>
                      setGroupFilter((prev) =>
                        prev === g.name ? "全部" : g.name,
                      )
                    }
                    className={cn(
                      "zd-card flex flex-col justify-between gap-2 rounded-panel p-3.5 text-start transition-[transform,border-color,box-shadow] duration-150 hover:border-[var(--zd-brand-border)] active:scale-[0.99]",
                      selected &&
                        "border-[var(--zd-brand-border)] ring-1 ring-[var(--zd-brand-border)]",
                    )}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <span className="text-[13.5px] font-semibold leading-snug text-fg-1">
                        {g.name}
                      </span>
                      <span
                        className={cn(
                          "shrink-0 rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold",
                          g.highlight ? "zd-amber-pill" : "bg-subtle text-fg-2",
                        )}
                      >
                        {g.ratioText}
                      </span>
                    </div>
                    <p className="m-0 text-[12px] leading-relaxed text-fg-2">
                      {g.note}
                    </p>
                  </button>
                );
              })}
            </div>
          </section>

          {/* Searchable Models Table */}
          <section className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-1.5">
                {vendorOptions.map((vendor) => (
                  <button
                    key={vendor}
                    type="button"
                    onClick={() => setVendorFilter(vendor)}
                    className={cn(
                      "rounded-full px-3 py-1 text-[12px] font-medium transition-colors",
                      vendorFilter === vendor
                        ? "bg-action font-semibold text-action-fg"
                        : "bg-subtle text-fg-2 hover:text-fg-1",
                    )}
                  >
                    {vendor}
                  </button>
                ))}
              </div>
              <div className="relative w-full sm:w-[260px]">
                <Search className="pointer-events-none absolute start-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-3" />
                <Input
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder="搜索模型 ID 或分组..."
                  className="ps-8 font-mono text-[12.5px]"
                />
              </div>
            </div>

            <div className="zd-card overflow-hidden rounded-panel">
              <div className="overflow-x-auto">
                <table className="w-full border-collapse text-left text-[12.5px]">
                  <thead>
                    <tr className="border-b border-border bg-muted/60 text-fg-2">
                      <th className="px-4 py-2.5 font-semibold">模型 ID</th>
                      <th className="px-4 py-2.5 font-semibold">厂商 / 协议</th>
                      <th className="px-4 py-2.5 font-semibold">推荐分组</th>
                      <th className="px-4 py-2.5 text-right font-semibold">
                        参考计费（输入 / 输出）
                      </th>
                      <th className="px-4 py-2.5 text-right font-semibold">
                        操作
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-border">
                    {filteredModels.length === 0 ? (
                      <tr>
                        <td
                          colSpan={5}
                          className="px-4 py-10 text-center text-fg-3"
                        >
                          没有匹配的模型，请调整筛选条件
                        </td>
                      </tr>
                    ) : (
                      filteredModels.map((m) => {
                        const effectivePrice = computeEffectiveModelPrice(
                          m,
                          groupFilter,
                          groupRatioMap,
                        );
                        return (
                          <tr
                            key={m.id}
                            className="transition-colors hover:bg-muted/40"
                          >
                            <td className="px-4 py-2.5">
                              <div className="flex items-center gap-2">
                                <span className="font-mono font-semibold text-fg-1">
                                  {m.id}
                                </span>
                                {m.tag && (
                                  <span className="inline-flex items-center gap-0.5 rounded-full px-1.5 py-px text-[10px] font-semibold zd-amber-pill">
                                    <Sparkles className="h-2.5 w-2.5" />
                                    {m.tag}
                                  </span>
                                )}
                              </div>
                              {m.description && (
                                <div
                                  className="mt-0.5 max-w-[320px] truncate text-[11px] text-fg-3"
                                  title={m.description}
                                >
                                  {m.description}
                                </div>
                              )}
                            </td>
                            <td className="px-4 py-2.5">
                              <div className="font-medium text-fg-1">
                                {m.vendor}
                              </div>
                              <div className="text-[11px] text-fg-3">
                                {m.protocol}
                              </div>
                            </td>
                            <td className="px-4 py-2.5 text-fg-2">
                              {m.groups.join(" / ") || "default"}
                            </td>
                            <td className="whitespace-nowrap px-4 py-2.5 text-right font-mono tabular-nums text-fg-1">
                              {effectivePrice.mode === "included" ? (
                                <span className="font-sans text-[12px] font-medium text-success-text">
                                  {effectivePrice.ratioLabel}
                                </span>
                              ) : effectivePrice.mode === "per_call" ? (
                                <div>
                                  <div>
                                    {formatModelPrice(effectivePrice.unitPrice)}{" "}
                                    / 次
                                  </div>
                                  {groupFilter === "全部" &&
                                    effectivePrice.ratio !== 1 && (
                                      <div className="mt-0.5 font-sans text-[10.5px] text-fg-3">
                                        按{" "}
                                        {formatRatioShort(effectivePrice.ratio)}
                                      </div>
                                    )}
                                </div>
                              ) : effectivePrice.mode === "token" &&
                                (effectivePrice.inPrice > 0 ||
                                  effectivePrice.outPrice > 0) ? (
                                <div>
                                  <div>
                                    {formatModelPrice(effectivePrice.inPrice)} /{" "}
                                    {formatModelPrice(effectivePrice.outPrice)}
                                  </div>
                                  <div className="mt-0.5 flex items-center justify-end gap-1.5 font-sans text-[10.5px] text-fg-3">
                                    <span>输入 / 输出 · 每 1M</span>
                                    {groupFilter === "全部" &&
                                      effectivePrice.ratio !== 1 && (
                                        <span
                                          title={
                                            effectivePrice.appliedGroupName
                                              ? `按「${effectivePrice.appliedGroupName}」分组倍率折算`
                                              : undefined
                                          }
                                          className="rounded bg-subtle px-1 py-px font-mono text-[10px] font-medium text-fg-2"
                                        >
                                          按{" "}
                                          {formatRatioShort(
                                            effectivePrice.ratio,
                                          )}
                                        </span>
                                      )}
                                  </div>
                                  {effectivePrice.cacheReadPrice != null &&
                                    effectivePrice.cacheReadPrice > 0 && (
                                      <div className="mt-0.5 font-sans text-[10.5px] text-fg-3">
                                        缓存读{" "}
                                        <span className="font-mono">
                                          {formatModelPrice(
                                            effectivePrice.cacheReadPrice,
                                          )}
                                        </span>
                                      </div>
                                    )}
                                </div>
                              ) : (
                                <span className="font-sans text-[12px] text-fg-2">
                                  {m.billing === "group"
                                    ? "按分组倍率"
                                    : "按站点实时倍率"}
                                </span>
                              )}
                            </td>
                            <td className="whitespace-nowrap px-4 py-2.5 text-right">
                              <div className="inline-flex items-center gap-1">
                                <Button
                                  type="button"
                                  variant="quiet"
                                  size="compact"
                                  onClick={() => {
                                    void copyText(m.id)
                                      .then(() =>
                                        toast.success(`已复制模型 ID：${m.id}`),
                                      )
                                      .catch((error) => {
                                        toast.error("复制失败", {
                                          description:
                                            extractErrorMessage(error) ||
                                            undefined,
                                        });
                                      });
                                  }}
                                >
                                  <Copy className="h-3.5 w-3.5" />
                                  复制
                                </Button>
                                <Button
                                  type="button"
                                  variant="neutral"
                                  size="compact"
                                  onClick={() =>
                                    onJumpToApp(
                                      guessTargetAppForVendor(m.vendor),
                                    )
                                  }
                                >
                                  去接入
                                  <ArrowRight className="h-3 w-3" />
                                </Button>
                              </div>
                            </td>
                          </tr>
                        );
                      })
                    )}
                  </tbody>
                </table>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
