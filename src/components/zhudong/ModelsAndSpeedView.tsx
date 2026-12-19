import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  Clock,
  Copy,
  ExternalLink,
  Gauge,
  HeartPulse,
  Loader2,
  Moon,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Sun,
  Wifi,
  Zap,
} from "lucide-react";
import { toast } from "@/lib/toast";
import type { AppId } from "@/lib/api/types";
import { settingsApi } from "@/lib/api/settings";
import {
  formatCnyPrecise,
  isModelPlazaAuthMode,
  isServerPricingSource,
  isSubscriptionGroup,
  zhudongApi,
  type ZhudongKeyBilling,
  type ZhudongModelCategory,
} from "@/lib/api/zhudong";
import {
  buildZhudongSiteUrl,
  classifyZhudongModel,
  computeEffectiveModelPrice,
  formatGroupRatioText,
  getModelCategoryMeta,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_SITE_PATHS,
} from "@/config/zhudongCatalog";
import {
  useZhudongChannelMonitor,
  useZhudongModelPlaza,
  useZhudongPricing,
  useZhudongProbeApiKey,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongStatusMeta,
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

function formatProtocolLabel(
  rawPlatformOrProtocol: string | null | undefined,
  category: ZhudongModelCategory,
  fallbackProtocol?: string,
): string {
  const raw = rawPlatformOrProtocol?.trim() || "";
  if (raw && (raw.includes(" ") || raw.includes("/"))) {
    return raw;
  }
  const lower = raw.toLowerCase();
  if (category === "image") return "OpenAI Images";
  if (category === "audio") return "OpenAI Audio / Tools";
  if (category === "tool") return "Tools API";
  if (category === "video") return "Video API";
  if (category === "embedding") return "Embeddings API";
  if (category === "rerank") return "Rerank API";
  if (lower === "anthropic" || lower === "claude") {
    return "Anthropic / OpenAI";
  }
  if (lower === "openai" || lower === "codex") {
    return "OpenAI Chat / Responses";
  }
  if (lower === "gemini" || lower === "google") {
    return "Gemini / OpenAI";
  }
  if (
    lower === "deepseek" ||
    lower === "zhipu" ||
    lower === "glm" ||
    lower === "kimi" ||
    lower === "moonshot" ||
    lower === "qwen"
  ) {
    return "OpenAI Chat";
  }
  if (lower === "minimax") {
    return "OpenAI / Anthropic";
  }
  if (fallbackProtocol?.trim()) return fallbackProtocol.trim();
  return raw ? `${raw} Compatible` : "OpenAI Compatible";
}

function formatModelPrice(price: number): string {
  if (!Number.isFinite(price) || price <= 0) return "¥0.00";
  return formatCnyPrecise(price, 2, 5);
}

function formatRatioShort(ratio: number): string {
  const rounded = Math.round((ratio + Number.EPSILON) * 10_000) / 10_000;
  const trimmed = rounded.toFixed(4).replace(/0+$/, "");
  const dotIdx = trimmed.indexOf(".");
  const decimals = dotIdx === -1 ? 0 : trimmed.length - dotIdx - 1;
  return decimals <= 2 ? `${rounded.toFixed(2)}x` : `${trimmed}x`;
}

function formatContextWindow(tokens: number | null | undefined): string | null {
  if (typeof tokens !== "number" || !Number.isFinite(tokens) || tokens <= 0) {
    return null;
  }
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(1)}M`;
  }
  if (tokens >= 1_000) {
    return `${Math.round(tokens / 1_000)}K`;
  }
  return `${tokens}`;
}

function getLongContextBasisMeta(basis: string | null | undefined): {
  label: string;
  tooltip: string;
  toneClass: string;
} | null {
  const norm = (basis ?? "").trim().toLowerCase();
  if (!norm) return null;
  if (norm === "whole_request") {
    return {
      label: "长上下文·全请求",
      tooltip:
        "计费基准 whole_request：当单次请求超过长上下文阈值时，整次请求按长上下文费率计费",
      toneClass: "bg-warning-soft text-warning-text",
    };
  }
  if (norm === "marginal") {
    return {
      label: "长上下文·仅超额",
      tooltip:
        "计费基准 marginal：仅超出长上下文阈值的部分按高阶费率计费，阈值内维持基础费率",
      toneClass: "bg-success-soft text-success-text",
    };
  }
  return null;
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

function formatHealthStatus(overall: string | null | undefined): {
  label: string;
  toneClass: string;
} {
  const norm = (overall ?? "").trim().toLowerCase();
  if (norm === "healthy" || norm === "good" || norm === "ok") {
    return {
      label: "运行健康",
      toneClass: "bg-success-soft text-success-text",
    };
  }
  if (norm === "degraded" || norm === "warning" || norm === "warn") {
    return {
      label: "轻度波动",
      toneClass: "bg-warning-soft text-warning-text",
    };
  }
  if (norm === "unhealthy" || norm === "critical" || norm === "down") {
    return { label: "异常波动", toneClass: "bg-danger-soft text-danger-text" };
  }
  return {
    label: overall || "监测中",
    toneClass: "bg-subtle text-fg-2",
  };
}

interface ProbeDiagnostic {
  severity: "warning" | "error" | "info";
  httpStatus?: number | null;
  title: string;
  detail: string;
  actionKind?: "purchase" | "monitor" | null;
}

function classifyKeyProbeResult(
  keyRes: ZhudongKeyBilling | null,
  rejectedError?: string,
): ProbeDiagnostic | undefined {
  if (rejectedError) {
    return {
      severity: "error",
      title: "API Key 探测请求异常",
      detail: rejectedError,
    };
  }
  if (!keyRes || keyRes.valid) return undefined;

  const status = keyRes.httpStatus ?? null;
  const reason = (keyRes.errorReason ?? keyRes.errorKind ?? "").toUpperCase();

  if (status === 502 || reason.includes("UPSTREAM")) {
    return {
      severity: "warning",
      httpStatus: 502,
      title: "上游通道临时异常（您的密钥正常）",
      detail:
        "网关返回 502 上游故障掩码，这与您的 API Key 无关，本地密钥不会被清空。请稍后重试或切换其他分组/模型。",
      actionKind: "monitor",
    };
  }
  if (status === 402 || reason.includes("INSUFFICIENT_QUOTA")) {
    return {
      severity: "error",
      httpStatus: 402,
      title: "余额、密钥额度或订阅周期已耗尽 (HTTP 402)",
      detail:
        keyRes.message ||
        "当前账户余额、密钥配额或订阅周期额度已用尽，请充值余额或续费套餐后继续调用。",
      actionKind: "purchase",
    };
  }
  if (
    status === 429 ||
    reason.includes("RATE_LIMIT") ||
    reason.includes("CONCURRENCY")
  ) {
    const retryHint =
      keyRes.retryAfterSeconds != null
        ? `建议等待 ${keyRes.retryAfterSeconds} 秒后重试。`
        : "";
    return {
      severity: "warning",
      httpStatus: 429,
      title: "触发并发或速率限制 (HTTP 429)",
      detail:
        `${keyRes.message || "已达到当前通道的并发或 RPM 上限。"} ${retryHint} 如需更高并发可在「充值与订阅」购买 24h 并发加速卡。`.trim(),
      actionKind: "purchase",
    };
  }
  if (status === 403) {
    let title = "访问受限或权限不足 (HTTP 403)";
    if (reason.includes("API_KEY_EXPIRED")) {
      title = "该 API 密钥已过期 (HTTP 403)";
    } else if (reason.includes("SUBSCRIPTION")) {
      title = "订阅套餐未生效、已暂停或已到期 (HTTP 403)";
    } else if (reason.includes("GROUP")) {
      title = "无权访问目标线路分组 (HTTP 403)";
    } else if (reason.includes("BALANCE_DISABLED")) {
      title = "账户按量余额功能已关闭 (HTTP 403)";
    }
    return {
      severity: "error",
      httpStatus: 403,
      title,
      detail:
        keyRes.message ||
        "该错误源于密钥有效期、订阅状态、分组权限或 IP 限制，并非密钥格式错误。",
      actionKind: reason.includes("SUBSCRIPTION") ? "purchase" : null,
    };
  }
  if (status === 401) {
    return {
      severity: "error",
      httpStatus: 401,
      title: "API 密钥无效或已被禁用 (HTTP 401)",
      detail:
        keyRes.message ||
        "服务端拒绝了该 sk- 密钥鉴权，请检查密钥是否被删除、轮换或禁用。",
    };
  }
  if (keyRes.networkError) {
    return {
      severity: "warning",
      title: "网络异常或网关暂不可达",
      detail: keyRes.message || "请检查本机网络连接或代理配置后重试。",
    };
  }
  return {
    severity: "error",
    httpStatus: status,
    title: status ? `密钥探测未通过 (HTTP ${status})` : "密钥探测未通过",
    detail: keyRes.message || "请核对密钥状态或稍后重试。",
  };
}

export function ModelsAndSpeedView({ onJumpToApp }: ModelsAndSpeedViewProps) {
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [vendorFilter, setVendorFilter] = useState<string>("全部");
  const [categoryFilter, setCategoryFilter] = useState<
    "all" | "chat" | "image" | "tool"
  >("all");
  const [groupFilter, setGroupFilter] = useState<string>("全部");
  const [speedResult, setSpeedResult] = useState<{
    reachable: boolean;
    siteLatencyMs?: number | null;
    error?: string;
    keyDiagnostic?: ProbeDiagnostic;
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
  const canQueryModelPlaza =
    Boolean(session?.authenticated) && isModelPlazaAuthMode(session?.authMode);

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

  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const monitorUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.monitor,
  );
  const purchaseUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.purchase,
  );
  const modelPlazaUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.modelPlaza,
  );

  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: Boolean(session?.authenticated),
  });
  const pricingQuery = useZhudongPricing(true);
  // Strictly gated on JWT / uak_ inside useZhudongModelPlaza (never fires anonymously!)
  const modelPlazaQuery = useZhudongModelPlaza(session, canQueryModelPlaza);
  const statusMetaQuery = useZhudongStatusMeta(activeBaseUrl, true);
  const channelMonitorQuery = useZhudongChannelMonitor(activeBaseUrl, true);
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const probeMutation = useZhudongProbeApiKey();

  const peakValleyState =
    statusMetaQuery.data?.peakValleyState ??
    pricingQuery.data?.peakValleyState ??
    null;

  const statusGroupMetaLookup = useMemo(() => {
    const byId = new Map<
      number,
      NonNullable<typeof statusMetaQuery.data>["groupsMeta"][number]
    >();
    const byName = new Map<
      string,
      NonNullable<typeof statusMetaQuery.data>["groupsMeta"][number]
    >();
    for (const gm of statusMetaQuery.data?.groupsMeta ?? []) {
      if (gm.groupId > 0) byId.set(gm.groupId, gm);
      const key = gm.name || gm.groupName;
      if (key) byName.set(key, gm);
    }
    return { byId, byName };
  }, [statusMetaQuery.data]);

  const hasModelPlazaData = Boolean(
    canQueryModelPlaza &&
      modelPlazaQuery.data &&
      modelPlazaQuery.data.groups.length > 0,
  );
  const hasServerPricing = isServerPricingSource(pricingQuery.data?.source);
  const hasLiveStatusMeta = Boolean(
    statusMetaQuery.isSuccess &&
      (statusMetaQuery.data?.groupsMeta.length ?? 0) > 0,
  );
  const hasLivePricing =
    hasModelPlazaData || hasServerPricing || hasLiveStatusMeta;
  const hasLiveGroupFilter =
    hasModelPlazaData ||
    hasServerPricing ||
    hasLiveStatusMeta ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  // Build commercial groups list strictly from live server data when available (never resurrect delisted fallback groups)
  const groups = useMemo(() => {
    const map = new Map<
      string,
      {
        name: string;
        baseRatio: number;
        effectiveRatio: number;
        userRateMultiplier: number | null;
        ratioText: string;
        note: string;
        highlight: boolean;
        billingType: string;
        isSubscription: boolean;
        isValley: boolean | null;
        isPeak: boolean | null;
        onlineChannels: number | null;
        totalChannels: number | null;
      }
    >();

    if (hasModelPlazaData && modelPlazaQuery.data) {
      for (const pg of modelPlazaQuery.data.groups) {
        if (!pg.name) continue;
        const statusMeta =
          (pg.id > 0 ? statusGroupMetaLookup.byId.get(pg.id) : undefined) ??
          statusGroupMetaLookup.byName.get(pg.name);
        const fallback = fallbackGroupMeta.get(pg.name);
        const isSub =
          isSubscriptionGroup(pg) || isSubscriptionGroup(statusMeta);
        const baseRatio = isSub
          ? 0
          : typeof pg.rateMultiplier === "number" &&
              Number.isFinite(pg.rateMultiplier)
            ? pg.rateMultiplier
            : (fallback?.numericRatio ?? 1);
        const userRatio = isSub
          ? null
          : typeof pg.userRateMultiplier === "number" &&
              Number.isFinite(pg.userRateMultiplier) &&
              pg.userRateMultiplier >= 0
            ? pg.userRateMultiplier
            : null;
        const effectiveRatio = isSub
          ? 0
          : (userRatio ?? statusMeta?.effectiveMultiplier ?? baseRatio);
        const billingType = isSub
          ? "subscription"
          : statusMeta?.billingType || "token";
        const ratioText = formatGroupRatioText({
          ratio: effectiveRatio,
          userRateMultiplier: userRatio,
          effectiveMultiplier: effectiveRatio,
          ratioLabel: statusMeta?.ratioLabel,
          billingLabel: statusMeta?.billingLabel,
          billingType,
          subscriptionType: pg.subscriptionType,
          isSubscription: isSub,
        });
        map.set(pg.name, {
          name: pg.name,
          baseRatio,
          effectiveRatio,
          userRateMultiplier: userRatio,
          ratioText,
          note:
            pg.description?.trim() ||
            statusMeta?.description?.trim() ||
            fallback?.note ||
            "商业可用线路分组",
          highlight: Boolean(
            fallback?.highlight ||
              pg.isExclusive ||
              (userRatio != null && userRatio < baseRatio),
          ),
          billingType,
          isSubscription: isSub,
          isValley: statusMeta?.isValley ?? null,
          isPeak: statusMeta?.isPeak ?? null,
          onlineChannels: statusMeta != null ? statusMeta.onlineChannels : null,
          totalChannels: statusMeta != null ? statusMeta.totalChannels : null,
        });
      }
      return Array.from(map.values());
    }

    if (hasServerPricing && pricingQuery.data) {
      for (const live of pricingQuery.data.groups) {
        if (!live.name || live.usable === false) continue;
        const statusMeta =
          (typeof live.id === "number" && live.id > 0
            ? statusGroupMetaLookup.byId.get(live.id)
            : undefined) ?? statusGroupMetaLookup.byName.get(live.name);
        const fallback = fallbackGroupMeta.get(live.name);
        const isSub =
          isSubscriptionGroup(live) || isSubscriptionGroup(statusMeta);
        const baseRatio = isSub
          ? 0
          : typeof live.ratio === "number" && Number.isFinite(live.ratio)
            ? live.ratio
            : (fallback?.numericRatio ?? 1);
        const userRatio = isSub
          ? null
          : typeof live.userRateMultiplier === "number" &&
              Number.isFinite(live.userRateMultiplier) &&
              live.userRateMultiplier >= 0
            ? live.userRateMultiplier
            : null;
        const effectiveRatio = isSub
          ? 0
          : (userRatio ??
            live.effectiveMultiplier ??
            statusMeta?.effectiveMultiplier ??
            baseRatio);
        const billingType = isSub
          ? "subscription"
          : live.billingType || statusMeta?.billingType || "token";
        const ratioText = formatGroupRatioText({
          ratio: effectiveRatio,
          userRateMultiplier: userRatio,
          effectiveMultiplier: effectiveRatio,
          ratioLabel: live.ratioLabel || statusMeta?.ratioLabel,
          billingLabel: live.billingLabel || statusMeta?.billingLabel,
          billingType,
          subscriptionType:
            live.subscriptionType || statusMeta?.subscriptionType,
          isSubscription: isSub,
        });
        map.set(live.name, {
          name: live.name,
          baseRatio,
          effectiveRatio,
          userRateMultiplier: userRatio,
          ratioText,
          note:
            live.description?.trim() ||
            statusMeta?.description?.trim() ||
            fallback?.note ||
            "商业可用线路分组",
          highlight: Boolean(
            live.highlight || fallback?.highlight || statusMeta?.isValley,
          ),
          billingType,
          isSubscription: isSub,
          isValley: live.isValley ?? statusMeta?.isValley ?? null,
          isPeak: live.isPeak ?? statusMeta?.isPeak ?? null,
          onlineChannels:
            live.onlineChannels ?? statusMeta?.onlineChannels ?? null,
          totalChannels:
            live.totalChannels ?? statusMeta?.totalChannels ?? null,
        });
      }
      return Array.from(map.values());
    }

    if (hasLiveStatusMeta && statusMetaQuery.data) {
      for (const sm of statusMetaQuery.data.groupsMeta) {
        const name = sm.name || sm.groupName;
        if (!name) continue;
        const fallback = fallbackGroupMeta.get(name);
        const isSub = isSubscriptionGroup(sm);
        const baseRatio = isSub
          ? 0
          : typeof sm.rateMultiplier === "number" &&
              Number.isFinite(sm.rateMultiplier)
            ? sm.rateMultiplier
            : 1;
        const effectiveRatio = isSub
          ? 0
          : (sm.effectiveMultiplier ?? baseRatio);
        const billingType = isSub ? "subscription" : sm.billingType || "token";
        map.set(name, {
          name,
          baseRatio,
          effectiveRatio,
          userRateMultiplier: null,
          ratioText: formatGroupRatioText({
            ratio: effectiveRatio,
            effectiveMultiplier: effectiveRatio,
            ratioLabel: sm.ratioLabel,
            billingLabel: sm.billingLabel,
            billingType,
            subscriptionType: sm.subscriptionType,
            isSubscription: isSub,
          }),
          note: sm.description?.trim() || fallback?.note || "商业可用线路分组",
          highlight: Boolean(fallback?.highlight || sm.isValley),
          billingType,
          isSubscription: isSub,
          isValley: sm.isValley ?? null,
          isPeak: sm.isPeak ?? null,
          onlineChannels: sm.onlineChannels,
          totalChannels: sm.totalChannels,
        });
      }
      return Array.from(map.values());
    }

    // Pure offline fallback (only when no live server response exists)
    for (const g of ZHUDONG_FALLBACK_GROUPS) {
      const isSub = g.numericRatio === 0;
      map.set(g.name, {
        name: g.name,
        baseRatio: g.numericRatio,
        effectiveRatio: g.numericRatio,
        userRateMultiplier: null,
        ratioText: g.ratioText,
        note: g.note,
        highlight: g.highlight,
        billingType: g.ratioText.includes("按次")
          ? "per_call"
          : isSub
            ? "subscription"
            : "token",
        isSubscription: isSub,
        isValley: null,
        isPeak: null,
        onlineChannels: null,
        totalChannels: null,
      });
    }
    return Array.from(map.values());
  }, [
    hasLiveStatusMeta,
    hasModelPlazaData,
    hasServerPricing,
    modelPlazaQuery.data,
    pricingQuery.data,
    statusGroupMetaLookup,
    statusMetaQuery.data,
  ]);

  const groupRatioMap = useMemo(
    () =>
      new Map(
        groups.map((g) => [g.name, g.isSubscription ? 0 : g.effectiveRatio]),
      ),
    [groups],
  );
  const groupInfoByName = useMemo(
    () => new Map(groups.map((g) => [g.name, g])),
    [groups],
  );

  // Build unified model catalog strictly from live server data when available (never resurrect delisted fallback models)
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
        longContextBasis: string | null;
        contextWindow: number | null;
        reasoning: boolean;
        toolCall: boolean;
        category: ZhudongModelCategory;
      }
    >();

    if (hasModelPlazaData && modelPlazaQuery.data) {
      for (const pg of modelPlazaQuery.data.groups) {
        for (const pm of pg.models ?? []) {
          if (!pm.name) continue;
          const existing = map.get(pm.name);
          const fallback = fallbackModelMeta.get(pm.name);
          const basePricing = pm.officialPricing ?? pm.pricing;
          const hasExplicitPricing = basePricing != null;
          const inPrice = basePricing?.inputPrice ?? 0;
          const outPrice = basePricing?.outputPrice ?? 0;
          const cacheRead = basePricing?.cacheReadPrice ?? null;
          const category = classifyZhudongModel(pm.name, pm);
          if (existing) {
            if (pg.name && !existing.groups.includes(pg.name)) {
              existing.groups.push(pg.name);
            }
            if (existing.inPrice <= 0 && inPrice > 0) {
              existing.inPrice = inPrice;
              existing.outPrice = outPrice;
            }
            if (
              existing.cacheReadPrice == null &&
              typeof cacheRead === "number" &&
              Number.isFinite(cacheRead)
            ) {
              existing.cacheReadPrice = cacheRead;
            }
            if (!existing.longContextBasis && pm.longContextBasis) {
              existing.longContextBasis = pm.longContextBasis;
            }
            if (!existing.contextWindow && pm.contextWindow) {
              existing.contextWindow = pm.contextWindow;
            }
            existing.reasoning = existing.reasoning || Boolean(pm.reasoning);
            existing.toolCall = existing.toolCall || Boolean(pm.toolCall);
          } else {
            map.set(pm.name, {
              id: pm.name,
              vendor: inferVendorFromModelId(pm.name, fallback?.vendor),
              protocol: formatProtocolLabel(
                pm.platform,
                category,
                fallback?.protocol,
              ),
              groups: pg.name ? [pg.name] : [],
              billing: pm.billingType || fallback?.billing || "token",
              inPrice: hasExplicitPricing ? inPrice : (fallback?.inPrice ?? 0),
              outPrice: hasExplicitPricing
                ? outPrice
                : (fallback?.outPrice ?? 0),
              cacheReadPrice: hasExplicitPricing
                ? typeof cacheRead === "number" && Number.isFinite(cacheRead)
                  ? cacheRead
                  : null
                : (fallback?.cacheReadPrice ?? null),
              description: fallback?.description || "",
              tag: fallback?.tag || "",
              longContextBasis: pm.longContextBasis ?? null,
              contextWindow: pm.contextWindow ?? null,
              reasoning: Boolean(pm.reasoning),
              toolCall: Boolean(pm.toolCall),
              category,
            });
          }
        }
      }
      return Array.from(map.values());
    }

    if (hasServerPricing && pricingQuery.data) {
      for (const live of pricingQuery.data.models) {
        if (!live.id) continue;
        const fallback = fallbackModelMeta.get(live.id);
        const category = classifyZhudongModel(live.id, live);
        map.set(live.id, {
          id: live.id,
          vendor: inferVendorFromModelId(
            live.id,
            live.vendor?.trim() || fallback?.vendor,
          ),
          protocol: formatProtocolLabel(
            live.protocol,
            category,
            fallback?.protocol,
          ),
          groups: [...live.groups],
          billing: live.billingType || "token",
          inPrice: live.inputPriceCny ?? 0,
          outPrice: live.outputPriceCny ?? 0,
          cacheReadPrice:
            typeof live.cacheReadPriceCny === "number" &&
            Number.isFinite(live.cacheReadPriceCny)
              ? live.cacheReadPriceCny
              : null,
          description: live.description?.trim() || fallback?.description || "",
          tag: live.tag?.trim() || fallback?.tag || "",
          longContextBasis: live.longContextBasis ?? null,
          contextWindow: live.contextWindow ?? null,
          reasoning: Boolean(live.reasoning),
          toolCall: Boolean(live.toolCall),
          category,
        });
      }
      return Array.from(map.values());
    }

    if (hasLiveStatusMeta && statusMetaQuery.data) {
      for (const gm of statusMetaQuery.data.groupsMeta) {
        const groupName = gm.name || gm.groupName;
        if (!groupName) continue;
        for (const modelId of gm.configuredModels ?? []) {
          const id = modelId.trim();
          if (!id) continue;
          const existing = map.get(id);
          if (existing) {
            if (!existing.groups.includes(groupName)) {
              existing.groups.push(groupName);
            }
          } else {
            const fallback = fallbackModelMeta.get(id);
            const category = classifyZhudongModel(id);
            map.set(id, {
              id,
              vendor: inferVendorFromModelId(id, fallback?.vendor),
              protocol: formatProtocolLabel(
                gm.platform,
                category,
                fallback?.protocol,
              ),
              groups: [groupName],
              billing:
                gm.billingType === "per_call"
                  ? "per_call"
                  : (fallback?.billing ?? "token"),
              inPrice: fallback?.inPrice ?? 0,
              outPrice: fallback?.outPrice ?? 0,
              cacheReadPrice: fallback?.cacheReadPrice ?? null,
              description: fallback?.description ?? "",
              tag: fallback?.tag ?? "",
              longContextBasis: null,
              contextWindow: null,
              reasoning: false,
              toolCall: false,
              category,
            });
          }
        }
      }
      return Array.from(map.values());
    }

    // Pure offline fallback (only when no live server response exists)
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
        longContextBasis: null,
        contextWindow: null,
        reasoning: false,
        toolCall: false,
        category: classifyZhudongModel(m.id),
      });
    }
    return Array.from(map.values());
  }, [
    hasLiveStatusMeta,
    hasModelPlazaData,
    hasServerPricing,
    modelPlazaQuery.data,
    pricingQuery.data,
    statusMetaQuery.data,
  ]);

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

  const categoryCounts = useMemo(() => {
    let chat = 0;
    let image = 0;
    let tool = 0;
    for (const m of models) {
      const bucket = getModelCategoryMeta(m.category).filterBucket;
      if (bucket === "chat") chat += 1;
      else if (bucket === "image") image += 1;
      else tool += 1;
    }
    return { all: models.length, chat, image, tool };
  }, [models]);

  useEffect(() => {
    if (categoryFilter !== "all" && categoryCounts[categoryFilter] === 0) {
      setCategoryFilter("all");
    }
  }, [categoryCounts, categoryFilter]);

  const filteredModels = useMemo(() => {
    const q = deferredSearch.trim().toLowerCase();
    return models.filter((m) => {
      if (vendorFilter !== "全部" && m.vendor !== vendorFilter) return false;
      if (groupFilter !== "全部" && !m.groups.includes(groupFilter)) {
        return false;
      }
      if (
        categoryFilter !== "all" &&
        getModelCategoryMeta(m.category).filterBucket !== categoryFilter
      ) {
        return false;
      }
      if (!q) return true;
      return (
        m.id.toLowerCase().includes(q) ||
        m.vendor.toLowerCase().includes(q) ||
        m.description.toLowerCase().includes(q) ||
        getModelCategoryMeta(m.category).label.toLowerCase().includes(q) ||
        m.groups.some((g) => g.toLowerCase().includes(q))
      );
    });
  }, [models, deferredSearch, vendorFilter, groupFilter, categoryFilter]);

  const handleOpenExternal = async (url: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error("打开外部链接失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRefreshPricing = async () => {
    try {
      const tasks: Promise<unknown>[] = [
        pricingQuery.refetch(),
        statusMetaQuery.refetch(),
        channelMonitorQuery.refetch(),
        siteStatusQuery.refetch(),
      ];
      if (canQueryModelPlaza) {
        tasks.push(modelPlazaQuery.refetch());
      }
      if (session?.authenticated) {
        tasks.push(tokensQuery.refetch());
      }
      await Promise.allSettled(tasks);
      if (!mountedRef.current) return;
      toast.success("已刷新模型广场定价、峰谷时段与渠道监控快照");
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
      const usableGroupNames = new Set(groups.map((g) => g.name));
      const activeLocalTokens = (tokensQuery.data?.items ?? []).filter(
        (t) =>
          (t.status === 1 || t.statusText?.toLowerCase() === "active") &&
          (t.id <= 0 || t.hasPlaintext),
      );
      const firstToken =
        (hasLiveGroupFilter && usableGroupNames.size > 0
          ? activeLocalTokens.find(
              (t) => Boolean(t.group) && usableGroupNames.has(t.group),
            )
          : undefined) ?? activeLocalTokens[0];

      const isQuickKey = session?.authMode === "api_key";
      let probeKeyArg: string | undefined = isQuickKey
        ? undefined
        : firstToken?.key;
      let shouldProbeKey = isQuickKey || Boolean(firstToken);
      let vaultInfoNotice: ProbeDiagnostic | undefined;

      if (!isQuickKey && firstToken && firstToken.id > 0) {
        const raw = probeKeyArg?.trim() ?? "";
        if (!raw || raw.includes("*") || raw.includes("•")) {
          try {
            const revealed = await zhudongApi.revealTokenKey(firstToken.id);
            if (
              revealed &&
              !revealed.includes("*") &&
              !revealed.includes("•")
            ) {
              probeKeyArg = revealed;
            } else {
              shouldProbeKey = false;
              vaultInfoNotice = {
                severity: "info",
                title: "已跳过密钥探针（本机未缓存明文密钥）",
                detail:
                  "网关基础连通性正常；如需同时测试推理密钥响应，请在「我的 AI 应用」补录本地明文或新建托管密钥。",
              };
            }
          } catch {
            shouldProbeKey = false;
            vaultInfoNotice = {
              severity: "info",
              title: "已跳过密钥探针（本机未缓存明文密钥）",
              detail:
                "网关基础连通性正常；如需同时测试推理密钥响应，请在「我的 AI 应用」补录本地明文或新建托管密钥。",
            };
          }
        }
      } else if (!isQuickKey && session?.authenticated && !firstToken) {
        vaultInfoNotice = {
          severity: "info",
          title: "仅检测网关连通性（本机暂无含明文的可用密钥）",
          detail:
            "如需附带探测推理 API Key 状态，请在「我的 AI 应用」补录明文、轮换或新建托管密钥。",
        };
      }

      if (!mountedRef.current || speedTestRunIdRef.current !== runId) {
        return;
      }

      const [statusRes, probeRes] = await Promise.allSettled([
        siteStatusQuery.refetch(),
        shouldProbeKey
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
      const keyRejectedErr =
        probeRes.status === "rejected"
          ? extractErrorMessage(probeRes.reason) || "API Key 探测请求失败"
          : undefined;
      const keyDiagnostic =
        vaultInfoNotice ??
        (shouldProbeKey
          ? classifyKeyProbeResult(keyRes, keyRejectedErr)
          : undefined);

      setSpeedResult({
        reachable,
        siteLatencyMs: siteLatency,
        error: reachable ? undefined : errorMsg,
        keyDiagnostic: reachable ? keyDiagnostic : undefined,
        keyLatencyMs: keyRes?.valid ? keyRes.latencyMs : null,
        modelCount: keyRes?.valid ? keyRes.models?.length : undefined,
        checkedAt: new Date().toLocaleTimeString("zh-CN"),
      });

      if (reachable) {
        if (keyDiagnostic && keyDiagnostic.severity !== "info") {
          toast.warning(
            siteLatency != null
              ? `诛冬网关连通正常（${siteLatency}ms），${keyDiagnostic.title}`
              : keyDiagnostic.title,
            {
              description: keyDiagnostic.detail,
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
                  : keyDiagnostic?.title,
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
  const isRefreshingCatalog =
    pricingQuery.isFetching ||
    modelPlazaQuery.isFetching ||
    statusMetaQuery.isFetching;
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

  const monitorSnapshot = channelMonitorQuery.data;
  const hideThroughput = Boolean(
    siteStatusQuery.data?.status?.publicSettings
      ?.channelMonitorHideThroughput ||
      (monitorSnapshot?.metrics?.hasTraffic &&
        monitorSnapshot.metrics.requestCount === 0),
  );
  const monitorHealthMeta = formatHealthStatus(
    monitorSnapshot?.health?.overall,
  );

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <AppPageHeader
        icon={<Gauge className="h-5 w-5 text-action-text" strokeWidth={1.7} />}
        title="模型广场与测速"
        subtitle={
          <span className="hidden xl:inline">
            {groups.length} 可用分组 / {models.length} 模型 /{" "}
            {hasModelPlazaData
              ? "模型广场专属折扣已同步"
              : hasLivePricing
                ? "站点实时元数据已同步"
                : "内置参考目录"}
          </span>
        }
        actions={
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="quiet"
              size="compact"
              onClick={() => void handleOpenExternal(monitorUrl)}
            >
              <HeartPulse className="h-3.5 w-3.5 text-action-text" />
              渠道监控
              <ExternalLink className="h-3 w-3 opacity-70" />
            </Button>
            <Button
              type="button"
              variant="neutral"
              size="compact"
              disabled={isRefreshingCatalog}
              onClick={() => void handleRefreshPricing()}
            >
              <RefreshCw
                className={cn(
                  "h-3.5 w-3.5",
                  isRefreshingCatalog && "animate-spin",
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
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto overflow-x-hidden scroll-stable px-6 pb-10 pt-5"
      >
        <div className="mx-auto flex w-full min-w-0 max-w-[1060px] flex-col gap-5">
          {/* 1. Live Gateway Status Strip + Classified Diagnostic */}
          <section className="zd-hero space-y-3 rounded-panel px-5 py-4">
            <div className="flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-center gap-3">
                <span className="flex h-9 w-9 items-center justify-center rounded-lg bg-action-soft text-action-text">
                  <Wifi className="h-4 w-4" />
                </span>
                <div>
                  <div className="flex flex-wrap items-center gap-2 text-[14px] font-semibold text-fg-1">
                    <span>诛冬API 统一网关</span>
                    <span className="font-mono text-[12px] font-normal text-fg-2">
                      {activeBaseUrl}
                    </span>
                  </div>
                  <div className="text-caption text-fg-2">
                    1:1 人民币元直扣 / 64MB 超大请求体 / 600s 读写超时 /
                    流式直出无缓冲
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
                  <div className="border-s border-border ps-4 text-end">
                    <div className="text-fg-3">上次实测</div>
                    <div className="font-mono text-[12px] text-fg-1">
                      {speedResult.checkedAt}
                      {speedResult.modelCount
                        ? ` / ${speedResult.modelCount} 模型`
                        : speedResult.keyDiagnostic
                          ? speedResult.keyDiagnostic.httpStatus === 502
                            ? " / 上游临时异常"
                            : speedResult.keyDiagnostic.severity === "info"
                              ? " / 网关正常"
                              : speedResult.keyDiagnostic.httpStatus != null
                                ? ` / HTTP ${speedResult.keyDiagnostic.httpStatus}`
                                : " / 探测异常"
                          : ""}
                    </div>
                  </div>
                )}
              </div>
            </div>

            {/* Classified Speed-Test / Key Probe Diagnostic Banner */}
            {speedResult?.keyDiagnostic && (
              <div
                className={cn(
                  "flex flex-wrap items-center justify-between gap-3 rounded-control border px-3.5 py-2.5 text-[12.5px]",
                  speedResult.keyDiagnostic.severity === "error"
                    ? "border-danger/40 bg-danger-soft text-danger-text"
                    : speedResult.keyDiagnostic.severity === "warning"
                      ? "border-warning/45 bg-warning-soft text-warning-text"
                      : "border-border bg-subtle/80 text-fg-2",
                )}
              >
                <div className="flex min-w-0 flex-1 items-start gap-2">
                  {speedResult.keyDiagnostic.severity === "info" ? (
                    <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-success-text" />
                  ) : (
                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                  )}
                  <div className="min-w-0 space-y-0.5">
                    <div className="font-semibold">
                      {speedResult.keyDiagnostic.title}
                    </div>
                    <div className="opacity-90">
                      {speedResult.keyDiagnostic.detail}
                    </div>
                  </div>
                </div>
                {speedResult.keyDiagnostic.actionKind === "purchase" && (
                  <Button
                    type="button"
                    variant="solid"
                    size="compact"
                    onClick={() => void handleOpenExternal(purchaseUrl)}
                  >
                    前往充值 / 买并发卡
                    <ExternalLink className="h-3.5 w-3.5" />
                  </Button>
                )}
                {speedResult.keyDiagnostic.actionKind === "monitor" && (
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    onClick={() => void handleOpenExternal(monitorUrl)}
                  >
                    查看渠道监控
                    <ExternalLink className="h-3.5 w-3.5" />
                  </Button>
                )}
              </div>
            )}
          </section>

          {/* 2. Real-time DeepSeek Peak/Valley Banner + Channel Monitor Snapshot */}
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            {/* DeepSeek Peak / Valley Banner */}
            <section
              className={cn(
                "zd-card flex flex-col justify-between gap-3 rounded-panel p-4",
                peakValleyState?.isValley &&
                  "border-success/40 bg-success-soft/25",
              )}
            >
              <div className="flex items-start justify-between gap-3">
                <div className="flex items-center gap-2.5">
                  <span
                    className={cn(
                      "flex h-8 w-8 shrink-0 items-center justify-center rounded-lg",
                      peakValleyState?.isValley
                        ? "bg-success-soft text-success-text"
                        : "bg-action-soft text-action-text",
                    )}
                  >
                    {peakValleyState?.isValley ? (
                      <Moon className="h-4 w-4" />
                    ) : (
                      <Sun className="h-4 w-4" />
                    )}
                  </span>
                  <div>
                    <div className="flex flex-wrap items-center gap-2">
                      <h3 className="m-0 text-[13.5px] font-semibold text-fg-1">
                        DeepSeek 官 Key 实时峰谷电价
                      </h3>
                      {peakValleyState ? (
                        <span
                          className={cn(
                            "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                            peakValleyState.isValley
                              ? "bg-success-soft text-success-text"
                              : "zd-amber-pill",
                          )}
                        >
                          {peakValleyState.label ||
                            (peakValleyState.isValley
                              ? "低谷特惠"
                              : "高峰时段")}
                        </span>
                      ) : (
                        <span className="rounded-full bg-subtle px-2 py-0.5 text-[10.5px] text-fg-3">
                          {statusMetaQuery.isLoading ? "同步中..." : "待同步"}
                        </span>
                      )}
                    </div>
                    <p className="m-0 mt-0.5 text-[12px] text-fg-2">
                      {peakValleyState
                        ? peakValleyState.nextTransitionHint ||
                          peakValleyState.nextChange ||
                          "deepseek官key 分组按北京时间自动切换峰谷倍率"
                        : "deepseek官key 分组低谷 0.35x / 高峰 0.70x 自动调价"}
                    </p>
                  </div>
                </div>
                {peakValleyState && (
                  <div className="shrink-0 text-end">
                    <div className="text-[11px] text-fg-3">当前倍率</div>
                    <div
                      className={cn(
                        "font-mono text-[18px] font-bold tabular-nums",
                        peakValleyState.isValley
                          ? "text-success-text"
                          : "text-action-text",
                      )}
                    >
                      {formatRatioShort(
                        peakValleyState.currentRatio ||
                          peakValleyState.multiplier ||
                          peakValleyState.ratio,
                      )}
                    </div>
                  </div>
                )}
              </div>

              {peakValleyState && (
                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border pt-2.5 text-[11.5px] text-fg-3">
                  <span className="font-mono tabular-nums">
                    高峰 {formatRatioShort(peakValleyState.peakRatio)} / 低谷{" "}
                    {formatRatioShort(peakValleyState.valleyRatio)}
                  </span>
                  <span className="inline-flex items-center gap-1">
                    <Clock className="h-3 w-3" />
                    {peakValleyState.timezone || "Asia/Shanghai"}
                    {peakValleyState.isWorkday ? "（工作日）" : "（非工作日）"}
                  </span>
                </div>
              )}
            </section>

            {/* Channel Monitor V2 Snapshot Summary */}
            <section className="zd-card flex flex-col justify-between gap-3 rounded-panel p-4">
              <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-2.5">
                  <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-subtle text-fg-1">
                    <HeartPulse className="h-4 w-4 text-action-text" />
                  </span>
                  <div>
                    <div className="flex flex-wrap items-center gap-2">
                      <h3 className="m-0 text-[13.5px] font-semibold text-fg-1">
                        全站渠道监控快照
                      </h3>
                      {monitorSnapshot?.health && (
                        <span
                          className={cn(
                            "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                            monitorHealthMeta.toneClass,
                          )}
                        >
                          {monitorHealthMeta.label} ·{" "}
                          {Math.round(monitorSnapshot.health.score)} 分
                        </span>
                      )}
                    </div>
                    <p className="m-0 mt-0.5 text-[12px] text-fg-2">
                      基于全站实时推理遥测计算的成功率、首字延迟与缓存命中率
                    </p>
                  </div>
                </div>
                <Button
                  type="button"
                  variant="quiet"
                  size="compact"
                  onClick={() => void handleOpenExternal(monitorUrl)}
                >
                  完整监控
                  <ExternalLink className="h-3 w-3" />
                </Button>
              </div>

              {channelMonitorQuery.isLoading ? (
                <div className="flex items-center gap-2 text-caption text-fg-3">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  正在获取渠道监控快照...
                </div>
              ) : monitorSnapshot?.metrics &&
                monitorSnapshot.metrics.hasTraffic ? (
                <div className="grid grid-cols-3 gap-2 border-t border-border pt-2.5 text-[12px] tabular-nums">
                  <div>
                    <div className="text-[11px] text-fg-3">请求成功率</div>
                    <div className="font-mono text-[14px] font-semibold text-success-text">
                      {(monitorSnapshot.metrics.successRate * 100).toFixed(1)}%
                    </div>
                  </div>
                  <div>
                    <div className="text-[11px] text-fg-3">首字 TTFT P50</div>
                    <div className="font-mono text-[14px] font-semibold text-fg-1">
                      {monitorSnapshot.metrics.ttft &&
                      monitorSnapshot.metrics.ttft.p50Ms > 0
                        ? `${Math.round(monitorSnapshot.metrics.ttft.p50Ms)} ms`
                        : monitorSnapshot.metrics.ttft &&
                            monitorSnapshot.metrics.ttft.avgMs > 0
                          ? `${Math.round(monitorSnapshot.metrics.ttft.avgMs)} ms`
                          : "—"}
                    </div>
                  </div>
                  <div>
                    <div className="text-[11px] text-fg-3">
                      {hideThroughput ? "平均缓存命中" : "实时吞吐"}
                    </div>
                    <div className="font-mono text-[14px] font-semibold text-fg-1">
                      {hideThroughput
                        ? `${(monitorSnapshot.metrics.cacheRate * 100).toFixed(1)}%`
                        : `${Math.round(monitorSnapshot.metrics.rpm)} RPM`}
                    </div>
                  </div>
                </div>
              ) : (
                <div className="flex items-center justify-between border-t border-border pt-2.5 text-[12px] text-fg-3">
                  <span>
                    {channelMonitorQuery.isError
                      ? "监控快照暂不可用，可点击右侧打开官网监控页"
                      : "当前统计窗口暂无活跃流量采样"}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleOpenExternal(monitorUrl)}
                    className="font-medium text-action-text hover:underline"
                  >
                    打开 /monitor
                  </button>
                </div>
              )}
            </section>
          </div>

          {/* 3. Commercial Groups Grid */}
          <section className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h3 className="m-0 text-section text-fg-1">
                商业分组与倍率总览（点击卡片筛选该分组模型）
              </h3>
              <div className="flex items-center gap-3">
                {groupFilter !== "全部" && (
                  <button
                    type="button"
                    onClick={() => setGroupFilter("全部")}
                    className="text-caption font-medium text-action-text hover:underline"
                  >
                    清除分组筛选 ({groupFilter})
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => void handleOpenExternal(modelPlazaUrl)}
                  className="inline-flex items-center gap-1 text-caption font-medium text-fg-2 hover:text-action-text"
                >
                  官网模型广场
                  <ExternalLink className="h-3 w-3" />
                </button>
              </div>
            </div>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
              {groups.map((g) => {
                const selected = groupFilter === g.name;
                const hasPersonalDiscount =
                  g.userRateMultiplier != null &&
                  g.baseRatio > 0 &&
                  Math.abs(g.userRateMultiplier - g.baseRatio) > 0.001;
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
                      <div className="min-w-0">
                        <span className="text-[13.5px] font-semibold leading-snug text-fg-1">
                          {g.name}
                        </span>
                        <div className="mt-1 flex flex-wrap items-center gap-1">
                          {hasPersonalDiscount && (
                            <span className="inline-flex items-center gap-0.5 rounded-full bg-success-soft px-1.5 py-px text-[10px] font-semibold text-success-text">
                              <Zap className="h-2.5 w-2.5" />
                              专属折后 {formatRatioShort(g.userRateMultiplier!)}
                            </span>
                          )}
                          {g.isValley === true && (
                            <span className="rounded-full bg-success-soft px-1.5 py-px text-[10px] font-semibold text-success-text">
                              当前低谷
                            </span>
                          )}
                          {g.isPeak === true && (
                            <span className="rounded-full bg-warning-soft px-1.5 py-px text-[10px] font-semibold text-warning-text">
                              当前高峰
                            </span>
                          )}
                          {g.totalChannels != null && g.totalChannels > 0 && (
                            <span className="rounded bg-subtle px-1.5 py-px font-mono text-[10px] text-fg-3">
                              在线 {g.onlineChannels ?? 0}/{g.totalChannels}
                            </span>
                          )}
                        </div>
                      </div>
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

          {/* 4. Searchable Models Table */}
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
              <div className="flex flex-wrap items-center gap-2">
                <div
                  role="group"
                  aria-label="模型能力分类筛选"
                  className="inline-flex items-center gap-1 rounded-[8px] bg-subtle p-[3px] text-[11.5px]"
                >
                  {(
                    [
                      { key: "all", label: `全部 (${categoryCounts.all})` },
                      {
                        key: "chat",
                        label: `对话编程 (${categoryCounts.chat})`,
                      },
                      ...(categoryCounts.image > 0
                        ? [
                            {
                              key: "image" as const,
                              label: `生图 (${categoryCounts.image})`,
                            },
                          ]
                        : []),
                      ...(categoryCounts.tool > 0
                        ? [
                            {
                              key: "tool" as const,
                              label: `工具能力 (${categoryCounts.tool})`,
                            },
                          ]
                        : []),
                    ] as const
                  ).map((cat) => (
                    <button
                      key={cat.key}
                      type="button"
                      onClick={() => setCategoryFilter(cat.key)}
                      className={cn(
                        "rounded-[5px] px-2 py-0.5 font-medium transition-colors",
                        categoryFilter === cat.key
                          ? "bg-surface font-semibold text-fg-1 shadow-sm"
                          : "text-fg-2 hover:text-fg-1",
                      )}
                    >
                      {cat.label}
                    </button>
                  ))}
                </div>
                <div className="relative w-full sm:w-[240px]">
                  <Search className="pointer-events-none absolute start-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-3" />
                  <Input
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                    placeholder="搜索模型 ID 或分组..."
                    className="ps-8 font-mono text-[12.5px]"
                  />
                </div>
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
                        人民币计费（输入 / 输出）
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
                        const appliedGroupMeta = effectivePrice.appliedGroupName
                          ? groupInfoByName.get(effectivePrice.appliedGroupName)
                          : undefined;
                        const hasUserDiscount = Boolean(
                          appliedGroupMeta?.userRateMultiplier != null &&
                            appliedGroupMeta.baseRatio > 0 &&
                            Math.abs(
                              appliedGroupMeta.userRateMultiplier -
                                appliedGroupMeta.baseRatio,
                            ) > 0.001,
                        );
                        const longCtxMeta = getLongContextBasisMeta(
                          m.longContextBasis,
                        );
                        const ctxText = formatContextWindow(m.contextWindow);
                        const categoryMeta = getModelCategoryMeta(m.category);
                        return (
                          <tr
                            key={m.id}
                            className="transition-colors hover:bg-muted/40"
                          >
                            <td className="px-4 py-2.5">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className="font-mono font-semibold text-fg-1">
                                  {m.id}
                                </span>
                                <span
                                  className={cn(
                                    "rounded px-1.5 py-px text-[10px] font-medium",
                                    categoryMeta.isChat
                                      ? "bg-subtle text-fg-2"
                                      : categoryMeta.filterBucket === "image"
                                        ? "bg-warning-soft text-warning-text"
                                        : "bg-action-soft text-action-text",
                                  )}
                                >
                                  {categoryMeta.label}
                                </span>
                                {m.tag && m.tag !== categoryMeta.label && (
                                  <span className="inline-flex items-center gap-0.5 rounded-full px-1.5 py-px text-[10px] font-semibold zd-amber-pill">
                                    <Sparkles className="h-2.5 w-2.5" />
                                    {m.tag}
                                  </span>
                                )}
                                {ctxText && (
                                  <span className="rounded bg-subtle px-1.5 py-px font-mono text-[10px] text-fg-2">
                                    {ctxText}
                                  </span>
                                )}
                                {longCtxMeta && (
                                  <span
                                    title={longCtxMeta.tooltip}
                                    className={cn(
                                      "rounded px-1.5 py-px text-[10px] font-medium",
                                      longCtxMeta.toneClass,
                                    )}
                                  >
                                    {longCtxMeta.label}
                                  </span>
                                )}
                                {m.reasoning && (
                                  <span className="rounded bg-action-soft px-1.5 py-px text-[10px] text-action-text">
                                    推理
                                  </span>
                                )}
                              </div>
                              {m.description && (
                                <div
                                  className="mt-0.5 max-w-[340px] truncate text-[11px] text-fg-3"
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
                                    {(groupFilter === "全部" &&
                                      effectivePrice.ratio !== 1) ||
                                    hasUserDiscount ? (
                                      <span
                                        title={
                                          effectivePrice.appliedGroupName
                                            ? `按「${effectivePrice.appliedGroupName}」${hasUserDiscount ? "专属折后倍率" : "分组倍率"}折算`
                                            : undefined
                                        }
                                        className={cn(
                                          "rounded px-1 py-px font-mono text-[10px] font-medium",
                                          hasUserDiscount
                                            ? "bg-success-soft text-success-text"
                                            : "bg-subtle text-fg-2",
                                        )}
                                      >
                                        {hasUserDiscount ? "专属 " : "按 "}
                                        {formatRatioShort(effectivePrice.ratio)}
                                      </span>
                                    ) : null}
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
                                {categoryMeta.isChat ? (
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
                                ) : (
                                  <Button
                                    type="button"
                                    variant="quiet"
                                    size="compact"
                                    disabled
                                    title={`${categoryMeta.label}模型仅支持通过 API 直接调用，不适用于对话编程客户端`}
                                  >
                                    API 直调
                                  </Button>
                                )}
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
